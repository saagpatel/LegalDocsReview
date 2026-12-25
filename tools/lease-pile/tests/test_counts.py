import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from typing import Any

from lease_pile import __main__ as tool
from lease_pile.clean import paragraphs
from lease_pile.count import Group, contradictions, count, rarity, told_apart
from lease_pile.labels import DUTY_WORDS, Demand, Labels, read, sentences
from lease_pile.split import split
from lease_pile.store import Pile
from tests import odd_labels

RENT = "Tenant shall pay rent on the first day of each month."
PIANO = "If a guest asks, Tenant shall play the lobby piano for ten minutes."
WORDS = "Rent means the sum named on the first page."


def pile(path: Path | str = ":memory:", leases: int = 2) -> Pile:
    """Leases with two clauses each. The piano is only in the first."""
    made = Pile(path)
    for lease in range(1, leases + 1):
        one, two = f"1. Rent. {RENT} {WORDS}", f"2. Use. {PIANO if lease == 1 else RENT}\nReserved."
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
            ({**good, "clause": "3"}, "no counted lease"), ("[1]", "not a JSON object"), ("{", "Expecting"), ("[" * 100_000, ""), ({"same": ["a", "a"]}, "keys of two"), ({**good, "what": "pay \ud800"}, "surrogates"),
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

    def test_one_label_cannot_silence_a_clause(self) -> None:
        for text in (f"{RENT} {PIANO} Tenant shall feed the goldfish.", f"{RENT.upper()} {PIANO.upper()}", f"{RENT} Dogs are forbidden.", f"{RENT[:-1]}; and to play the piano daily"):
            made = pile()
            made.db.execute("UPDATE clauses SET text = ? WHERE lease = 1 AND number = '1'", (f"1. Rent. {text}",))
            self.assertIn("more than one sentence", read([json.dumps(label(1, 1, text))], made).refused[0][1], text)
            self.assertIn("more than one sentence", read([json.dumps(label(1, 1, text, "no demand"))], made).refused[0][1], text)
            first = text[: text.index("." if "; and" not in text else ";") + 1]
            self.assertEqual(len(read([json.dumps(label(1, 1, first))], made).open[0]["open"]), 2 if "goldfish" in text else 1, text)

    def test_a_lease_without_titles_loses_no_first_sentence(self) -> None:
        fish = ["Tenant shall feed the goldfish.", "The goldfish is fed by Tenant every single morning.", "Tenant shall feed the goldfish every morning."]
        page = "<p>LEASE</p>" + "".join(f"<p>{n}. {one} {RENT}</p>" for n, one in enumerate(fish, 1)) + "<p>4. No pets.</p><p>5. Base Rent. He said \"pay.\" Tenant is obligated to pay.</p>"
        made = pile()
        made.db.execute("DELETE FROM clauses")
        for clause in split(paragraphs(page)).clauses:
            made.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, ?, ?, '', 0, ?)", (clause.number, clause.heading, clause.text))
        found = [row["open"] for row in read([], made).open]
        self.assertEqual(found, [*([one, RENT] for one in fish), ["No pets."], ['He said "pay."', "Tenant is obligated to pay."]])
        silent = read(lines([label(1, 5, "Tenant is obligated to pay.", "no demand", who="nobody", duty="states")]), made)
        self.assertEqual(silent.look[0]["sentences"], ["Tenant is obligated to pay."], "nobody has to believe that this is no demand")

    def test_the_rest_of_a_sentence_stays_open(self) -> None:
        made = pile()
        long = "Tenant shall pay the rent for the whole year in advance and shall play the piano each noon."
        made.db.execute("UPDATE clauses SET text = ? WHERE lease = 1 AND number = '1'", (f"1. Rent. {long} {long}",))
        first = [row["open"] for row in read([json.dumps(label(1, 1, long[:59]))], made).open if row["clause"] == "1"][0]
        self.assertEqual(first, [long[59:].strip()] * 2)
        whole = read([json.dumps(label(1, 1, long))], made)
        self.assertEqual(([row["clause"] for row in whole.open if row["lease"].endswith("1")], whole.look[0]["sentences"]), (["2"], [long, long]))
        self.assertEqual(read(lines([label(1, 1, long), label(1, 1, long, "play the piano")]), made).look, [])

    def test_a_short_label_may_leave_out_the_number_of_the_clause_but_no_amount(self) -> None:
        for text, quote, fine in (
            ("1. No smoking.", "No smoking.", True), ("1. Interest. Late sums bear:\n10.5 percent a year", "percent a year", False),
            ("1. Interest. Late sums bear:\n10.5 percent a year", "10.5 percent a year", True), ("1. Rent. Rent is due monthly. Section 9 does not apply.", "does not apply", False),
        ):  # fmt: skip
            made = pile()
            made.db.execute("UPDATE clauses SET text = ?, heading = ? WHERE lease = 1 AND number = '1'", (text, text.split(". ")[1].rstrip(".")))
            with self.subTest(text=text, quote=quote):
                refused = read([json.dumps(label(1, 1, quote))], made).refused
                self.assertEqual([reason for _, reason in refused], [] if fine else ["the quote is too short to show anything"])

    def test_words_of_duty(self) -> None:
        for text, number in (("is not permitted to smoke", 1), ("covenants to pay the rent and is prohibited from dancing", 2), ("are not allowed or required", 1), ("is kind", 0), ("Covenant of Quiet Enjoyment", 0), ("Tenant covenants and agrees to pay", 2)):
            self.assertEqual(len(DUTY_WORDS.findall(text)), number, text)

    def test_sentences(self) -> None:
        text = "7.1 Permitted Use. Sample Co. Inc. shall pay $1,000.50 to Suite No. 4. It may (if asked) stop here; Nothing else.\n(a) One and two; DOGS ARE FORBIDDEN. No cats."
        self.assertEqual([text[a:b] for a, b in sentences(text, "Permitted Use")], [
            "Sample Co.", "Inc. shall pay $1,000.50 to Suite No. 4.", "It may (if asked) stop here;", "Nothing else.", "(a) One and two;", "DOGS ARE FORBIDDEN.", "No cats.",
        ])  # fmt: skip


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

    def test_two_common_demands_are_compared_too(self) -> None:
        demands = [Demand(at, "1", 0, RENT, "tenant", "must", f"pay rent {'monthly' if at % 2 else 'by the month'}", "", "") for at in range(10)]
        self.assertEqual([(group.mark, len(group.compare)) for group in count(Labels(demands), 10)], [("common", 1)] * 2)

    def test_a_sentence_inside_a_longer_one_can_be_labelled(self) -> None:
        for text in (f"{PIANO[17:]} {PIANO}", f"{PIANO} {PIANO[17:]}"):
            made = pile(leases=1)
            made.db.execute("DELETE FROM clauses")
            made.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, '1', '', '', 0, ?)", (f"1. Use. {text}",))
            short, long = label(1, 1, PIANO[17:], "play the piano"), label(1, 1, PIANO, "play the piano if asked")
            for rows, left in (([short], [PIANO]), ([long], [PIANO[17:]]), ([short, long], [])):
                found = read(lines(rows), made)
                self.assertEqual((found.refused, [one for row in found.open for one in row["open"]]), ([], left), text)

    def test_five_neighbors_are_asked_about(self) -> None:
        demands = [Demand(at, "1", 0, RENT, "tenant", "must", f"pay rent way{'abcdefgh'[at]}", "", "") for at in range(8)]
        self.assertEqual({len(group.compare) for group in count(Labels(demands), 100)}, {5})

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
        for seed in range(60):
            one = odd_labels.MadeUp(seed)
            self.assertEqual((odd_labels.slips(one), odd_labels.settled(one)), ([], "no open questions, right"), seed)


class Command(unittest.TestCase):
    def test_from_nothing_to_no_open_questions(self) -> None:
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            (folder / "labels.jsonl").write_bytes(b"\xff")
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
                self.assertEqual(json.loads((folder / "rarity.json").read_text())["open questions"], not done)
                if done:
                    (folder / "decisions.tsv").write_text("drop\thttps://example.test/mistyped", encoding="utf-8")
                    with contextlib.redirect_stdout(io.StringIO()) as said_then:
                        self.assertFalse(tool.tally(folder)[2], "somebody wanted a lease out that is still counted")
                    self.assertIn("A decision was skipped", said_then.getvalue())
                    (folder / "decisions.tsv").unlink()
                self.assertIn("No open questions" if done else "can still change", said.getvalue())
            self.assertIn("nothing can be rare", said.getvalue())
            self.assertIn("2 sentences were labelled as no demand", said.getvalue())
            (folder / "labels.jsonl").write_bytes(b"\xff")
            with self.assertRaises(ValueError), contextlib.redirect_stdout(io.StringIO()):
                tool.tally(folder)
            self.assertFalse((folder / "rarity.json").exists(), "counts of an earlier run would pass for this one")


if __name__ == "__main__":
    unittest.main()
