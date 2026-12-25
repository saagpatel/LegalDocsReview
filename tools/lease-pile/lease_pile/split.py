"""Splits a lease at its own numbered headings, with plain code, not a model.

The signature page and the exhibits behind it are not part of any clause.
"""

import re
from dataclasses import dataclass
from statistics import median

NUMBER = re.compile(
    r"(?:(?P<word>article|section|paragraph)\s+(?P<named>\d{1,3}(?:\.\d{1,3})*|[ivxl]+)\b[.:)]?"
    r"|(?P<plain>\d{1,3}(?:\.\d{1,3})+)[.:)]?(?=\s|$)"
    r"|(?P<single>\d{1,3})[.:)](?=\s|$))\s*[-–—]?\s*",
    re.IGNORECASE,
)
# A line that can end the lease itself: the signatures, or the heading of an exhibit. It ends the
# lease only when the numbers do not carry on behind it.
BORDER = re.compile(
    r"in witness whereof\b.*|executed (by|as of|on)\b.{0,80}"
    r"|((signature page|signatures)\b.{0,60}|(building )?rules (and|&) regulations"
    r"|(exhibit|schedule|annex|appendix|rider|attachment)\s+[\"“']?([a-z]{1,2}|[ivx]+|\d{1,2})[\"”']?(\W.{0,80})?)(?<!\.)",
    re.IGNORECASE,
)
SHORT = 90
MOST_NUMBERS = 3000
"""Far more than any lease has. Keeps a page full of numbers from taking minutes."""


@dataclass(frozen=True)
class Clause:
    number: str
    """As it is printed: "7", "7.1", "IV"."""
    heading: str
    text: str
    start: int
    """Where `text` begins in the joined lease; `end` follows from its length."""
    article: str = ""
    """The title of the article it stands in, when that is a line of its own."""

    @property
    def end(self) -> int:
        return self.start + len(self.text)


@dataclass(frozen=True)
class Candidate:
    """A line that opens with a number, which may or may not be a heading."""

    start: int
    parts: tuple[int, ...]
    number: str
    heading: str
    weight: int
    after_border: int
    """How many borders stand before it."""


def _roman(value: str) -> int:
    digits = [{"i": 1, "v": 5, "x": 10, "l": 50}[c] for c in value.lower()]
    after = [*digits[1:], 0]
    return sum(-a if a < b else a for a, b in zip(digits, after, strict=True))


def _parts(value: str) -> tuple[int, ...]:
    if not value[0].isdigit():
        return (_roman(value),)
    return tuple(int(part) for part in value.split("."))


def _follows(new: tuple[int, ...], last: tuple[int, ...]) -> bool:
    """True when `new` could be the next heading after `last`: a small step on."""
    if new[0] != last[0]:
        return 0 < new[0] - last[0] <= 3 and all(part <= 1 for part in new[1:])
    # From 3 to 3.1, or from 3.4.2 to 3.5, but not from 3 to a rent of 3.50.
    level = min(len(new) - 1, len(last))
    return new > last and new[level] - (last[level] if level < len(last) else 0) <= 3


def _heading(rest: str) -> str:
    """The title after the number: up to its full stop, or the whole short line."""
    title = re.split(r"(?<=[a-z\")])[.:]\s|[.:]$|\s[-–—]\s", rest, maxsplit=1, flags=re.IGNORECASE)[0].strip()
    return title if 0 < len(title) <= SHORT else ""


def _looks_like_a_title(title: str) -> bool:
    return bool(title) and title[0].isupper() and len(title.split()) <= 10


def _without_lists(found: list[Candidate]) -> list[Candidate]:
    """Leaves out lists that start at 1 again, inside a clause or in an exhibit.

    A number can carry on the list or the lease: after clause 6 with a list of
    six, 7 is the next clause. It belongs to the list when the same number comes
    once more before another list starts, or when a border stands before the list.
    """
    kept = [found[0]]
    lists: list[tuple[int, bool]] = []
    for at, one in enumerate(found[1:], 1):
        number = one.parts[0]
        if len(one.parts) == 1:
            if number == 1:
                lists.append((1, one.after_border > kept[-1].after_border))
                continue
            while lists and lists[-1][0] + 1 != number and any(last + 1 == number for last, _ in lists):
                lists.pop()
            if lists and lists[-1][0] + 1 == number:
                behind = lists[-1][1]
                if behind or number != kept[-1].parts[0] + 1 or _comes_again(found, at):
                    lists[-1] = (number, behind)
                    continue
        if _follows(one.parts, kept[-1].parts):
            lists.clear()
        kept.append(one)
    return kept


def _comes_again(found: list[Candidate], at: int) -> bool:
    for later in found[at + 1 :]:
        if later.parts == (1,):
            return False
        if later.parts == found[at].parts:
            return True
    return False


def _best_run(found: list[Candidate]) -> list[Candidate]:
    """The most convincing sequence of headings that begins with the first one.

    A line may open with a cross reference, so a number can still turn up more
    than once. A title counts for more than none. Of two equals the earlier wins.
    """
    score = [found[0].weight] + [0] * (len(found) - 1)
    before = [-1] * len(found)
    for i, one in enumerate(found[1:], 1):
        for j in range(max(0, i - 200), i):
            if score[j] and score[j] + one.weight > score[i] and _follows(one.parts, found[j].parts):
                score[i], before[i] = score[j] + one.weight, j
    run: list[Candidate] = []
    at = max(range(len(found)), key=score.__getitem__)
    while at >= 0:
        run.append(found[at])
        at = before[at]
    return run[::-1]


def _clauses(run: list[Candidate], borders: list[int], lease: str) -> list[Clause]:
    end = next((border for border in borders if border > run[-1].start), len(lease))
    clauses = []
    article, title = 0, ""
    for at, one in enumerate(run):
        following = run[at + 1] if at + 1 < len(run) else None
        text = lease[one.start : following.start if following else end].rstrip("\n")
        # "ARTICLE 7" with its title, right above "7.1", is a heading and not a clause of its own.
        above = following and following.parts[0] == one.parts[0] and len(following.parts) > len(one.parts)
        rest = text[NUMBER.match(text).end() :]
        if above and len(rest) < SHORT and not re.search(r"[.:]\s+\S", rest):
            article, title = one.parts[0], one.heading
        else:
            clauses.append(Clause(one.number, one.heading, text, one.start, title if one.parts[0] == article else ""))
    return clauses


def _has_text(clauses: list[Clause]) -> bool:
    return bool(clauses) and median(len(clause.text) for clause in clauses) >= 100


def split(paragraphs: list[str]) -> list[Clause]:
    lease = "\n".join(paragraphs)
    found: list[Candidate] = []
    borders: list[int] = []
    signed: int | None = None
    front_signed: int | None = None
    start = 0
    for at, line in enumerate(paragraphs):
        following = paragraphs[at + 1] if at + 1 < len(paragraphs) else ""
        if match := NUMBER.match(line):
            value = match["named"] or match["plain"] or match["single"]
            # The title can stand in a cell or on a line of its own.
            heading = _heading(line[match.end() :] or ("" if NUMBER.match(following) else following))
            in_a_list = len(line) <= SHORT and NUMBER.match(following)
            weight = 1 if in_a_list else 3 if _looks_like_a_title(heading) else 2
            found.append(Candidate(start, _parts(value), value, heading, weight, len(borders)))
        elif BORDER.fullmatch(line) and not (at and re.fullmatch(NUMBER, paragraphs[at - 1])):
            borders.append(start)
            signature = re.match(r"in witness|executed", line, re.IGNORECASE)
            if signature and found and signed is None:
                signed = start
            # Signatures before the first number belong to a page in front, unless exhibits follow.
            if not found:
                if not signature and front_signed is not None:
                    signed = front_signed
                front_signed = start if signature else None
        start += len(line) + 1

    found = found[:MOST_NUMBERS]
    begins = [
        at
        for at, one in enumerate(found)
        if one.parts[0] == 1
        and (signed is None or one.start < signed)
        and not (at and len(one.parts) > 1 and found[at - 1].parts[0] == 1)
    ]
    best: tuple[int, list[Clause]] = (0, [])
    unsure = False
    # The contents, or a summary in front, are numbered too, but have no text behind their numbers.
    # The first run that has is the lease, even when an exhibit behind it is longer.
    for begin in begins[:20]:
        run = _best_run(_without_lists(found[begin:]))
        if len(run) > 1 and run[1].parts[0] == 1:
            # The title above 1.1 is the one right in front of it, not the one in the contents.
            nearest = found[found.index(run[1]) - 1]
            run[0] = nearest if nearest.parts == run[0].parts else run[0]
        clauses = _clauses(run, borders, lease)
        # A numbered summary can run on into the lease, so its own part has to hold text as well.
        again = next((one.start for one in found[begin + 1 :] if one.parts == found[begin].parts), len(lease))
        front = [clause for clause in clauses if clause.start < again]
        if _has_text(clauses):
            if _has_text(front):
                if not unsure or _has_text(clauses[:1]):
                    return clauses
            else:
                # Or the lease begins with short clauses. Then no better start follows.
                unsure = True
        best = max(best, (sum(one.weight for one in run), clauses), key=lambda one: one[0])
    return best[1]
