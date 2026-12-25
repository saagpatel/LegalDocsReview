"""Says why a paper is not a usable office lease, and how alike two leases are."""

import re
from statistics import median

from .split import Clause

OTHER_PAPER = re.compile(
    r"\b(amend(ment|ing)?|modif(ication|ying|y)|supplement(al)?|addendum|rider|sub[- ]?(lease|let)|assignment|assumption|terminat(ion|ing|e)|cancell?ation|buy-?out"
    r"|surrender|extension|renewal|guarant(y|ee)|memorandum|estoppel|letter|consent|commencement|subordination|licen[cs]e|handbook|notice|purchase|occupancy|exhibit [a-z] to|short form|option to|term sheet)\b"
)
RULES = re.compile(r"\brules\b(,? (and|&|or) regulations)?")
SUMMARY = re.compile(r"\b(summary|abstract|information|provisions|terms)\b")
LEASE = re.compile(
    r"((.+ )?(agreement|deed|indenture|contract|form) of lease|(?!.* of lease).*\blease)( agreement| contract)?(\W*|,? (of|for|by|between|dated|no\.?|number) .+| \W.*)"
)
"""A line that names a lease: the word stands at its end, or before the space that is let."""
OTHER_SPACE = re.compile(
    r"\b(ground|land|warehouse|industrial|retail|store|shop|restaurant|rooftop|apartment|residential|house|equipment|vehicle|farm|hangar|laboratory) lease\b"
)
SUBLEASE = re.compile(r"\bsub[- ]?(landlord|lessor|tenant|lessee)\b|\blicensor\b|\blicenses to\b", re.IGNORECASE)
"""Parties that only a sublease or a license has. In the opening or the clause on the premises they name who signs."""
MIXED = re.compile(
    r"\b(warehous\w+|manufactur\w+|industrial|factory|retail|shops?|showroom|restaurant|cafe|laborator\w+)\b"
    r"|\b(?:leases?|lets?|rents?|demises?) to \w+ [^.]{0,80}?\b(land(?! (?:on|upon|under)\b)|acres?|parcel|equipment|machinery|copiers?|vehicles)\b",
    re.IGNORECASE,
)
"""What the space may be besides an office, anywhere in these clauses, and what else can be let."""
# The office space itself, not the office of a party ("with offices at 1 Main Street") nor a shop in an office building.
OFFICE = re.compile(
    r"(?<!principal )(?<!registered )(?<!home )(?<!its )(?<!their )(?<!'s )(?<!\u2019s )"
    r"\b(offices|(?<!executive )office)\b(?! (of|at|located|building|tower|park|complex|equipment|furniture|supplies)\b)",
    re.IGNORECASE,
)
SHORT = 60
SAME_LEASE = 0.8
"""Two papers that share more of their wording than this are one lease."""


PLAINLY = re.compile(
    r"\boffice space\b|(?<!related )(?<!and )(?<!incidental )(?<!ancillary )(?<!home )\boffice (use|purposes?|work|only|suite)\b"
    r"|\b(general|business|administrative|professional|corporate|law)( and \w+)? offices?\b|\b(for|as) offices\b",
    re.IGNORECASE,
)
"""Says that the space is let as an office, and not only that somebody may keep one in it."""


def _is_a_detail(line: str) -> bool:
    """A line about the lease, such as "Guaranty: None", and not its name."""
    return (":" in line and "lease" not in line.lower()) or bool(re.match(r"(renewal|extension) options?\b", line, re.IGNORECASE))


def title(lines: list[str]) -> list[str]:
    """The name of the paper, in small letters: its first lines, up to the one that says lease and the one behind it."""
    top: list[str] = []
    for at, line in enumerate(lines[:20], 1):
        if len(line) > 200 or re.match(r"(table of )?contents\b|\d{1,3}[.)]\s|(article|section) |this ", line, re.IGNORECASE):
            break
        if _is_a_detail(line):
            continue
        top.append(line.lower())
        # A page in front that sums up the lease is not its name.
        if "lease" in top[-1] and not SUMMARY.search(top[-1]):
            # "OFFICE LEASE" can stand above "FIRST AMENDMENT".
            after = lines[at].lower() if at < len(lines) else ""
            return [*top, after] if len(after) < SHORT and not _is_a_detail(after) else top
    return top


def problem(lines: list[str], clauses: list[Clause]) -> str | None:
    """Why this is not a usable office lease, or None when it is."""
    text = "\n".join(lines)
    top = title(lines)
    name = " ".join(top)
    first = next((line for line in lines if len(line) > 60), "").lower()[:200]
    if len(text) < 15_000:
        return "too short to be a whole lease"
    # "Amended and restated" is a whole lease again.
    if OTHER_PAPER.search(name) or re.search(r"\bthis (\w+ ){0,3}" + OTHER_PAPER.pattern, first):
        return "an amendment, a sublease, a guaranty or another paper about a lease"
    if RULES.search(name) or re.match(r"(the following |these )?(building )?rules\b", first):
        return "a set of building rules"
    if OTHER_SPACE.search(name) and ("office" not in name or "equipment" in name):
        return "the lease of something else than an office"
    named = [line for line in top if "lease" in line]
    if not named and not re.search(r"\bthis ((office|building) |(agreement|deed|indenture|contract) of )?lease\b", first):
        return "neither the title nor the first sentence says that it is a lease"
    front = text[: clauses[0].start].split("\n") if clauses else lines
    if named and all(SUMMARY.search(line) for line in named):
        # The lease itself can still follow behind a page that sums it up, but not behind its own clauses.
        if not any(len(line) <= SHORT and LEASE.fullmatch(line.lower()) and not SUMMARY.search(line.lower()) for line in front):
            return "a summary of a lease"
    elif named and not any(LEASE.fullmatch(line) for line in named):
        return "its title is not one that is known for a lease"
    space = _space(text, clauses)
    if any(SUBLEASE.search(one) for one in space[:1] + [c.text for c in clauses if "premises" in f"{c.article} {c.heading}".lower()]):
        return "a sublease or a license, by the names of its parties"
    if not any(OFFICE.search(one) for one in space):
        return "neither the front nor the clauses on premises and use say office"
    if len(re.findall(r"\b(tenant|lessee)\b", text, re.IGNORECASE)) < 40:
        return "hardly mentions a tenant"
    if len(clauses) < 15:
        return "fewer than 15 numbered clauses found"
    if median(len(c.text) for c in clauses) < 100:
        return "the numbers found belong to a list, not to clauses"
    return None


def _space(text: str, clauses: list[Clause]) -> list[str]:
    """What stands in front of the first clause, and the clauses on premises and use.

    The front can be a page that sums up the lease, with its permitted use.
    """
    front = text[: clauses[0].start] if clauses else ""
    return [front, *(c.text for c in clauses if re.search(r"premises|\buse\b", f"{c.article} {c.heading}", re.IGNORECASE))]


def mixed(lines: list[str], clauses: list[Clause]) -> str | None:
    """Why an office lease may be the lease of something else as well: somebody has to look."""
    space = _space("\n".join(lines), clauses)
    # The name of the paper says nothing yet: "LEASE OF OFFICE SPACE" can stand above a clinic.
    front = "\n".join(line for line in space[0].split("\n") if line.lower() not in title(lines))
    if not any(PLAINLY.search(one) for one in [front, *space[1:]]):
        return "an office is only mentioned in passing"
    for one in [" ".join(title(lines)), *space]:
        if found := MIXED.search(one):
            return f"the title, premises or use names something else than an office: {(found[1] or found[2]).lower()}"
    return None


def shingles(text: str) -> set[int]:
    words = re.findall(r"[a-z0-9']+", text.lower())
    return {hash(tuple(words[i : i + 5])) for i in range(len(words) - 4)}


def similarity(a: set[int], b: set[int]) -> float:
    """How much of the shorter lease's wording is in the longer one, from 0 to 1."""
    if not a or not b:
        return 0.0
    return len(a & b) / min(len(a), len(b))
