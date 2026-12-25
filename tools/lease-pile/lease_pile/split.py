"""Splits a lease at its own numbered headings, with plain code, not a model."""

import re
from dataclasses import dataclass

NUMBER = re.compile(
    r"(?:(?P<word>article|section|paragraph)\s+(?P<named>\d{1,3}(?:\.\d{1,3})*|[ivxl]+)\b[.:)]?"
    r"|(?P<plain>\d{1,3}(?:\.\d{1,3})+)[.:)]?(?=\s|$)"
    r"|(?P<single>\d{1,3})[.:)](?=\s|$))\s*[-–—]?\s*",
    re.I,
)
CONTENTS = re.compile(r"(\.\s*){4,}\s*\d*$|\s\d{1,3}$")


@dataclass(frozen=True)
class Clause:
    number: str
    heading: str
    text: str
    start: int
    """Where `text` begins in the joined lease; `end` follows from its length."""

    @property
    def end(self) -> int:
        return self.start + len(self.text)


@dataclass(frozen=True)
class Candidate:
    """A line that opens with a number, which may or may not be a heading."""

    start: int
    parts: tuple[int, ...]
    heading: str


def _roman(value: str) -> int:
    digits = [{"i": 1, "v": 5, "x": 10, "l": 50}[c] for c in value.lower()]
    after = [*digits[1:], 0]
    return sum(-a if a < b else a for a, b in zip(digits, after, strict=True))


def _parts(match: re.Match[str]) -> tuple[int, ...]:
    value = match["named"] or match["plain"] or match["single"]
    if not value[0].isdigit():
        return (_roman(value),)
    return tuple(int(part) for part in value.split("."))


def _follows(new: tuple[int, ...], last: tuple[int, ...]) -> bool:
    """True when `new` could be the next heading after `last`: a small step on."""
    if new[0] == last[0]:
        return new > last and (len(new) != len(last) or new[-1] - last[-1] <= 3)
    return 0 < new[0] - last[0] <= 3 and all(part <= 1 for part in new[1:])


def _heading(rest: str) -> str:
    """The title after the number: up to its full stop, or the whole short line."""
    title = re.split(r"(?<=[a-z\")])[.:]\s|[.:]$|\s[-–—]\s", rest, maxsplit=1, flags=re.I)[0].strip()
    return title if 0 < len(title) <= 90 else ""


def _looks_like_a_title(title: str) -> bool:
    return bool(title) and title[0].isupper() and len(title.split()) <= 10


def _best_run(found: list[Candidate]) -> list[Candidate]:
    """The most convincing sequence of headings through the lease.

    A list inside a clause starts at 1 again, and a line may open with a cross
    reference, so a number can turn up more than once. Titles count double,
    which lets the real clause 2 win over item 2 of a list in clause 1.
    """
    score = [0] * len(found)
    before = [-1] * len(found)
    for i, one in enumerate(found):
        own = 2 if _looks_like_a_title(one.heading) else 1
        score[i] = own if one.parts[0] == 1 else 0
        for j in range(i):
            if score[j] and score[j] + own > score[i] and _follows(one.parts, found[j].parts):
                score[i], before[i] = score[j] + own, j
    run: list[Candidate] = []
    at = max(range(len(found)), key=score.__getitem__, default=-1)
    while at >= 0 and score[at]:
        run.append(found[at])
        at = before[at]
    return run[::-1]


def split(paragraphs: list[str]) -> list[Clause]:
    lease = "\n".join(paragraphs)
    found: list[Candidate] = []
    at = 0
    for line in paragraphs:
        match = NUMBER.match(line)
        if match and not CONTENTS.search(line):
            found.append(Candidate(at, _parts(match), _heading(line[match.end() :])))
        at += len(line) + 1
    run = _best_run(found)
    ends = [one.start for one in run[1:]] + [len(lease)]
    clauses = [
        Clause(".".join(map(str, one.parts)), one.heading, lease[one.start : end].rstrip("\n"), one.start)
        for one, end in zip(run, ends[: len(run)], strict=True)
    ]
    # "ARTICLE 7" alone on a line above "7.1" is a title, not a demand.
    return [c for c in clauses if len(c.text) >= 60]
