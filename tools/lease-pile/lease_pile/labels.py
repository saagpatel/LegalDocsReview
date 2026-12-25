"""Reads what each clause demands from a file of labels, and believes none of it that is not in the lease.

A model or a person writes the file; nothing here calls one. Each line is one JSON object. A label has the
fixed form FIELDS: who must do what, the limit, the trigger, and the words of the lease that say so. The other
kind of line says of two demands that they are the "same" or "different", each named by its key. A third says that
a demand is "alone": somebody has read the whole "list" of demands and found none that means the same. A fourth says that a label is "right", although its words and the lease's look like
opposites.
"""

import json
import re
from collections import defaultdict
from dataclasses import dataclass, field
from typing import Any

from .split import DUTY_WORDS, NUMBER
from .store import Pile

FIELDS = ("lease", "clause", "quote", "who", "duty", "what", "limit", "trigger")
WHO = ("tenant", "landlord", "both", "nobody")
DUTY = ("must", "must not", "may", "states")
NO_DEMAND = "no demand"
"""What a sentence says that only defines or repeats something. It is labelled, and not counted."""
MOST_ODD = 10
ENDS = re.compile(r"(?<=[\w)\"”’'%\]][.?!])\s+(?=[A-Z0-9(\"“‘\[])|(?<=[.?!][\"”’')\]])\s+(?=[A-Z0-9(\"“‘\[])|(?<=;)\s+|(?<=:)\s+(?=[(\"“])|\n+")
ABBREVIATION = re.compile(r"\b(Nos?|Mr|Mrs|Ms|Dr|St|Secs?|Arts?|vs|approx|sq|ft)\.$")
"""Words that a full stop follows and that never end a sentence. Cutting once too often is the safe side: a label may
quote no more than one sentence, so two that were taken for one could hide a demand."""
FEW_WORDS = 3
LONGEST_TITLE = 6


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
    """Each clause with words that no label quotes."""
    look: list[dict[str, Any]] = field(default_factory=list)
    """Sentences with more words of duty than labels: perhaps a second demand in them was not named."""
    same: set[tuple[str, str]] = field(default_factory=set)
    different: set[tuple[str, str]] = field(default_factory=set)
    alone: dict[str, str] = field(default_factory=dict)
    """The fingerprint of the list that somebody read to say so."""
    right: set[tuple[str, str]] = field(default_factory=set)
    """The key of a label, and the fingerprint of what somebody read to say that it fits."""


@dataclass(frozen=True)
class _Clause:
    lease: int
    number: str
    start: int
    text: str
    heading: str


def body(clause: str, heading: str) -> int:
    """Where the text of a clause begins, behind its number and title.

    The first words of a clause without a title are taken for one by the splitter. They are only left out here when
    they are few, name no duty, and something follows them.
    """
    if not heading or len(heading.split()) > LONGEST_TITLE or DUTY_WORDS.search(heading):
        return 0
    title = re.match(rf"(?:(?:article|section)\s+)?[\divxl.]+[.:)]*\s*[-–—]?\s*(?:{re.escape(heading)}(?!\w)[.:]?)?", clause, re.IGNORECASE)
    return title.end() if title and clause[title.end() :].strip() else 0


def sentences(clause: str, heading: str = "") -> list[tuple[int, int]]:
    """The start and end of each sentence, without the number and title of the clause, without single words and without "ARTICLE 7" on a line of its own."""
    first = body(clause, heading)
    cuts = [m for m in ENDS.finditer(clause, first) if not ABBREVIATION.search(clause[: m.start()])]
    spans = zip([first, *(m.end() for m in cuts)], [*(m.start() for m in cuts), len(clause)], strict=True)
    return [(a + len(clause[a:b]) - len(clause[a:b].lstrip()), b) for a, b in spans if len(clause[a:b].split()) > 1 and not NUMBER.fullmatch(clause[a:b].strip())]


def _places(words: str, text: str) -> list[int]:
    """Where whole words stand in a text, letter for letter."""
    return [found.start() for found in re.finditer(rf"(?<!\w){re.escape(words)}(?!\w)", text)]


def _find(words: str, text: str) -> int:
    return next(iter(_places(words, text)), -1)


def _around(cut: list[tuple[int, int]], text: str, at: int, size: int) -> tuple[str, ...]:
    """The sentences that so many letters touch from there on."""
    return tuple(text[a:b] for a, b in cut if a < at + size and at < b)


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
    cut = sentences(clause.text, clause.heading)
    whole = [a for a, b in cut if clause.text.startswith(quote, a) and not clause.text[a + len(quote) : b].strip(" .;")]
    if whole:
        # "Landlord may end this Lease." means that sentence, also when a longer one holds the same words.
        at = whole[0]
    elif len({_around(cut, clause.text, one, len(quote)) for one in _places(quote, clause.text)}) > 1:
        raise ValueError("these words stand in more than one sentence of the clause: quote more of the one that is meant")
    touched = [(a, b) for a, b in cut if a < at + len(quote) and at < b]
    if len(touched) > 1:
        raise ValueError("the quote runs over more than one sentence: each needs a label of its own")
    # "7. No smoking." has no title, so its number belongs to the sentence. A label may leave it out.
    spans = [clause.text[a:b] for a, b in touched]
    # Only at the beginning of the clause. Further on "10.5 percent a year" begins with an amount.
    spans += [clause.text[number.end() : b] for a, b in touched if a == 0 and (number := NUMBER.match(clause.text))]
    if len(quote.split()) <= FEW_WORDS and quote.strip(" .;") not in {one.strip(" .;") for one in spans}:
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
        "SELECT url, number, lease, start, clauses.text, heading FROM clauses JOIN leases ON leases.id = lease WHERE status = 'kept' ORDER BY lease, start"
    )
    clauses = {(url, number): _Clause(lease, number, start, text, heading) for url, number, lease, start, text, heading in rows}
    out = Labels()
    pairs: list[tuple[int, str, tuple[str, str]]] = []
    alone: list[tuple[int, str, str]] = []
    for at, typed in enumerate(lines, 1):
        if not typed.strip():
            continue
        try:
            line = json.loads(typed)
            if not isinstance(line, dict):
                raise ValueError("not a JSON object")
            # Half of a sign, such as \ud800, can be typed in JSON but not written to a file.
            json.dumps(line, ensure_ascii=False).encode()
            if "alone" in line:
                if set(line) != {"alone", "list"} or not isinstance(line["alone"], str) or not isinstance(line["list"], str):
                    raise ValueError("a line with alone has the key of one demand, and the fingerprint of the list that was read")
                alone.append((at, line["alone"], line["list"]))
            elif "right" in line:
                if set(line) != {"right", "words"} or not isinstance(line["right"], str) or not isinstance(line["words"], str):
                    raise ValueError("a line with right has the key of one demand, and the fingerprint of the words that were read")
                out.right.add((line["right"], line["words"]))
            elif "same" in line or "different" in line:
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
    out.refused += [(at, "no label has this key") for at, key, _ in alone if key not in known]
    out.alone = {key: read_list for _, key, read_list in alone if key in known}
    out.refused.sort()
    _leave_open(out, clauses)
    return out


def _leave_open(out: Labels, clauses: dict[tuple[str, str], _Clause]) -> None:
    """Lists what no label quotes, down to a rest of a few words, and sentences that seem to hold more than was named."""
    quotes: dict[tuple[int, str], list[Demand]] = defaultdict(list)
    for demand in out.demands:
        quotes[demand.lease, demand.clause].append(demand)
    for (url, number), clause in clauses.items():
        quoted = [False] * len(clause.text)
        labels: list[tuple[int, int]] = []
        cut = sentences(clause.text, clause.heading)
        for demand in quotes[clause.lease, number]:
            size = len(demand.quote)
            meant = _around(cut, clause.text, demand.start - clause.start, size)
            # The same sentence can stand in a clause twice. One label is enough for both, but not for a longer one that holds its words.
            for at in _places(demand.quote, clause.text):
                if _around(cut, clause.text, at, size) == meant:
                    quoted[at : at + size] = [True] * size
                    labels += [(at, at + size)] if demand.what != NO_DEMAND else []
        left, many = [], []
        for a, b in cut:
            bare = "".join("\0" if quoted[at] else clause.text[at] for at in range(a, b))
            rest = [one.strip() for one in bare.split("\0") if len(one.split()) > FEW_WORDS]
            if "\0" not in bare:
                rest = [clause.text[a:b]]
            left += rest
            named = sum(start < b and a < end for start, end in labels)
            if not rest and len(DUTY_WORDS.findall(clause.text[a:b])) > named:
                many.append(clause.text[a:b])
        if left:
            out.open.append({"lease": url, "clause": number, "text": clause.text, "open": left})
        if many:
            out.look.append({"lease": url, "clause": number, "sentences": many})
