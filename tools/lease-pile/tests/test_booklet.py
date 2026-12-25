"""The long count, 2,000 odd piles instead of 150: uv run python -m tests.test_booklet 2000"""

import contextlib
import io
import json
import random
import re
import sys
import tempfile
import unittest
from datetime import date
from html.parser import HTMLParser
from pathlib import Path

from lease_pile import __main__ as tool
from lease_pile.booklet import MADE_UP, choose, names_a_company, page
from lease_pile.count import count
from lease_pile.labels import read
from lease_pile.store import Pile
from tests import planted, sample

TODAY = date(2026, 12, 25)
PLAIN = ("paint the <b>door</b>", "pay $1,000 & no more", 'say "good day" to guests', "keep the clerk’s cat", "water a plant (softly)", "hold 1 < 2 lamps", "walk at 5% of speed")
NAMED = ("thank Zorvex daily", "call Acme Corp. first", "bow to ZORVEX staff", "wave at Quill Partners")


class Page(HTMLParser):
    """What a reader sees and where the links lead."""

    def __init__(self, text: str) -> None:
        super().__init__()
        self.quotes: list[str] = []
        self.links: list[str] = []
        self.tags: set[str] = set()
        self.inside = ""
        self.feed(text)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.tags.add(tag)
        self.inside = tag
        if tag == "blockquote":
            self.quotes.append("")
        self.links += [value or "" for name, value in attrs if name in {"href", "src"}]

    def handle_endtag(self, tag: str) -> None:
        self.inside = ""

    def handle_data(self, data: str) -> None:
        if self.inside == "blockquote":
            self.quotes[-1] += data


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
            for _ in range(2):
                named = dice.random() < 0.2
                word = "".join(dice.choices("abcdefgh", k=7))
                sentence = f"Tenant shall {dice.choice(NAMED if named else PLAIN)} for {word} each year."
                body += f" {sentence}"
                odd = dice.randint(0, 10)
                quote = sentence if dice.random() < 0.5 else f"for {word} each year"
                fixed = {"who": "tenant", "duty": "must", "what": f"do {word} each year", "limit": "", "trigger": ""}
                lines.append(json.dumps({"lease": url, "clause": str(number), "quote": quote, **fixed, "odd": odd}))
                if odd and not named:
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
    return "names somebody" if re.search("zorvex|acme|quill", " ".join(seen.quotes), re.IGNORECASE) else ""


class Booklet(unittest.TestCase):
    def test_odd_piles(self) -> None:
        for seed in range(150):
            self.assertEqual(odd_pile(seed), "", seed)

    def test_twelve_made_up_clauses_from_the_first_page_to_the_booklet(self) -> None:
        with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
            folder = Path(name) / "sample"
            self.assertEqual(sample.make(folder), 0)
            text = (folder / "booklet.html").read_text(encoding="utf-8")
            with contextlib.closing(Pile(folder / "pile.sqlite").db) as db:
                leases = dict(db.execute("SELECT url, text FROM leases"))
            said = (folder / "labels.jsonl").read_text(encoding="utf-8")
            for old, new in ((said, said[: said.rindex('{"alone"')]), ('"of": 53', '"of": 52'), ('"of": 53', '"of": "53"')):
                (folder / "labels.jsonl").write_text(said.replace(old, new), encoding="utf-8")
                self.assertEqual(tool.booklet(folder), 1, "no page while one clause was not searched for in the whole list")
                self.assertFalse((folder / "booklet.html").exists())
            (folder / "labels.jsonl").write_text(said + "{}\n", encoding="utf-8")
            self.assertEqual(tool.booklet(folder), 1, "no page from counts that are not final")
            self.assertFalse((folder / "booklet.html").exists(), "and no older page that would pass for it")
        seen = Page(text)
        self.assertEqual((len(seen.quotes), len(set(seen.links))), (12, 12))
        self.assertEqual(set(seen.quotes), {sentence for _, sentence in planted.ODD.values()})
        self.assertTrue(all(quote in leases[link] for quote, link in zip(seen.quotes, seen.links, strict=True)))
        self.assertEqual(text.count("Made-up lease for number"), 12)
        for words in (MADE_UP, "made-up office leases", "Rare in this pile only. Not legal advice.", "(made up)</title>"):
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
        text = page(entries, 100, 400, TODAY, 31)
        self.assertIn("31 more leases did not count", text)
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

    def test_names(self) -> None:
        lease = "OFFICE LEASE between Blue Heron Tower, as Landlord, and Mossgate, as Tenant.\n1. Use."
        for quote, named in (
            ("Tenant shall feed the heron.", True), ("Mossgate shall pay.", True), ("Example Inc. shall pay.", True), ("Example, L.P. shall pay.", True),
            ("Tenant shall pay Landlord.", False), ("Tenant shall keep the Building in trust.", False),
        ):  # fmt: skip
            self.assertEqual(names_a_company(quote, lease), named, quote)


if __name__ == "__main__":
    many = int(sys.argv[1]) if len(sys.argv) > 1 else 150
    wrong = [seed for seed in range(1_000_000, 1_000_000 + many) if odd_pile(seed)]
    print(f"{many} odd piles from seed 1000000 on, {len(wrong)} pages wrong {wrong[:5]}")
