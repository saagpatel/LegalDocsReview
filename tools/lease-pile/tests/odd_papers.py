"""Odd papers for the judge, and copies of leases, each with the truth about it, to count wrong verdicts.

    uv run python -m tests.odd_papers --count 2000 --seed 1

Half of the papers are office leases under odd names. The others only look like one: they have the name of another
paper, or a plain name and the premises of something else. "Other paper kept" is the number that matters.
"""

import argparse
from collections import Counter
from statistics import median

from lease_pile.clean import paragraphs
from lease_pile.judge import SAME_LEASE, mixed, problem, shingles, similarity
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
# How the first sentence of an untitled paper goes on behind "This".
FIRST_WORDS = (
    "First Amendment to Lease", "Sublease", "Amendment No. 2 to Office Lease", "Guaranty of Lease", "Assignment of Lease", "Agreement to Amend Office Lease",
    "Lease Termination Agreement", "Summary of Lease",
)  # fmt: skip

OFFICES = (
    ("Landlord leases to Tenant the office space on floor 9.", "Tenant shall use the Premises for general office work."),
    ("Landlord leases to Tenant suite 410 of the office building at 1 Main Street.", "The Premises are for general office use and nothing else."),
    ("Tenant takes about 8,000 rentable square feet on the ninth floor.", "Tenant shall use the Premises as business and executive offices, with normal office equipment."),
    ("The Premises are the space shown on the plan, in the Building on the land under it.", "Permitted Use: general office and administrative purposes."),
)
NO_OFFICES = (
    ("Landlord leases to Tenant a warehouse of 84,000 square feet.", "Tenant shall use the Premises for storage and related office use."),
    ("Landlord leases to Tenant a shop on the ground floor of the office building.", "Tenant shall use the Premises to sell shoes."),
    ("Lessor leases to Lessee twelve copiers for use at its offices.", "Lessee shall use them at its offices only."),
    ("Landlord leases to Tenant twelve acres of land.", "Tenant shall use the Premises to grow trees and may put up an office."),
    ("Landlord leases to Tenant the plant on Mill Road.", "Tenant shall use the Premises for manufacturing pumps, with offices for its staff."),
    ("Landlord leases to Tenant a restaurant.", "Tenant shall use the Premises as a restaurant with a back office."),
    ("Sublandlord sublets to Subtenant the office space on floor 9.", "Subtenant shall use the Premises for general office work."),
    ("Landlord leases to Tenant the medical laboratory on floor 2.", "Tenant shall use the Premises as a laboratory and office."),
    ("Landlord leases to Tenant a dental clinic.", "Tenant shall use the Premises as a clinic with a front office."),
    ("Landlord leases to Tenant the hangar at the north field.", "Tenant shall store aircraft and may keep an office there."),
)
"""What the clauses on premises and use say. The second kind stands under a plain title such as LEASE AGREEMENT."""


def body(m: _Maker, space: tuple[str, str] = OFFICES[0]) -> list[tuple[str, str]]:
    """The title and text of each clause, with `space` in the clauses on premises and use."""
    clauses = []
    for name in ["Premises", "Use", *m.dice.sample([one for one in TITLES if one not in {"Premises", "Use"}], 20)]:
        pick = m.dice.choice
        clauses.append((name, " ".join(f"{pick(WHO)} {pick(WHAT)} {pick(WHEN).format(n=pick(range(1, 31)))} for {m.word()} {m.word()}." for _ in range(9))))
    return [(name, f"{space[at]} {text}" if at < 2 else text) for at, (name, text) in enumerate(clauses)]


def page(name: str, opening: str, clauses: list[tuple[str, str]]) -> str:
    numbered = (f"{n}. {title}. {text}" for n, (title, text) in enumerate(clauses, 1))
    lines = [*name.split("|"), opening, *numbered, "IN WITNESS WHEREOF, the parties have signed."]
    return "".join(f"<p>{line}</p>" for line in lines)


def papers(seed: int) -> tuple[str, str, bool]:
    """A page, what it is, and whether it is an office lease."""
    m = _Maker(f"paper {seed}")
    kind = ("office lease", "other name", "office lease", "other space")[seed % 4]
    good = kind == "office lease"
    name = m.dice.choice(OTHER if kind == "other name" else GOOD)
    opening = f"This {'paper' if kind == 'other name' else 'Lease'} is made on the first day of May between {m.word()} Holdings, Landlord, and {m.word()} Co., Tenant."
    if kind == "other name" and m.dice.random() < 0.25:
        # The name of the paper only in its first sentence.
        name, opening = "Exhibit 10.2", opening.replace("paper", m.dice.choice(FIRST_WORDS))
    space = m.dice.choice(NO_OFFICES if kind == "other space" else OFFICES)
    return page(name, opening, body(m, space)), f"{name} / {opening[:40]} / {space[0]}", good


def pair(seed: int) -> tuple[float, str]:
    """How alike two leases are, and how the second was made from the first."""
    m = _Maker(f"pair {seed}")
    opening = "This Lease is made between {} Holdings, as Landlord, and {} Co., as Tenant."
    first = body(m)
    if seed % 2:
        percent = (0, 1, 3, 5, 7, 10)[seed // 2 % 6]
        second = [(title, " ".join(m.word() if m.dice.random() * 100 < percent else word for word in text.split())) for title, text in first]
        kind = f"same lease, {percent:2} percent of the words changed"
    else:
        percent = (0, 50, 60, 70, 80, 90)[seed // 2 % 6]
        kept = set(m.dice.sample(range(len(first)), round(len(first) * percent / 100)))
        second = [mine if at in kept else other for at, (mine, other) in enumerate(zip(first, body(m), strict=True))]
        kind = f"another lease, {percent:2} percent of the clauses from the same form"
    pages = (page("OFFICE LEASE", opening.format(m.word(), m.word()), clauses) for clauses in (first, second))
    return similarity(*(shingles("\n".join(paragraphs(one))) for one in pages)), kind


def verdict(html: str) -> tuple[str, str]:
    lines = paragraphs(html)
    clauses = split(lines).clauses
    if reason := problem(lines, clauses):
        return "refused", reason
    return ("set apart", doubt) if (doubt := mixed(lines, clauses)) else ("kept", "")


def count(seed: int, number: int) -> tuple[Counter[str], Counter[str]]:
    marks: Counter[str] = Counter()
    wrong: Counter[str] = Counter()
    for at in range(seed * 1_000_000, seed * 1_000_000 + number):
        html, name, good = papers(at)
        status, reason = verdict(html)
        marks[f"{'office lease' if good else 'other paper'} {status}"] += 1
        if good != (status == "kept"):
            wrong[f"{status}: {name} ({reason})"] += good or status == "kept"
    return marks, +wrong


def alike(seed: int, number: int) -> dict[str, list[float]]:
    found: dict[str, list[float]] = {}
    for at in range(seed * 1_000_000, seed * 1_000_000 + number):
        score, kind = pair(at)
        found.setdefault(kind, []).append(score)
    return dict(sorted(found.items()))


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
        print(f"{number:6}  WRONG {what}")
    print("how alike: least, middle, most; and how many count as one lease")
    for kind, scores in alike(options.seed, options.count).items():
        once = sum(score > SAME_LEASE for score in scores)
        print(f"  {min(scores):.2f} {median(scores):.2f} {max(scores):.2f}  {once:5} of {len(scores)}  {kind}")


if __name__ == "__main__":
    main()
