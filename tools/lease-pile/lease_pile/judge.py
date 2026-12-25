"""Says why a paper is not a usable office lease, and how alike two leases are."""

import re
from statistics import median

from .split import Clause

OTHER_PAPER = re.compile(
    r"\b(amend(ment|ing)?|modif(ication|ying|y)|supplement|addendum|rider|sub[- ]?(lease|let)|assignment|assumption|terminat(ion|ing|e)|cancell?ation|buy-?out"
    r"|surrender|extension|renewal|guarant(y|ee)|memorandum|estoppel|letter|consent|commencement|subordination|licen[cs]e|handbook|notice|purchase|occupancy|exhibit [a-z] to|short form|option to|term sheet)\b"
)
RULES = re.compile(r"\brules\b(,? (and|&|or) regulations)?")
SUMMARY = re.compile(r"\b(summary|abstract|information|provisions|terms)\b")
LEASE = re.compile(
    r"((.+ )?(agreement|deed|indenture|contract|form) of lease|(?!.* of lease).*\blease)( agreement| contract)?(\W*|,? (of|for|by|between|dated|no\.?|number) .+| \W.*)"
)
"""A line that names a lease: the word stands at its end, or before the space that is let."""
OTHER_SPACE = re.compile(
    r"\b(ground|land|warehouse|industrial|retail|store|restaurant|rooftop|apartment|residential|house|equipment|vehicle|farm|hangar|laboratory) lease\b"
)
# The office space itself, not the office of a party: "with offices at 1 Main Street".
OFFICE = re.compile(r"(?<!principal )(?<!executive )(?<!registered )(?<!home )\boffices?\b(?! (of|at|located)\b)", re.IGNORECASE)
SHORT = 60
SAME_LEASE = 0.8
"""Two papers that share more of their wording than this are one lease."""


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
    if OTHER_SPACE.search(name) and "office" not in name:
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
    space = [c.text for c in clauses if re.search(r"premises|\buse\b", f"{c.article} {c.heading}", re.IGNORECASE)]
    # What stands in front of the first clause can be a page that sums up the lease, with its permitted use.
    space.append("\n".join(front) if clauses else "")
    if not any(OFFICE.search(one) for one in space):
        return "neither the front nor the clauses on premises and use say office"
    if len(re.findall(r"\b(tenant|lessee)\b", text, re.IGNORECASE)) < 40:
        return "hardly mentions a tenant"
    if len(clauses) < 15:
        return "fewer than 15 numbered clauses found"
    if median(len(c.text) for c in clauses) < 100:
        return "the numbers found belong to a list, not to clauses"
    return None


def shingles(text: str) -> set[int]:
    words = re.findall(r"[a-z0-9']+", text.lower())
    return {hash(tuple(words[i : i + 5])) for i in range(len(words) - 4)}


def similarity(a: set[int], b: set[int]) -> float:
    """How much of the shorter lease's wording is in the longer one, from 0 to 1."""
    if not a or not b:
        return 0.0
    return len(a & b) / min(len(a), len(b))
