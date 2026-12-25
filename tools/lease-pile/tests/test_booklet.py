"""The long count, 2,000 odd piles instead of 150: uv run python -m tests.test_booklet 2000"""

import contextlib
import io
import json
import random
import re
import sys
import tempfile
import unittest
from dataclasses import replace
from datetime import date
from html.parser import HTMLParser
from pathlib import Path

from lease_pile import __main__ as tool
from lease_pile.booklet import MADE_UP, choose, fingerprint, names_a_company, page
from lease_pile.count import count
from lease_pile.labels import Demand, read
from lease_pile.split import split
from lease_pile.store import Pile
from tests import planted, sample
from tests.varied import LEAD_IN

TODAY = date(2026, 12, 25)
PLAIN = ("paint the <b>door</b>", "pay $1,000 & no more", 'say "good day" to guests', "keep the clerk’s cat", "water a plant (softly)", "hold 1 < 2 lamps", "walk at 5% of speed")
NAMED = ("thank Zorvex daily", "call Acme Corp. first", "bow to ZORVEX staff", "wave at Quill Partners")


class Page(HTMLParser):
    """What a reader sees and where the links lead."""

    def __init__(self, text: str) -> None:
        super().__init__()
        self.quotes: list[str] = []
        self.marked: list[str] = []
        """The words that are marked in each whole clause."""
        self.whole: list[str] = []
        self.wholes: list[int] = []
        """The whole clauses, and how deep inside one the reader is."""
        self.links: list[str] = []
        self.tags: set[str] = set()
        self.inside = ""
        self.feed(text)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.tags.add(tag)
        self.inside = tag
        if tag == "blockquote":
            self.quotes.append("")
        if tag == "details":
            self.whole.append("")
            self.marked.append("")
        self.wholes += [1] if tag == "details" else []
        self.links += [value or "" for name, value in attrs if name in {"href", "src"}]

    def handle_endtag(self, tag: str) -> None:
        self.inside = ""
        if tag == "details":
            self.wholes.pop()

    def handle_data(self, data: str) -> None:
        if self.inside == "blockquote":
            self.quotes[-1] += data
        if self.wholes and self.inside != "summary":
            self.whole[-1] += data
        if self.inside == "mark":
            self.marked[-1] += data


def odd_pile(seed: int) -> str:
    """What is wrong with the page of one odd pile, or nothing."""
    dice = random.Random(f"booklet {seed}")
    pile = Pile(":memory:")
    lines, wanted = [], []
    for lease in range(1, dice.randint(2, 4) + 1):
        text = "OFFICE LEASE\nThis Lease is made between Zorvex Tower, as Landlord, and Sample, as Tenant."
        url = f"https://example.test/{lease}"
        for number in range(1, 5):
            body = f"{number}. Terms."
            named_clause = dice.random() < 0.2
            for turn in range(2):
                named = named_clause and turn == 1
                word = "".join(dice.choices("abcdefgh", k=7))
                sentence = f"Tenant shall {dice.choice(NAMED if named else PLAIN)} for {word} each year."
                body += f" {sentence}"
                odd = dice.randint(0, 10)
                quote = sentence if dice.random() < 0.5 else f"for {word} each year"
                fixed = {"who": "tenant", "duty": "must", "what": f"do {word} each year", "limit": "", "trigger": ""}
                lines.append(json.dumps({"lease": url, "clause": str(number), "quote": quote, **fixed, "odd": odd}))
                if odd and not named_clause:
                    wanted.append((-odd, fixed["what"], word))
            pile.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (?, ?, '', '', ?, ?)", (lease, str(number), len(text) + 1, body))
            text += f"\n{body}"
        pile.db.execute("INSERT INTO leases VALUES (?, ?, 'office lease', ?, 'kept', '')", (lease, url, text))
    labels = read(lines, pile)
    groups = count(labels, pile.count("kept"))
    for group in groups:
        group.compare = []
    entries, _ = choose(groups, pile)
    seen = Page(page(entries, 3, len(groups), TODAY))
    leases = dict(pile.db.execute("SELECT url, text FROM leases"))
    if labels.refused:
        return f"refused {labels.refused}"
    if [word in quote for (_, _, word), quote in zip(sorted(wanted)[:12], seen.quotes, strict=False)] != [True] * min(12, len(wanted)) or len(seen.quotes) > 12:
        return "not the strangest twelve"
    if any(quote not in leases[url] or not quote.startswith("Tenant shall") for quote, url in zip(seen.quotes, seen.links, strict=True)):
        return "a quote is not whole or not in the lease of its link"
    if seen.marked != seen.quotes or any(whole not in leases[url] for whole, url in zip(seen.whole, seen.links, strict=True)):
        return "the whole clause is not the one of the lease, or its quote is not marked"
    return "names somebody" if re.search("zorvex|acme|quill", " ".join(seen.quotes), re.IGNORECASE) else ""


class Booklet(unittest.TestCase):
    def test_odd_piles(self) -> None:
        for seed in range(150):
            self.assertEqual(odd_pile(seed), "", seed)

    def test_twelve_made_up_clauses_from_the_first_page_to_the_booklet(self) -> None:
        dice = random.Random(1)
        with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
            folder = Path(name) / "sample"
            self.assertEqual(sample.make(folder), 0)
            text = (folder / "booklet.html").read_text(encoding="utf-8")
            with contextlib.closing(Pile(folder / "pile.sqlite").db) as db:
                leases = dict(db.execute("SELECT url, text FROM leases"))
            said = (folder / "labels.jsonl").read_text(encoding="utf-8")
            read_list = json.loads(said.splitlines()[-1])["list"]
            for old, new in (
                (said, said[: said.rindex('{"alone"')]), (read_list, "0" * 16), (read_list, ""), ("keep the interior in repair", "mend the inside"),
                (said, said + "{}\n"), (said, said + json.dumps({"alone": "tenant must: fly away", "list": read_list})), ('"list"', '"of"'),
            ):  # fmt: skip
                (folder / "labels.jsonl").write_text(said.replace(old, new), encoding="utf-8")
                self.assertEqual(tool.booklet(folder), 1, f"no page after {old[-40:]!r} became {new[-60:]!r}")
                self.assertFalse((folder / "booklet.html").exists(), "and no older page that would pass for it")
            (folder / "labels.jsonl").write_text(said, encoding="utf-8")
            with contextlib.closing(Pile(folder / "pile.sqlite").db) as db, db:
                for status, reason in (("doubtful", "x"), ("doubtful", "x"), ("refused", "nearly the same as lease 1"), ("refused", "dropped by hand"), ("refused", "too short")):
                    db.execute("INSERT INTO leases (url, title, text, status, reason) VALUES (?, '', '', ?, ?)", (f"https://more.test/{dice.random()}", status, reason))
            self.assertEqual(tool.booklet(folder), 0)
            more = (folder / "booklet.html").read_text(encoding="utf-8")
        # Two of these, and the made-up lease with a cut end.
        self.assertIn("3 set apart because something did not add up, 1 dropped by hand, 1 nearly the same as another.", more)
        seen = Page(text)
        self.assertEqual((len(seen.quotes), len(set(seen.links))), (12, 12))
        # The first sentence behind a list of exhibits takes the list with it, because its lines have no full stop.
        whole = [quote for quote in seen.quotes if not any(lead in quote for lead in LEAD_IN)]
        self.assertGreaterEqual(len(whole), 10)
        self.assertEqual({quote if quote in whole else quote.split("\n")[-1] for quote in seen.quotes}, {sentence for _, sentence in planted.ODD.values()})
        self.assertTrue(all(quote in leases[link] for quote, link in zip(seen.quotes, seen.links, strict=True)))
        self.assertEqual(text.count("Made-up lease for number"), 12)
        for words in (MADE_UP, "made-up office leases", "Rare in this pile only. Not legal advice.", "One can still slip through", "can be wrong. It is not part of the lease.", "(made up)</title>"):
            self.assertIn(words, text)
        self.assertFalse(seen.tags & {"script", "img", "link", "iframe", "form", "svg"})
        self.assertNotRegex(text, r"url\(|@import")
        self.assertIn("default-src 'none'", text)

    def test_a_real_filing_is_not_called_made_up(self) -> None:
        pile = Pile(":memory:")
        body = "1. Use. Tenant shall keep a goat on the roof of the tower."
        pile.db.execute("INSERT INTO leases VALUES (1, 'https://www.sec.gov/Archives/a.htm', 'lease', ?, 'kept', '')", (body,))
        pile.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, '1', '', '', 0, ?)", (body,))
        fixed = {"who": "tenant", "duty": "must", "what": "keep a goat on the roof", "limit": "", "trigger": "", "odd": 9}
        line = json.dumps({"lease": "https://www.sec.gov/Archives/a.htm", "clause": "1", "quote": "keep a goat on the roof", **fixed})
        groups = count(read([line], pile), 1)
        entries, left = choose(groups, pile)
        self.assertNotIn("did not count", page(entries, 100, 400, TODAY))
        text = page(entries, 100, 400, TODAY, {"set apart": 31, "dropped by hand": 0, "nearly the same as another": 2})
        self.assertIn("Other leases did not count: 31 set apart, 2 nearly the same as another.", text)
        self.assertEqual((Page(text).quotes, left), (["Tenant shall keep a goat on the roof of the tower."], []))
        self.assertIn("Read number 1 in the filing", text)
        self.assertIn("1 clause from 100 office leases that companies filed in public", text)
        self.assertNotIn("ade up", text)
        groups[0].compare = ["another"]
        self.assertEqual(choose(groups, pile)[1][0][1], "not yet compared with its neighbors")
        groups[0].compare = []
        with self.assertRaisesRegex(ValueError, "not in its lease"):
            pile.db.execute("UPDATE leases SET text = replace(text, 'goat', 'cow')")
            choose(groups, pile)

    def test_what_stays_out_and_why(self) -> None:
        pile = Pile(":memory:")
        stars = f"Tenant shall count {'very ' * 150}many stars"
        body = f"1. Use. Tenant shall feed the cat and wash the dog. Tenant shall sweep the yard. {stars}. Tenant shall ring a bell."
        for lease in (1, 2):
            pile.db.execute("INSERT INTO leases VALUES (?, ?, 'lease', ?, 'kept', '')", (lease, f"https://example.test/{lease}", body))
            pile.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (?, '1', '', '', 0, ?)", (lease, body))
        lines = []
        for lease, quote, odd in (
            (1, "Tenant shall feed the cat", 9), (1, "and wash the dog", 8), (1, "Tenant shall sweep the yard", 0), (1, stars, 7),
            (1, "Tenant shall ring a bell", 9), (2, "Tenant shall ring a bell", 9),
        ):  # fmt: skip
            fixed = {"who": "tenant", "duty": "must", "what": " ".join(quote.split()[-2:]), "limit": "", "trigger": ""}
            lines.append(json.dumps({"lease": f"https://example.test/{lease}", "clause": "1", "quote": quote, **fixed, "odd": odd}))
        groups = count(read(lines, pile), 100)
        for group in groups:
            group.compare = []
        entries, left = choose(groups, pile)
        self.assertEqual([entry.quote for entry in entries], ["Tenant shall feed the cat and wash the dog."], "the bell is in two leases")
        self.assertEqual([reason for _, reason in left], ["stands in a sentence that is already there", "too long for the page", "nobody called it odd"])
        pile.db.execute("UPDATE leases SET status = 'doubtful'")
        with self.assertRaises(ValueError):
            choose(groups, pile)

    def printed(self, lines: list[str], number: str, words: str, what: str = "keep a goat on the roof", front: str = "LEASE", duty: str = "must") -> tuple[Page, list[str], str]:
        """The page for one label, why the clause was left out, and the text of the page. The clauses come out of the real splitter."""
        pile = Pile(":memory:")
        lines = [front, *lines]
        pile.db.execute("INSERT INTO leases VALUES (1, 'https://example.test/1', 'lease', ?, 'kept', '')", ("\n".join(lines),))
        for one in split(lines).clauses:
            row = (one.number, one.heading, one.article, one.start, one.text)
            pile.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, ?, ?, ?, ?, ?)", row)
        fixed = {"who": "tenant", "duty": duty, "what": what, "limit": "", "trigger": "", "odd": 9}
        found = read([json.dumps({"lease": "https://example.test/1", "clause": number, "quote": words, **fixed})], pile)
        self.assertEqual(found.refused, [])
        entries, left = choose(count(found, 1), pile)
        self.entries = entries
        text = page(entries, 1, 1, TODAY)
        return Page(text), [reason for _, reason in left], text

    def test_a_quote_keeps_what_turns_its_sense(self) -> None:
        goat = "keep a goat on the roof"
        for clause, words, wanted in (
            (f"Tenant shall {goat}; provided, however, that Tenant need not do so if Landlord objects.", f"Tenant shall {goat};", None),
            (f"Tenant shall not: (a) smoke; (b) {goat}; or (c) sing.", f"(b) {goat};", None), (f"Tenant shall not:\n(a) smoke;\n(b) {goat}; or\n(c) sing.", f"(b) {goat}; or", None),
            (f"Tenant shall not:\n(a) smoke.\n(b) {goat}.\n(c) sing.", f"(b) {goat}.", f"Tenant shall not:\n(a) smoke.\n(b) {goat}."),
            (f"Tenant shall not:\n(b)(i) {goat}.\n(aa) sing.\n• {goat} at noon.", f"{goat} at noon.", None),
            ("Tenant shall pay the U.S. Treasury for a goat on the roof.", "Treasury for a goat on the roof.", None), ("Tenant shall by Sept. 5 buy a goat for Bldg. C.", "5 buy a goat for Bldg.", None),
            (f"Tenant shall {goat}. However, Landlord may object.", f"Tenant shall {goat}.", None), (f"Tenant shall {goat}. The preceding sentence is void.", f"Tenant shall {goat}.", None),
            (f"Tenant pays. Tenant shall {goat}. Landlord pays.", goat, f"Tenant shall {goat}."),
        ):  # fmt: skip
            seen, left, text = self.printed(f"1. Use. {clause}".split("\n"), "1", words)
            self.assertEqual((seen.quotes, left), ([wanted or clause], []))
            self.assertEqual((seen.whole, seen.marked), ([f"1. Use. {clause}"], seen.quotes))
            self.assertIn('<h2>Clause 1. Use</h2>', text)
        for clause, reason in (
            (f"and {goat} at noon.", "middle of a sentence"), (f"10 days a year Tenant shall {goat}.", "middle of a sentence"),
            (f"Tenant shall {goat}; {'very ' * 200} much.", "too long"), (f"Tenant shall {goat}\n12\nat noon.", "page number"),
        ):  # fmt: skip
            self.assertIn(reason, "; ".join(self.printed(f"1. Use. {clause}".split("\n"), "1", goat)[1]))

    def test_what_stands_above_a_clause_is_never_silent(self) -> None:
        more = "Tenant pays for the damage and for the hay that such an animal eats in a year, and for its bed."
        for lead_in in ("Tenant shall not do any of the following at any time:", "Nothing in this Lease requires Tenant to do what follows."):
            lines = [f"1. Term. {more}", f"2. Covenants. {lead_in}", f"2.1 Smoke in the hall. {more}", f"2.2 Keep a goat on the roof. {more}"]
            for words in ("Keep a goat on the roof", "Keep a goat on the roof."):
                seen, left, text = self.printed(lines, "2.2", words)
                self.assertEqual((seen.quotes, left), (["Keep a goat on the roof."], []))
                self.assertIn(f"Part of 2. Covenants, which begins: “{lead_in}”", text)
                self.assertEqual(seen.whole, [f"2. Covenants. {lead_in}{lines[3]}"])
        lines[1] = f"2. Covenants. {lead_in} {'And so on. ' * 90}"
        self.assertEqual(self.printed(lines, "2.2", "Keep a goat on the roof.")[1], ["what stands above it is too long for the page"])
        lines = [f"1. Term. {more}", f"2. No goats on the roof. {more}", "3. Prohibited Uses. (a) Smoking in the hall. (b) Goats on the roof."]
        self.assertEqual(self.printed(lines, "2", "No goats on the roof")[0].quotes, ["No goats on the roof."])
        seen, _, text = self.printed(lines, "3", "(b) Goats on the roof.")
        self.assertEqual(seen.quotes, ["(a) Smoking in the hall. (b) Goats on the roof."])
        self.assertIn("Clause 3. Prohibited Uses<", text)
        lines = [f"1. Term. {more}", "ARTICLE 2", "PROHIBITED USES", f"2.1 Goats. Goats on the roof at any hour. {more}"]
        self.assertIn("Part of ARTICLE 2 PROHIBITED USES<", self.printed(lines, "2.1", "Goats on the roof at any hour.")[2])

    def test_what_stands_above_comes_from_the_outside_in(self) -> None:
        more = "Tenant pays for the damage and for the hay that such an animal eats in a year, and for its bed."
        goat = f"2.2.2 Goats. Tenant shall keep a goat. {more}"
        start = ["2. Covenants 7", "2.2 Animals 8", f"1. Term. {more}"]
        for lines, wanted in (
            ([f"2. Covenants. {more}", f"2.1 Halls. {more}", "2.2 Animals.", f"2.2.1 Dogs. {more}"], ["Part of 2. Covenants, which", "Part of 2.2 Animals<"]),
            (["ARTICLE 2", "COVENANTS", f"2.1 Halls. {more}", "1. in the morning,", "2. and at noon.", f"2.2 Animals. {more}", f"2.2.1 Dogs. {more}"], ["Part of ARTICLE 2 COVENANTS<", "Part of 2.2 Animals, which"]),
        ):  # fmt: skip
            text = self.printed([*start, *lines, goat, "Exhibit C", f"2. Hall Rule. {more}"], "2.2.2", "Tenant shall keep a goat.")[2]
            places = [text.index(one) for one in [*wanted, "Clause 2.2.2 Goats<", "<blockquote>"]]
            self.assertEqual(places, sorted(places), wanted)
            self.assertEqual(text.count("Part of "), 2)

    def test_a_long_clause_is_there_as_a_whole(self) -> None:
        goat = "Tenant shall keep a goat."
        clause = f"1. Use. {' '.join(f'Word{n}' for n in range(1000))}. {goat} The foregoing does not apply. {'And so on. ' * 500}End."
        self.assertEqual(self.printed([clause], "1", goat)[0].whole, [clause])

    def test_the_same_words_in_two_senses(self) -> None:
        goat = "keep a goat on the roof"
        clause = f"1. Use. Tenant may {goat} in May. Tenant pays. In June Tenant shall not {goat}."
        pile, lines = Pile(":memory:"), [clause]
        pile.db.execute("INSERT INTO leases VALUES (1, 'https://example.test/1', 'lease', ?, 'kept', '')", (clause,))
        pile.db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, '1', 'Use', '', 0, ?)", (clause,))
        fixed = {"who": "tenant", "duty": "must not", "what": goat, "limit": "", "trigger": ""}
        line = json.dumps({"lease": "https://example.test/1", "clause": "1", "quote": goat, **fixed})
        self.assertIn("more than one sentence of the clause", read([line], pile).refused[0][1])
        self.assertEqual(self.printed(lines, "1", f"In June Tenant shall not {goat}.")[0].quotes, [f"In June Tenant shall not {goat}."])
        inside = [f"1. Use. If asked, Tenant shall {goat}. Tenant shall {goat}.", f"1. Use. Tenant shall {goat}. If asked, Tenant shall {goat}."]
        for clause in inside:
            self.assertEqual(self.printed([clause], "1", f"Tenant shall {goat}.")[0].marked, [f"Tenant shall {goat}."])
            self.assertEqual(self.printed([clause], "1", f"If asked, Tenant shall {goat}.")[0].marked, [f"If asked, Tenant shall {goat}."])
        twice = f"1. Use. Tenant shall {goat}. Tenant pays. Tenant shall {goat}."
        self.assertEqual(self.printed([twice], "1", goat)[0].quotes, [f"Tenant shall {goat}."])
        lists = f"1. Use. Tenant shall: (a) pay; (b) {goat}; (c) sing. Tenant shall not: (a) smoke; (b) {goat}; (c) dance."
        self.assertEqual(self.printed([lists], "1", f"(b) {goat};")[1], ["its words stand in the clause twice, in different sentences"])

    def test_paper_says_where_a_clause_goes_on(self) -> None:
        goat = "Tenant shall keep a goat."
        for clause, around in ((f"{goat} If Landlord objects, the foregoing shall not apply.", "after"), (f"Tenant pays. {goat}", "before"), (f"A pays. {goat} B pays.", "before and after"), (goat, "")):
            text = self.printed([f"1. Use. {clause}"], "1", goat)[2]
            self.assertEqual(re.findall(r'<p class="paper">The clause says more (.*) this', text), [around] if around else [], clause)
        self.assertIn("  .paper { display: block; }", text[text.index("@media print") :])
        self.assertIn("  details, .screen { display: none; }", text)

    def test_a_label_that_may_say_the_opposite(self) -> None:
        more = "Tenant pays for the damage and for the hay that such an animal eats in a year, and for its bed."
        nothing = f"1. Term. {more}"
        for lines, duty, hint in (
            ([nothing, "2. Covenants. Tenant shall not do any of the following at any time:", f"2.1 Halls. {more}", f"2.2 Keep a goat outside. {more}"], "must", '"not"'),
            ([nothing, f"2. Covenants. {more}", f"2.1 Halls. {more}", f"2.2 Unless Landlord objects, keep a goat outside. {more}"], "may", '"Unless"'),
            ([nothing, f"2. Covenants. {more}", f"2.1 Halls. {more}", f"2.2 Tenant shall keep a goat outside. {more}"], "must not", "no such word"),
            ([nothing, f"2. Covenants. {more}", f"2.1 Halls. {more}", f"2.2 Tenant shall keep a goat outside. {more}"], "must", ""),
            ([nothing, f"2. Covenants. {more}", f"2.1 Halls. {more}", f"2.2 Tenant shall never keep a goat outside. {more}"], "must not", ""),
            ([nothing, "2. Covenants.", f"2.1 Halls. {more}", "2.2 Tenant shall not at any time:", f"2.2.1 Smoke in the hall. {more}", f"2.2.2 Keep a goat outside. {more}"], "must", '"not"'),
            ([nothing, f"2. Prohibited Uses. Keep a goat outside. {more}"], "must not", ""), ([nothing, f"2. Prohibited Uses. Keep a goat outside. {more}"], "must", '"Prohibited"'),
            ([nothing, "2. Uses. Tenant shall not do this: (gg) Keep a goat outside. (hh) Sing."], "must", '"not"'),
            ([nothing, f"2. Uses. Tenant shall not do what follows. {more}\n(ff) Sing.\n(gg) Keep a goat outside.", ], "must", '"not"'),
        ):  # fmt: skip
            words = next(one for one in ("Keep a goat outside.", "Unless Landlord objects, keep a goat outside.", "Tenant shall keep a goat outside.", "Tenant shall never keep a goat outside.") if one in lines[-1])
            self.printed(lines, lines[-1].split()[0].rstrip("."), words, duty=duty)
            entry = self.entries[0]
            self.assertIn(hint, entry.opposite, lines[-1])
            self.assertEqual(bool(entry.opposite), bool(hint))
            text = page(self.entries, 1, 1, TODAY)
            self.assertLess(text.index("<blockquote>"), text.index(f"Label: Tenant {duty} keep"), "the words of the lease come first")
        self.printed(["1. Use. Tenant shall keep a goat outside."], "1", "Tenant shall keep a goat outside.")
        entry = self.entries[0]
        for wrong in ('{"right": "a", "words": "b", "x": 1}', '{"right": "a", "words": 1}', '{"right": 1, "words": "b"}'):
            self.assertIn("a line with right", read([wrong], Pile(":memory:")).refused[0][1])
        self.assertNotEqual(entry.words, replace(entry, above=[("2.", "Tenant shall not:")]).words)
        self.assertNotEqual(entry.words, replace(entry, title="2. Prohibited").words)
        self.assertNotEqual(entry.words, replace(entry, demand=replace(entry.demand, duty="may")).words)

    def test_an_opposite_is_printed_only_after_somebody_has_looked(self) -> None:
        with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()) as said:
            folder = Path(name) / "sample"
            sample.make(folder)
            labels = (folder / "labels.jsonl").read_text(encoding="utf-8").splitlines()
            wrong = "\n".join(line.replace('"must not", "what": "heat popcorn', '"must", "what": "heat popcorn').replace("tenant must not: heat popcorn", "tenant must: heat popcorn") for line in labels)
            (folder / "labels.jsonl").write_text(wrong + "\n", encoding="utf-8")
            self.assertEqual(tool.booklet(folder), 1)
            asked = json.loads((folder / "to-search.json").read_text(encoding="utf-8"))
            self.assertEqual([(one["right"], one["because"]) for one in asked["look"]], [("tenant must: heat popcorn before the afternoon", 'the label says must, and the lease says "No"')])
            with (folder / "labels.jsonl").open("a", encoding="utf-8") as file:
                file.writelines(json.dumps({"alone": one["alone"], "list": one["list"]}) + "\n" for one in asked["search"])
            self.assertEqual(tool.booklet(folder), 1)
            self.assertIn("1 labels may say the opposite", said.getvalue())
            for words, code in (("0" * 16, 1), (asked["look"][0]["words"], 0)):
                with (folder / "labels.jsonl").open("a", encoding="utf-8") as file:
                    file.write(json.dumps({"right": asked["look"][0]["right"], "words": words}) + "\n")
                self.assertEqual(tool.booklet(folder), code)

    def test_the_summary_line_is_escaped_and_names_nobody(self) -> None:
        self.assertIn("Tenant must keep a &lt;b&gt;goat", self.printed(["1. Use. Tenant shall keep a goat."], "1", "Tenant shall keep a goat.", "keep a <b>goat</b>")[2])
        text = self.printed(["1. Cats & <i>Dogs</i>. Tenant shall keep a goat."], "1", "Tenant shall keep a goat.")[2]
        self.assertNotIn("<i>", text)
        self.assertIn('<h2>Clause 1. Cats &amp; &lt;i&gt;Dogs&lt;/i&gt;</h2>', text, "a title that the splitter did not see")
        for what in ("feed the goat of mossgate", "feed the goat of acme inc", "feed the hp goat"):
            left = self.printed(["1. Use. Tenant shall keep a goat."], "1", "Tenant shall keep a goat.", what, "LEASE between HP, as Landlord, and Mossgate, as Tenant.")[1]
            self.assertEqual(left, ["names a company"], what)
        lines = ["1. Use. Tenant shall not:", "1.1 Goats. Tenant shall keep a goat. Mossgate pays.", "1.2 Dogs. Tenant shall keep a dog."]
        front = "LEASE between A Tower, as Landlord, and Mossgate, as Tenant."
        self.assertEqual(self.printed(lines, "1.1", "Tenant shall keep a goat.", front=front)[1], ["names a company"], "in the whole clause")
        self.assertEqual(self.printed(lines, "1.2", "Tenant shall keep a dog.", front=front)[1], [])
        self.assertEqual(self.printed(["1. Use. Mossgate shall not:", *lines[1:]], "1.2", "Tenant shall keep a dog.", front=front)[1], ["names a company"], "above it")

    def test_a_list_with_one_demand_swapped_is_another_list(self) -> None:
        one, other = (Demand(1, "1", 0, quote, "tenant", "must", "keep a goat", "", "") for quote in ("a goat", "one goat"))
        both = fingerprint([one, other])
        self.assertEqual(both, fingerprint([other, one, one]))
        for swapped in (replace(one, what="keep a cow"), replace(one, quote="the goat"), replace(one, duty="may")):
            self.assertNotEqual(both, fingerprint([swapped, other]))

    def test_names(self) -> None:
        opening = "OFFICE LEASE between Blue Heron Tower, as Landlord, and Mossgate, as Tenant.\n1. Use."
        capitals = "LEASE made BETWEEN ONE PARK TOWER, as Landlord, AND MOSSGATE, as Tenant, BY their officers."
        lines = "LEASE\nLandlord: One Park Tower\n2. Tenant: Mossgate\nTENANT: HP"
        for lease, quote, named in (
            (opening, "Tenant shall feed the heron.", True), (opening, "Mossgate shall pay.", True), (opening, "Example Inc. shall pay.", True), (opening, "Example, L.P. shall pay.", True),
            (opening, "Tenant shall pay Landlord.", False), (opening, "Tenant shall keep the Building in trust.", False), (opening, "ACME, INC. shall pay.", True),
            (opening, "ACME CORPORATION shall pay.", True), (capitals, "Mossgate shall pay.", True), (capitals, "Tenant keeps one tower in the park.", False),
            (capitals, "Tenant shall sweep One Park Tower.", True), (lines, "Mossgate shall pay.", True), (lines, "One Park Tower may enter.", True), (lines, "HP shall pay.", True),
            (lines, "Tenant shall keep one goat.", False), ("LEASE\nTenant's Name: Mossgate", "Mossgate shall pay.", True), ('LEASE\n"Tenant" means Mossgate.', "Mossgate shall pay.", True),
        ):  # fmt: skip
            self.assertEqual(names_a_company(quote, lease), named, quote)

    def test_no_saved_page_has_the_name_of_a_file_of_the_tool(self) -> None:
        with tempfile.TemporaryDirectory() as name:
            for own in ("booklet.html", "Booklet.html", "to-search.json", "links.tsv", "pile.sqlite"):
                (Path(name) / "links.tsv").write_text(f"{own}\thttps://example.test/a", encoding="utf-8")
                with self.assertRaises(ValueError, msg=own):
                    tool.listed(Path(name))

    def test_a_short_sentence_inside_a_longer_one_ends_in_a_booklet(self) -> None:
        short, long = "Tenant shall pay for the goat.", "If asked, Tenant shall pay for the goat."
        for text in (f"{short} {long}", f"{long} {short}"):
            with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
                folder, clause = Path(name), f"1. Goats. {text}"
                with contextlib.closing(Pile(folder / "pile.sqlite").db) as db, db:
                    db.execute("INSERT INTO leases VALUES (1, 'https://example.test/1', 'lease', ?, 'kept', '')", (clause,))
                    db.execute("INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (1, '1', 'Goats', '', 0, ?)", (clause,))
                fixed = {"lease": "https://example.test/1", "clause": "1", "who": "tenant", "duty": "must", "limit": "", "trigger": "", "odd": 9}
                keys = ["tenant must: pay for goats", "tenant must: pay when asked"]
                lines = [{**fixed, "quote": quote, "what": key.split(": ")[1]} for quote, key in zip((short, long), keys, strict=True)]
                for rows, settled in ((lines[:1], False), ([*lines, {"different": keys}], True)):
                    (folder / "labels.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
                    self.assertEqual(tool.tally(folder)[2], settled, text)
                self.assertEqual(tool.booklet(folder), 1)
                with (folder / "labels.jsonl").open("a", encoding="utf-8") as file:
                    asked = json.loads((folder / "to-search.json").read_text(encoding="utf-8"))["search"]
                    file.writelines(json.dumps({"alone": one["alone"], "list": one["list"]}) + "\n" for one in asked)
                self.assertEqual(tool.booklet(folder), 0)
                seen = Page((folder / "booklet.html").read_text(encoding="utf-8"))
                self.assertEqual((seen.quotes, seen.marked), ([short, long], [short, long]))


if __name__ == "__main__":
    many = int(sys.argv[1]) if len(sys.argv) > 1 else 150
    wrong = [seed for seed in range(1_000_000, 1_000_000 + many) if odd_pile(seed)]
    print(f"{many} odd piles from seed 1000000 on, {len(wrong)} pages wrong {wrong[:5]}")
