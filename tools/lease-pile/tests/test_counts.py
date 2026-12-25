import contextlib
import io
import json
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from typing import Any

from lease_pile import __main__ as tool
from lease_pile.count import Group, contradictions, count, rarity, told_apart
from lease_pile.labels import Labels, read, sentences
from lease_pile.store import Pile
from tests import odd_labels

RENT = "Tenant shall pay rent on the first day of each month."
PIANO = "If a guest asks, Tenant shall play the lobby piano for ten minutes."
WORDS = "Rent means the sum named on the first page."


def pile(path: Path | str = ":memory:", leases: int = 2) -> Pile:
    """Leases with two clauses each. The piano is only in the first."""
    made = Pile(path)
    for lease in range(1, leases + 1):
        one, two = f"1. Rent. {RENT} {WORDS}", f"2. Use. {PIANO if lease == 1 else RENT}\nThe end."
        text = f"LEASE\n{one}\n{two}"
        with made.db:
            made.db.execute("INSERT INTO leases VALUES (?, ?, 'lease', ?, 'kept', '')", (lease, f"https://example.test/{lease}", text))
            for number, clause in (("1", one), ("2", two)):
                made.db.execute(
                    "INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (?, ?, '', '', ?, ?)", (lease, number, text.index(clause), clause)
                )
    return made


def label(lease: int, clause: int, quote: str, what: str = "pay the rent monthly", **more: Any) -> dict[str, Any]:
    fixed = {"who": "tenant", "duty": "must", "what": what, "limit": "", "trigger": ""}
    return {"lease": f"https://example.test/{lease}", "clause": str(clause), "quote": quote, **fixed, **more}


ALL = [
    label(1, 1, RENT), label(1, 1, WORDS, "no demand", who="nobody", duty="states"), label(2, 1, RENT), label(2, 2, RENT),
    label(2, 1, WORDS, "no demand", who="nobody", duty="states"), label(1, 2, PIANO, "play the lobby piano", limit="ten minutes", trigger="If a guest asks", odd=9),
]  # fmt: skip


def lines(rows: list[dict[str, Any]]) -> list[str]:
    return [json.dumps(row) for row in rows]


class Reading(unittest.TestCase):
    def reason(self, row: dict[str, Any] | str) -> str:
        found = read([row if isinstance(row, str) else json.dumps(row)], pile())
        self.assertEqual(found.demands, [])
        return found.refused[0][1] if found.refused else ""

    def test_an_honest_file(self) -> None:
        made = pile()
        found = read(["", *lines(ALL)], made)
        self.assertEqual((len(found.demands), found.refused, found.open), (6, [], []))
        for demand in found.demands:
            text = made.db.execute("SELECT text FROM leases WHERE id = ?", (demand.lease,)).fetchone()[0]
            self.assertEqual(text[demand.start : demand.start + len(demand.quote)], demand.quote)

    def test_a_quote_that_is_not_word_for_word_is_refused(self) -> None:
        for quote in (RENT.replace("rent", "Rent"), RENT.replace("the first", "the  first"), RENT[:-4], f" {RENT}", RENT[1:], PIANO, "", " ", f"{RENT} ", RENT + "\n"):
            self.assertIn("word for word in this clause", self.reason(label(1, 1, quote)), repr(quote))
        self.assertIn("too short", self.reason(label(1, 1, "pay rent")))

    def test_a_limit_or_a_trigger_that_is_not_in_the_quote_is_refused(self) -> None:
        self.assertIn("the limit is not", self.reason(label(1, 2, PIANO, limit="ten hours")))
        self.assertIn("the limit is not", self.reason(label(1, 2, PIANO, limit="en minutes")))
        self.assertIn("the limit is not", self.reason(label(1, 1, RENT, limit="the sum named")), "it stands in the clause, but not in the quote")
        self.assertIn("the trigger is not", self.reason(label(1, 2, PIANO, trigger="if a guest asks")))

    def test_a_label_has_one_fixed_form(self) -> None:
        good = label(1, 1, RENT)
        for row, reason in (
            ({**good, "note": "x"}, "has the fields"), ({k: v for k, v in good.items() if k != "limit"}, "has the fields"), ({**good, "who": "Tenant"}, "who is one of"),
            ({**good, "duty": "shall"}, "duty is one of"), ({**good, "limit": None}, "is text"), ({**good, "odd": 11}, "odd is"), ({**good, "odd": True}, "odd is"),
            ({**good, "what": "rent"}, "2 to 14 words"), ({**good, "what": "pay " * 15}, "2 to 14 words"), ({**good, "lease": "https://example.test/3"}, "no counted lease"),
            ({**good, "clause": "3"}, "no counted lease"), ("[1]", "not a JSON object"), ("{", "Expecting"), ("[" * 100_000, ""), ({"same": ["a", "a"]}, "keys of two"),
            ({"same": ["a", "b"], "different": ["a", "b"]}, "keys of two"), ({"same": ["tenant must: a b", "x"]}, "no label has"),
        ):  # fmt: skip
            self.assertIn(reason, self.reason(row), row)
            self.assertTrue(self.reason(row))

    def test_a_label_for_a_lease_that_is_set_apart_is_refused(self) -> None:
        made = pile()
        made.db.execute("UPDATE leases SET status = 'doubtful' WHERE id = 2")
        found = read(lines(ALL), made)
        self.assertEqual([at for at, _ in found.refused], [3, 4, 5])
        self.assertEqual({demand.lease for demand in found.demands}, {1})

    def test_what_nobody_labelled_is_named(self) -> None:
        found = read(lines([*ALL[:1], *ALL[2:5]]), pile())
        self.assertEqual([(row["clause"], row["open"]) for row in found.open], [("1", [WORDS]), ("2", [PIANO])])
        self.assertEqual(len(read(lines([*ALL[:5], label(1, 2, "play the lobby piano")]), pile()).open), 1, "a scrap covers no sentence")

    def test_sentences(self) -> None:
        text = "7.1 Use. Sample Co. Inc. shall pay $1,000.50 to Suite No. 4. It may (if asked) stop here; Nothing else.\n(a) One and two;"
        self.assertEqual([text[a:b] for a, b in sentences(text)], ["Sample Co. Inc. shall pay $1,000.50 to Suite No. 4.", "It may (if asked) stop here;", "(a) One and two;"])


class Counting(unittest.TestCase):
    def test_where_the_marks_change(self) -> None:
        self.assertEqual([rarity(n, 100) for n in (1, 2, 19, 20)], ["single", "rare", "rare", "common"])
        self.assertEqual([rarity(1, 5), rarity(2, 10), rarity(2, 11), rarity(3, 15), rarity(3, 16)], ["single", "common", "rare", "common", "rare"])

    def groups(self, *more: dict[str, Any]) -> tuple[list[Group], Labels]:
        found = read(lines([*ALL, *more]), pile())
        self.assertEqual(found.refused, [])
        return count(found, 2), found

    def test_a_lease_counts_once_and_what_demands_nothing_not_at_all(self) -> None:
        groups, _ = self.groups()
        self.assertEqual([(g.mark, g.leases) for g in groups], [("common", {1, 2}), ("single", {1})])

    def test_two_labels_for_one_demand(self) -> None:
        other = label(2, 1, RENT[:-1], "pay rent on time")
        a, b = "tenant must: pay the rent monthly", "tenant must: pay rent on time"
        groups, _ = self.groups(other)
        self.assertIn(a, groups[1].compare if groups[1].keys == [b] else groups[2].compare, "not checked before somebody has compared them")
        groups, _ = self.groups(other, {"different": [b, a]})
        self.assertEqual([g.compare for g in groups if g.keys == [b]], [[]])
        groups, found = self.groups(other, {"same": [b, a]})
        self.assertEqual((len(groups), contradictions(groups, found)), (2, []))
        piano = "tenant must: play the lobby piano"
        for key in (a, b):
            groups, found = self.groups(other, {"same": [b, a]}, {"different": [key, piano]})
            self.assertTrue(told_apart(groups[0], groups[1], found), "a verdict on one wording holds for both")
        groups, found = self.groups(other, {"same": [b, a]}, {"different": [a, b]})
        self.assertEqual(contradictions(groups, found), [(b, a)])

    def test_the_odd_piles(self) -> None:
        slips: Counter[str] = Counter()
        marks: Counter[str] = Counter()
        for seed in range(150):
            believed, verdict = odd_labels.mark(odd_labels.MadeUp(seed))
            slips.update(believed)
            marks[verdict] += 1
        self.assertEqual((slips, marks["wrong without notice"]), (Counter(), 0))
        self.assertGreater(marks["right"], 50)


class Command(unittest.TestCase):
    def test_from_nothing_to_final_counts(self) -> None:
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            with self.assertRaisesRegex(ValueError, "no pile"):
                tool.tally(folder)
            pile(folder / "pile.sqlite").db.close()
            twin = label(2, 1, RENT[:-1], "pay rent on time")
            keys = ["tenant must: pay the rent monthly", "tenant must: pay rent on time"]
            for rows, to_label, to_compare, done in (
                ([], 4, 0, False), (ALL, 0, 0, True), (ALL[:5], 1, 0, False), ([*ALL[:5], {**ALL[5], "what": "play\u2028the lobby piano"}], 0, 0, True), ([*ALL, twin], 0, 1, False), ([*ALL, twin, {"same": keys}], 0, 0, True), ([*ALL, {"same": ["a", "b"]}], 0, 0, False),
                ([*ALL, twin, {"same": keys}, {"different": keys}], 0, 0, False),
            ):  # fmt: skip
                (folder / "labels.jsonl").write_text("\n".join(json.dumps(row, ensure_ascii=False) for row in rows), encoding="utf-8")
                with contextlib.redirect_stdout(io.StringIO()) as said:
                    self.assertEqual(tool.tally(folder)[2], done, rows[-1:])
                self.assertEqual(len((folder / "to-label.jsonl").read_text().splitlines()), to_label)
                self.assertEqual(len((folder / "to-compare.jsonl").read_text().splitlines()), to_compare)
                self.assertEqual(json.loads((folder / "rarity.json").read_text())["complete"], done)
                self.assertIn("Nothing is left" if done else "not final", said.getvalue())


if __name__ == "__main__":
    unittest.main()
