"""Odd papers for the judge, and copies of leases, each with the truth about it, to count wrong verdicts.

    uv run python -m tests.odd_papers --count 2000 --seed 1

Half of the papers are office leases under odd names. The others only look like one: they have the same
clauses under the name of another paper. "Kept by mistake" is the number that matters.
"""

import argparse
import re
from collections import Counter

from lease_pile.clean import paragraphs
from lease_pile.judge import SAME_LEASE, problem, shingles, similarity
from lease_pile.split import split
from tests.odd import TITLES, WHAT, WHEN, WHO, _Maker

GOOD = (
    "OFFICE LEASE", "LEASE", "LEASE AGREEMENT", "OFFICE BUILDING LEASE", "AMENDED AND RESTATED OFFICE LEASE", "STANDARD FORM OF OFFICE LEASE", "LEASE OF OFFICE SPACE",
    "AGREEMENT OF LEASE", "FULL SERVICE GROSS OFFICE LEASE", "EX-10.1|OFFICE LEASE", "Exhibit 10.12|LEASE AGREEMENT", "SUMMARY OF BASIC LEASE INFORMATION|OFFICE LEASE",
    "BASIC LEASE PROVISIONS|OFFICE LEASE", "OFFICE LEASE|Renewal Option: One, of five years", "OFFICE LEASE|Guaranty: None", "OFFICE LEASE|SAMPLE TOWER", "SAMPLE TOWER|OFFICE LEASE",
    "OFFICE LEASE|SUMMARY OF BASIC LEASE INFORMATION", "LEASE AGREEMENT|by and between", "TRIPLE NET OFFICE LEASE",
    "DEED OF LEASE", "INDENTURE OF LEASE", "LEASE|BASIC TERMS", "OFFICE LEASE|TERMS AND CONDITIONS", "OFFICE LEASE|Consent of lender: Not needed", "SAMPLE TOWER|LEASE|SAMPLE CO.",
    "LEASE NO. 4411", "LEASE AGREEMENT DATED AS OF MAY 1, 2019", "OFFICE LEASE BETWEEN ONE AND TWO", "LEASE - SUITE 400", "Execution Version|OFFICE LEASE", "NNN LEASE",
    "Guaranty: None|Renewal Option: One, of five years|OFFICE LEASE",
)  # fmt: skip
OTHER = (
    "FIRST AMENDMENT TO OFFICE LEASE", "OFFICE LEASE|SECOND AMENDMENT", "AMENDMENT NO. 3|TO|LEASE AGREEMENT", "SUBLEASE", "OFFICE SUBLEASE AGREEMENT", "SUB-LEASE", "SUBLEASE AGREEMENT|SAMPLE TOWER",
    "SUMMARY OF LEASE", "LEASE ABSTRACT", "SUMMARY OF PRINCIPAL LEASE TERMS", "GUARANTY OF LEASE", "GUARANTEE OF OFFICE LEASE", "LEASE GUARANTY", "RULES AND REGULATIONS", "BUILDING RULES",
    "OFFICE BUILDING RULES AND REGULATIONS", "RULES OF THE BUILDING|Attached to the Office Lease", "ASSIGNMENT AND ASSUMPTION OF LEASE", "LEASE TERMINATION AGREEMENT", "MEMORANDUM OF LEASE",
    "CONSENT TO SUBLEASE", "TENANT ESTOPPEL CERTIFICATE|OFFICE LEASE", "ADDENDUM TO OFFICE LEASE", "LEASE EXTENSION AGREEMENT", "WORK LETTER|OFFICE LEASE", "Exhibit 10.4|FIRST AMENDMENT TO LEASE",
    "SAMPLE TOWER|SUBLEASE", "Exhibit C|RULES AND REGULATIONS", "OFFICE LEASE|GUARANTY",
    "LEASE COMMENCEMENT DATE AGREEMENT", "COMMENCEMENT LETTER|OFFICE LEASE", "SUBORDINATION, NON-DISTURBANCE AND ATTORNMENT AGREEMENT|OFFICE LEASE", "LEASE TERM SHEET", "NOTICE OF LEASE",
    "SHORT FORM OF LEASE", "LEASE BUYOUT AGREEMENT", "SIDE LETTER TO OFFICE LEASE", "OPTION TO LEASE", "PARKING LICENSE AGREEMENT|OFFICE LEASE", "TENANT HANDBOOK|OFFICE LEASE", "LEASE CANCELLATION AGREEMENT",
    "GROUND LEASE", "WAREHOUSE LEASE", "EQUIPMENT LEASE", "EXHIBIT D TO OFFICE LEASE", "EARLY OCCUPANCY AGREEMENT|OFFICE LEASE", "LEASE INDEMNITY", "SCHEDULE OF LEASES", "LEASE RIDER",
)  # fmt: skip
FIRST_WORDS = (
    "First Amendment to Lease",
    "Sublease",
    "Amendment No. 2 to Office Lease",
    "Guaranty of Lease",
    "Assignment of Lease",
    "Agreement to Amend Office Lease",
    "Lease Termination Agreement",
    "Summary of Lease",
)
"""How the first sentence of an untitled paper goes on behind "This"."""


def body(m: _Maker, shared: list[str], share: float) -> list[tuple[str, str]]:
    """The title and text of each clause. `share` of them come word for word from a form that many landlords use."""
    names = ["Premises", "Use", *m.dice.sample([one for one in TITLES if one not in {"Premises", "Use"}], 20)]
    clauses = []
    for name in names:
        own = " ".join(
            f"{m.dice.choice(WHO)} {m.dice.choice(WHAT)} {m.dice.choice(WHEN).format(n=m.dice.randint(1, 30))} for {m.word()} {m.word()}."
            for _ in range(9)
        )
        clauses.append((name, m.dice.choice(shared) if m.dice.random() < share and name not in {"Premises", "Use"} else own))
    clauses[0] = ("Premises", f"Landlord leases to Tenant the office space on floor {m.dice.randint(2, 40)}. {clauses[0][1]}")
    return clauses


def page(name: str, opening: str, clauses: list[tuple[str, str]]) -> str:
    lines = [
        *name.split("|"),
        opening,
        *(f"{n}. {title}. {text}" for n, (title, text) in enumerate(clauses, 1)),
        "IN WITNESS WHEREOF, the parties have signed.",
    ]
    return "".join(f"<p>{line}</p>" for line in lines)


def papers(seed: int) -> tuple[str, str, bool]:
    """A page, its name, and whether it is an office lease."""
    m = _Maker(f"paper {seed}")
    good = seed % 2 == 0
    name = m.dice.choice(GOOD if good else OTHER)
    opening = (
        f"This {'Lease' if good else 'paper'} is made on the first day of May between {m.word()} Holdings, Landlord, and {m.word()} Co., Tenant."
    )
    if not good and m.dice.random() < 0.25:
        # The name of the paper only in its first sentence.
        name, opening = "Exhibit 10.2", opening.replace("paper", m.dice.choice(FIRST_WORDS))
    return page(name, opening, body(m, [], 0.0)), f"{name} / {opening[:40]}", good


def pair(seed: int) -> tuple[str, str, str]:
    """Two leases, and what they are to each other: a copy, or two leases that have a part of a form in common."""
    m = _Maker(f"pair {seed}")
    form = [
        " ".join(f"{m.dice.choice(WHO)} {m.dice.choice(WHAT)} {m.dice.choice(WHEN).format(n=n)} for {m.word()} {m.word()}." for n in range(9))
        for _ in range(60)
    ]
    opening = "This Lease is made between {} Holdings, as Landlord, and {} Co., as Tenant."
    first = body(m, form, 0.5)
    one = page("OFFICE LEASE", opening.format(m.word(), m.word()), first)
    if seed % 2:
        return one, page("OFFICE LEASE", opening.format(m.word(), m.word()), body(m, form, m.dice.choice((0.0, 0.5, 0.9)))), "two leases"
    changed = [
        (title, re.sub(r"\b(\d+|ten|thirty|first)\b", lambda hit: hit[0] if m.dice.random() < 0.7 else m.word(), text)) for title, text in first
    ]
    if m.dice.random() < 0.5:
        changed.insert(m.dice.randint(3, 15), ("Added Term", f"Tenant shall {m.word()} the {m.word()} at the end of each year."))
    if m.dice.random() < 0.5:
        del changed[m.dice.randint(4, 15)]
    return one, page("LEASE AGREEMENT", opening.format(m.word(), m.word()), changed), "copy"


def verdict(html: str) -> str | None:
    lines = paragraphs(html)
    return problem(lines, split(lines).clauses)


def count(seed: int, number: int) -> tuple[Counter[str], Counter[str]]:
    marks: Counter[str] = Counter()
    wrong: Counter[str] = Counter()
    for at in range(seed * 1_000_000, seed * 1_000_000 + number):
        html, name, good = papers(at)
        reason = verdict(html)
        mark = ("kept" if reason is None else "refused") + (" rightly" if good == (reason is None) else " by mistake")
        marks[mark] += 1
        if "mistake" in mark:
            wrong[f"{mark}: {name} ({reason})"] += 1
        one, other, truth = pair(at)
        alike = similarity(*(shingles("\n".join(paragraphs(side))) for side in (one, other))) > SAME_LEASE
        marks[f"{truth}, {'counted once' if alike else 'counted twice'}"] += 1
    return marks, wrong


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    marks, wrong = count(options.seed, options.count)
    print(f"seed {options.seed}, {options.count} odd papers and {options.count} pairs")
    for mark, number in sorted(marks.items()):
        print(f"{number:6}  {mark}")
    for what, number in wrong.most_common(12):
        print(f"{number:6}  {what}")


if __name__ == "__main__":
    main()
