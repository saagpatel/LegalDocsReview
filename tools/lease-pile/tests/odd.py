"""Odd but plausible leases, each with the truth about its clauses, to count how often the splitter is wrong.

    uv run python -m tests.odd --count 2000 --seed 1

Every clause carries made-up words of its own, at its beginning and at its end. A result is right when each
clause has exactly its own words. The number that matters is "wrong without a doubt".
"""

import argparse
import random
from collections import Counter
from dataclasses import dataclass

from lease_pile.clean import _list_number, paragraphs
from lease_pile.split import split

TITLES = (
    "Premises|Term|Base Rent|Additional Rent|Security Deposit|Use|Services and Utilities|Repairs|Alterations|Insurance|Indemnity|Assignment and Subletting"
    "|Entry by Landlord|Damage and Destruction|Eminent Domain|Default|Remedies of Landlord|Holding Over|Parking|Signs|Notices|Quiet Enjoyment|Governing Law"
    "|Subordination|Estoppel Certificates|Hazardous Materials|Brokers|Rules and Regulations|Surrender|Relocation|Force Majeure|Waiver of Jury Trial"
).split("|")
WHO = ("Tenant shall", "Landlord may", "Tenant shall not", "Landlord shall", "Neither party may", "Each party shall", "Tenant may")
WHAT = (
    "keep the interior in good order", "pay the sum then due", "enter the space", "change the locks", "store goods in the hall", "carry the policies named here",
    "hand over a certificate", "mend the ceiling", "place a sign at the door", "use the loading dock", "give the other a written answer", "clear any lien",
    "bring in heavy equipment", "run cables through the floor", "share the costs of the common areas", "hold keys to the store rooms",
)  # fmt: skip
WHEN = (
    "at its own cost", "on ten days of notice", "during business hours", "after the first year", "unless the law forbids it", "as Section {n} says",
    "before the Commencement Date", "within thirty (30) days", "without any claim for rent", "for a fee of $1,250.00", "if the other asks for it", "subject to Article {n}",
)  # fmt: skip


@dataclass(frozen=True)
class Odd:
    page: str
    truth: list[tuple[str, list[str]]]
    """The number of each clause and the made-up words in it."""
    ways: list[str]
    """How this lease is laid out."""


class _Maker:
    def __init__(self, seed: str) -> None:
        self.dice = random.Random(seed)
        self.ways: list[str] = []
        self.page: list[str] = []
        self.words = 0

    def way(self, kind: str, *choices: str) -> str:
        choice = self.dice.choice(choices)
        self.ways.append(f"{kind}: {choice}")
        return choice

    def word(self) -> str:
        """A made-up word that is nowhere else in this lease."""
        self.words += 1
        number, letters = self.words, ""
        while number:
            number, rest = divmod(number, 80)
            letters += "bdfghklmnprstvwz"[rest // 5] + "aeiou"[rest % 5]
        return f"Zq{letters}x"

    def sentences(self, count: int) -> str:
        pick = self.dice.choice
        return " ".join(f"{pick(WHO)} {pick(WHAT)} {pick(WHEN).format(n=self.dice.randint(1, 30))}." for _ in range(count))

    def put(self, *lines: str) -> None:
        self.page += [f"<p>{line}</p>" for line in lines]

    def row(self, *cells: str) -> None:
        self.page.append("<table><tr>" + "".join(f"<td>{cell}</td>" for cell in cells) + "</tr></table>")


def lease(seed: int) -> Odd:
    m = _Maker(f"odd {seed}")
    dice, way = m.dice, m.way
    numbering = way(
        "numbers", "1.", "1.", "1.", "Section 1.", "1)", "ARTICLE 1 / 1.1", "ARTICLE 1 / 1.01", "ARTICLE I / Section 1.1", "1. / 1.1", "1. / (a)"
    )
    place = way("number stands", "in the line", "in the line", "in a cell", "alone on its line", "title on its own line")
    title_style = way("titles", "plain", "capitals", "with a dash", "none")
    contents = way("contents", "none", "dots", "cells", "bare", "numbers alone", "with parts")
    front = way("in front", "nothing", "opening", "long opening", "short summary", "long summary", "summary in cells")
    inside = way("lists", "none", "1. items", "1. sentences", "1. titles", "(1) items", "html list", "two lists", "year table")
    odd = way("oddity", "none", "none", "gap", "reserved", "reference", "exhibit line", "short clauses", "amount alone", "twice", "number lost", "number glued", "last glued", "inserted", "signed inside", "lead-in")
    ending = way("ending", "witness", "executed", "landlord:", "landlord", "name, landlord", "exhibit only", "nothing")
    behind = way("behind", "nothing", "rules", "rules with titles", "work letter", "guaranty")
    count = dice.randint(12, 34)
    titles = [TITLES[n % len(TITLES)] for n in dice.sample(range(len(TITLES)), min(count, len(TITLES)))]
    titles += [f"Further Terms {n}" for n in range(len(titles), count)]
    two = "/" in numbering and "(a)" not in numbering
    parts = {n: dice.randint(1, 5) if two else 0 for n in range(1, count + 1)}

    def named(n: int) -> str:
        return titles[n - 1].upper() if title_style == "capitals" else titles[n - 1]

    m.put(dice.choice(("OFFICE LEASE", "LEASE AGREEMENT", "OFFICE LEASE AGREEMENT")))
    if front == "short summary":
        m.put(
            "BASIC LEASE INFORMATION",
            *(f"{n}. {item}: {m.word()}" for n, item in enumerate(("Tenant", "Building", "Rent", "Suite", "Term")[: dice.randint(3, 5)], 1)),
        )
    elif front == "long summary":
        m.put(
            "SUMMARY OF BASIC LEASE INFORMATION",
            *(f"{n}. {item}: {m.word()} {m.sentences(2)}" for n, item in enumerate(("Tenant", "Building", "Rent", "Suite", "Term", "Deposit"), 1)),
        )
    elif front == "summary in cells":
        for n, item in enumerate(("Tenant", "Building", "Rent", "Suite", "Term"), 1):
            m.row(f"{n}.", item, m.word())
    if contents != "none":
        m.put("TABLE OF CONTENTS")
        for n in range(1, count + 1):
            lines = [(f"ARTICLE {n}" if two and "ARTICLE" in numbering else f"{n}.", named(n))]
            lines += [(f"{n}.{p}", f"Part {p}") for p in range(1, parts[n] + 1)] if contents == "with parts" else []
            for number, title in lines:
                if contents == "cells":
                    m.row(number, title, str(n + 2))
                elif contents == "numbers alone":
                    m.put(number, title)
                else:
                    m.put(f"{number} {title}" + (f" . . . . . . {n + 2}" if contents == "dots" else ""))
    if "opening" in front:
        m.put(
            f"THIS LEASE is made between {m.word()} Holdings, as Landlord, and {m.word()} Co., as Tenant. "
            + m.sentences(6 if front == "long opening" else 1)
        )

    truth: list[tuple[str, list[str]]] = []

    def clause(number: str, shown: str, title: str, short: bool = False) -> None:
        first, last = m.word(), m.word()
        text = f"{first} is agreed. {'' if short else m.sentences(dice.randint(2, 7))} So says {last}."
        head = "" if title_style == "none" else f"{title} - " if title_style == "with a dash" else f"{title}. "
        if shown.startswith("LOST"):
            m.put(f"{head}{text}")
        elif shown.startswith("GLUED"):
            m.page.append(f"<p><b>{shown[5:]}</b><u>{title}</u>. {text}</p>")
        elif place == "in a cell":
            m.row(shown, f"{head}{text}")
        elif place == "alone on its line":
            m.put(shown, f"{head}{text}")
        elif place == "title on its own line" and head:
            m.put(f"{shown} {title}", text)
        else:
            m.put(f"{shown} {head}{text}")
        truth.append((number, [first, last]))

    def add(*lines: str) -> None:
        """More text for the clause at hand."""
        for line in lines:
            word = m.word()
            m.put(f"{line} {word}")
            truth[-1][1].append(word)

    special = dice.randint(3, count - 3)
    skipped = {special + k for k in range(dice.randint(1, 4))} if odd == "gap" else set()
    with_list = {dice.randint(1, count) for _ in range(3)}
    for n in range(1, count + 1):
        if n in skipped:
            continue
        short = odd == "short clauses" and dice.random() < 0.4
        if odd == "reserved" and n == special:
            m.put(f"{f'ARTICLE {n}' if two else f'{n}.'} [Reserved.] {(word := m.word())}")
            truth.append((str(n), [word]))
            continue
        if two:
            if "ARTICLE" in numbering:
                shown = f"ARTICLE {_list_number(n, 'I') if 'I /' in numbering else n}"
                m.put(shown, named(n)) if dice.random() < 0.7 else m.put(f"{shown} {named(n)}")
            else:
                m.put(f"{n}. {named(n)}")
            if odd == "lead-in" and n == special:
                m.put(f"Tenant shall do {(word := m.word())} as follows:")
                truth.append((_list_number(n, "I") if "I /" in numbering else str(n), [word]))
            for p in range(1, parts[n] + 1):
                number = f"{n}.{p:02}" if "1.01" in numbering else f"{n}.{p}"
                clause(number, f"Section {number}" if "Section" in numbering else number, f"Part {chr(64 + p)}", short)
        else:
            fate = {"number lost": "LOST", "number glued": "GLUED"}.get(odd, "") if n == special else "GLUED" if odd == "last glued" and n == count else ""
            clause(str(n), fate + {"1)": f"{n})", "Section 1.": f"Section {n}."}.get(numbering, f"{n}."), named(n), short)
            if "(a)" in numbering:
                add(*(f"({'abcde'[k]}) {m.sentences(1)}" for k in range(dice.randint(2, 5))))
        if n in with_list:
            for _ in range(2 if inside == "two lists" else 1):
                size = dice.randint(2, 7)
                if inside in {"1. items", "two lists"}:
                    add(*(f"{k}. the {dice.choice(WHAT)} part," for k in range(1, size)), f"{size}. and the rest.")
                elif inside == "1. sentences":
                    add(*(f"{k}. {m.sentences(2)}" for k in range(1, size + 1)))
                elif inside == "1. titles":
                    add(*(f"{k}. {dice.choice(TITLES)}. {m.sentences(2)}" for k in range(1, size + 1)))
                elif inside == "(1) items":
                    add(*(f"({k}) {m.sentences(1)}" for k in range(1, size + 1)))
                elif inside == "html list":
                    words = [m.word() for _ in range(size)]
                    m.page.append("<ol>" + "".join(f"<li>{m.sentences(1)} {word}</li>" for word in words) + "</ol>")
                    truth[-1][1].extend(words)
                elif inside == "year table":
                    for k in range(1, size + 1):
                        m.row(str(k), f"${dice.randint(20, 60)}.{dice.randint(10, 99)}")
        if n == special:
            if odd == "reference":
                add(f"Section {dice.randint(1, count)} of this Lease applies too. {m.sentences(1)}")
            elif odd == "exhibit line":
                m.put(dice.choice(("Exhibit A - Floor Plan", "Schedule 1", "Exhibit B")))
            elif odd == "signed inside":
                m.put("IN WITNESS WHEREOF, the parties have signed.", f"By: {m.word()}", "RIDER TO LEASE")
            elif odd == "amount alone":
                add("Rent for each square foot:")
                m.put(f"{dice.randint(2, 40)}.{dice.randint(10, 99)}")
            elif odd == "inserted" and not two:
                clause(f"{n}A", f"{n}A.", "Added Term")
            elif odd == "twice" and not two:
                clause(str(n), f"{n}.", "Added Term")
        if dice.random() < 0.3:
            m.page.append(f"<p align=center>- {n} -</p><hr>")
    if ending not in {"exhibit only", "nothing"}:
        m.put(
            {
                "witness": "IN WITNESS WHEREOF, the parties have signed this Lease.",
                "executed": "EXECUTED as of the date above.",
                "name, landlord": f"{m.word()} LLC, Landlord",
            }.get(ending, ending.upper())
        )
        m.put(f"By: {m.word()}", f"Name: {m.word()}")
    if behind != "nothing" or ending == "exhibit only":
        m.put({"work letter": "WORK LETTER", "guaranty": "GUARANTY OF LEASE"}.get(behind, "EXHIBIT C"))
        if behind.startswith("rules"):
            m.put("RULES AND REGULATIONS")
        for n in range(1, dice.randint(5, 30)):
            m.put(f"{n}. {'Hall Rule. ' if 'titles' in behind else ''}{m.word()} {m.sentences(1)}")
    return Odd("\n".join(m.page), truth, m.ways)


def mark(one: Odd) -> str:
    """right, right with a doubt, wrong with a doubt, or wrong without a doubt."""
    got = split(paragraphs(one.page))
    found = [(clause.number, [word.strip(".") for word in clause.text.split() if word.startswith("Zq")]) for clause in got.clauses]
    return ("right" if found == one.truth else "wrong") + (" with a doubt" if got.doubts else " without a doubt")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    marks: Counter[str] = Counter()
    blame: Counter[str] = Counter()
    silent: list[int] = []
    for seed in range(options.seed * 1_000_000, options.seed * 1_000_000 + options.count):
        one = lease(seed)
        marks[verdict := mark(one)] += 1
        if verdict == "wrong without a doubt":
            silent.append(seed)
            blame.update(one.ways)
    print(f"seed {options.seed}, {options.count} odd leases")
    for verdict, number in sorted(marks.items()):
        print(f"{number:6}  {verdict}")
    print("Most frequent in the silent errors:", ", ".join(f"{way} ({number})" for way, number in blame.most_common(8)))
    print("The first of them:", silent[:12])


if __name__ == "__main__":
    main()
