"""Reads what each clause demands from a file of labels, and believes none of it that is not in the lease.

A model or a person writes the file; nothing here calls one. Each line is one JSON object. A label has the
fixed form FIELDS: who must do what, the limit, the trigger, and the words of the lease that say so. The other
kind of line says of two demands that they are the "same" or "different", each named by its key.
"""

import json
import re
from collections import defaultdict
from dataclasses import dataclass, field
from typing import Any

from .store import Pile

FIELDS = ("lease", "clause", "quote", "who", "duty", "what", "limit", "trigger")
WHO = ("tenant", "landlord", "both", "nobody")
DUTY = ("must", "must not", "may", "states")
NO_DEMAND = "no demand"
"""What a sentence says that only defines or repeats something. It is labelled, so that nothing is forgotten, and not counted."""
MOST_ODD = 10
ENDS = re.compile(r"(?<=[a-z0-9)\"”%][.;])\s+(?=[A-Z(\"“])|\n+")
ABBREVIATION = re.compile(r"\b(No|Nos|Inc|Co|Corp|Ltd|Sec|Art|Mr|Ms|St|Ave|vs|approx|sq|ft)\.$")
HEADING_WORDS = 3


@dataclass(frozen=True)
class Demand:
    lease: int
    clause: str
    start: int
    """Where `quote` begins in the text of the lease."""
    quote: str
    who: str
    duty: str
    what: str
    limit: str
    trigger: str
    odd: int = 0
    """How surprising it is, from 0 to 10, if the file says so."""

    @property
    def key(self) -> str:
        return f"{self.who} {self.duty}: {self.what}"


@dataclass
class Labels:
    demands: list[Demand] = field(default_factory=list)
    refused: list[tuple[int, str]] = field(default_factory=list)
    """The line of the file, and why it is not believed."""
    open: list[dict[str, Any]] = field(default_factory=list)
    """Each clause with sentences that no label covers."""
    same: set[tuple[str, str]] = field(default_factory=set)
    different: set[tuple[str, str]] = field(default_factory=set)


@dataclass(frozen=True)
class _Clause:
    lease: int
    number: str
    start: int
    text: str


def sentences(clause: str) -> list[tuple[int, int]]:
    """The start and end of each sentence, without headings and scraps of a few words."""
    cuts = [m for m in ENDS.finditer(clause) if not ABBREVIATION.search(clause[: m.start()])]
    spans = zip([0, *(m.end() for m in cuts)], [*(m.start() for m in cuts), len(clause)], strict=True)
    return [(a, b) for a, b in spans if len(clause[a:b].split()) > HEADING_WORDS]


def _find(words: str, text: str) -> int:
    """Where whole words stand in a text, letter for letter, or -1."""
    found = re.search(rf"(?<!\w){re.escape(words)}(?!\w)", text)
    return found.start() if found else -1


def _demand(line: dict[str, Any], clauses: dict[tuple[str, str], _Clause]) -> Demand:
    if set(line) - {"odd"} != set(FIELDS):
        raise ValueError(f"a label has the fields {', '.join(FIELDS)}, and perhaps odd")
    if not all(isinstance(line[name], str) for name in FIELDS):
        raise ValueError("every field but odd is text")
    if line["who"] not in WHO or line["duty"] not in DUTY:
        raise ValueError(f"who is one of {', '.join(WHO)}; duty is one of {', '.join(DUTY)}")
    odd = line.get("odd", 0)
    if type(odd) is not int or not 0 <= odd <= MOST_ODD:
        raise ValueError(f"odd is a number from 0 to {MOST_ODD}")
    what = " ".join(line["what"].lower().split()).rstrip(".")
    if not 2 <= len(what.split()) <= 14:
        raise ValueError("what is a phrase of 2 to 14 words")
    clause = clauses.get((line["lease"], line["clause"]))
    if clause is None:
        raise ValueError("no counted lease has this clause")
    quote = line["quote"]
    at = _find(quote, clause.text) if quote.strip() == quote and quote else -1
    if at < 0:
        raise ValueError("the quote is not word for word in this clause")
    if len(quote.split()) <= HEADING_WORDS and sentences(clause.text):
        raise ValueError("the quote is too short to show anything")
    for name in ("limit", "trigger"):
        if line[name] and _find(line[name], quote) < 0:
            raise ValueError(f"the {name} is not word for word in the quote")
    return Demand(clause.lease, clause.number, clause.start + at, quote, line["who"], line["duty"], what, line["limit"], line["trigger"], odd)


def _pair(line: dict[str, Any]) -> tuple[str, tuple[str, str]]:
    (name, keys), *more = line.items()
    if more or not isinstance(keys, list) or len(keys) != 2 or not all(isinstance(key, str) for key in keys) or keys[0] == keys[1]:
        raise ValueError(f"a line with {name} has nothing but the keys of two demands")
    return name, (min(keys), max(keys))


def read(lines: list[str], pile: Pile) -> Labels:
    rows = pile.db.execute(
        "SELECT url, number, lease, start, clauses.text FROM clauses JOIN leases ON leases.id = lease WHERE status = 'kept' ORDER BY lease, start"
    )
    clauses = {(url, number): _Clause(lease, number, start, text) for url, number, lease, start, text in rows}
    out = Labels()
    pairs: list[tuple[int, str, tuple[str, str]]] = []
    for at, typed in enumerate(lines, 1):
        if not typed.strip():
            continue
        try:
            line = json.loads(typed)
            if not isinstance(line, dict):
                raise ValueError("not a JSON object")
            if "same" in line or "different" in line:
                pairs.append((at, *_pair(line)))
            else:
                out.demands.append(_demand(line, clauses))
        except (ValueError, RecursionError) as error:
            out.refused.append((at, str(error)))
    out.demands = list(dict.fromkeys(out.demands))
    known = {demand.key for demand in out.demands}
    for at, name, pair in pairs:
        if not known.issuperset(pair):
            out.refused.append((at, "no label has one of these keys"))
        else:
            (out.same if name == "same" else out.different).add(pair)
    out.refused.sort()
    _leave_open(out, clauses)
    return out


def _leave_open(out: Labels, clauses: dict[tuple[str, str], _Clause]) -> None:
    """A sentence is covered when labels quote at least half of it. The rest must not be lost in silence."""
    spans: dict[tuple[int, str], list[tuple[int, int]]] = defaultdict(list)
    for demand in out.demands:
        spans[demand.lease, demand.clause].append((demand.start, demand.start + len(demand.quote)))
    for (url, number), clause in clauses.items():
        left = []
        for a, b in sentences(clause.text):
            quoted: set[int] = set()
            for start, end in spans[clause.lease, number]:
                quoted.update(range(max(a, start - clause.start), min(b, end - clause.start)))
            if 2 * len(quoted) < b - a:
                left.append(clause.text[a:b])
        if left:
            out.open.append({"lease": url, "clause": number, "text": clause.text, "open": left})
