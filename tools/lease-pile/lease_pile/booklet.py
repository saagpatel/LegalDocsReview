"""The strangest demands of a pile, on one plain web page that asks no server for anything."""

import html
import re
from dataclasses import dataclass
from datetime import date
from hashlib import sha256

from .count import Group
from .labels import DUTY_WORDS, LONGEST_TITLE, Demand, body
from .split import NUMBER, _parts
from .store import Pile, made_up

WANT = 12
LONGEST = 700
"""A longer quote is no longer a single clause that one reads for fun."""
ENDINGS = "Inc|LLC|L\\.L\\.C|Corp|Corporation|Incorporated|Ltd|Limited|LLP|L\\.?P|N\\.A|Co|Company|Holdings|Partners|Partnership|Properties|Associates|Trust|Bank"
COMPANY = re.compile(rf"\b({ENDINGS}|{ENDINGS.upper()})\b|\b(inc|llc|corp|ltd|llp)\b")
PARTY = re.compile(
    r"\b(?:[Bb]etween|BETWEEN|[Aa]mong|AMONG|[Aa]nd|AND|[Bb]y|BY)\s+([A-Z][^,;(\"“\n]{1,80})"
    r"|^\W*(?:\d+[.)]\s*)?(?i:landlord|tenant|lessor|lessee)(?:['’][sS])?(?:\s+(?i:name))?\s*:\s*([^,;(\"“\n]{2,80})"
    r"|[\"“](?i:landlord|tenant|lessor|lessee)[\"”]\s+(?:shall\s+)?(?:means?|is|refers to)\s+([A-Z][^,;(\"“\n]{1,80})",
    re.MULTILINE,
)
COMMON_WORDS = frozenset(
    "landlord tenant lessor lessee lease agreement office building premises this the state county city term section article date rent base basic information "
    "one two three four five first second third park tower towers street avenue road plaza center centre square place north south east west main new and for "
    "its successors assigns group services limited llc inc corp ltd llp company corporation holdings partners partnership properties associates trust bank "
    "january february march april may june july august september october november december jan feb mar apr jun jul aug sept oct nov dec".split()
)
"""Words in the name of a party that also stand in many a sentence that names nobody."""
STOP = re.compile(r"[.?!][\"”’')\]]*(?=\s+[A-Z0-9(\"“‘\[]|\s*$|\s*\n)")
NO_STOP = re.compile(
    r"\b(Nos?|Mrs?|Ms|Dr|Jr|Sr|St|Ave|Blvd|Bldg|Fl|Ste|Apt|Secs?|Arts?|Exhs?|Paras?|Ch|Pt|Cal|Civ|Rev|Stat|Inc|Co|Corp|Ltd|vs|approx|sq|ft"
    r"|Jan|Feb|Mar|Apr|Jun|Jul|Aug|Sept?|Oct|Nov|Dec|[A-Z]|[ap]\.m|e\.g|i\.e)$"
)
"""What stands in front of a full stop that may not end the sentence: abbreviations, and letters as in U.S."""
ITEM = re.compile(r"(?:\(?(?:\d{1,2}|([a-zA-Z])\1?|[ivx]{1,5})[.)])+(?=[\s\"“A-Z])|[•·▪◦*–-]\s")
AGAINST = re.compile(r"\b(not|no|nothing|none|never|neither|nor|cannot|unless|except|prohibited|forbidden)\b", re.IGNORECASE)
"""Words that can turn a sentence into its opposite."""
PAGE_NUMBER = re.compile(r"\n\W*\d{1,3}\W*\n")
TURNS = re.compile(r"(provided|however|notwithstanding|except|unless|but|otherwise)\b|(this|the) (foregoing|preceding|previous|prior|last|clause|section|sentence|rule)\b", re.IGNORECASE)
"""How a sentence begins that can take back the one in front of it."""


@dataclass(frozen=True)
class Entry:
    demand: Demand
    url: str
    clause: str
    """The whole clause, as it stands in the lease."""
    start: int
    stop: int
    """Where the quote begins and ends in it."""
    title: str
    """The number and title of the clause, when they are not in the quote."""
    above: list[tuple[str, str]]
    """The title and the text of each clause that this one is a part of: 2 above 2.2."""

    @property
    def quote(self) -> str:
        return self.clause[self.start : self.stop]

    @property
    def around(self) -> str:
        """Where the clause says more than the quote: before it, after it, or both."""
        before = self.clause[: self.start].strip() != self.title
        return " and ".join(word for word, there in (("before", before), ("after", self.clause[self.stop :].strip())) if there)

    @property
    def context(self) -> list[str]:
        """What stands above the quote: titles, the clauses above, and in front of a point of a list the clause up to there."""
        in_a_list = ITEM.match(self.quote) or ITEM.search(f"{self.quote.partition(self.demand.quote)[0]} ") or ITEM.match(self.demand.quote)
        lead_in = self.clause[: self.start].strip() if in_a_list else self.title
        return [*(part for one in self.above for part in one if part), lead_in]

    @property
    def words(self) -> str:
        """The fingerprint of the label, the quote and what stands above it."""
        return _short_hash("\n".join([label_of(self.demand), self.quote, *self.context]))

    @property
    def opposite(self) -> str:
        """A sign that the label may say the opposite of the lease. It is a hint: somebody has to look."""
        found = AGAINST.search(" | ".join([*self.context, self.quote]))
        if found and self.demand.duty in {"must", "may"}:
            return f'the label says {self.demand.duty}, and the lease says "{found[0]}"'
        return "the label says must not, and the lease has no such word" if self.demand.duty == "must not" and not found else ""


def _short_hash(text: str) -> str:
    return sha256(text.encode()).hexdigest()[:16]


def fingerprint(demands: list[Demand]) -> str:
    """Stands for a list of demands: another key or another quote in it, and the fingerprint is another one."""
    return _short_hash("\n".join(sorted({f"{demand.key} | {demand.quote}" for demand in demands})))


def names_a_company(quote: str, lease: str, summary: str = "") -> bool:
    """Whether a quote, or the short line above it, names somebody. Companies appear only through the link to the filing."""
    said = f"{quote} | {summary}"
    if COMPANY.search(said):
        return True
    for party in ("".join(found) for found in PARTY.findall(lease[:3000])):
        # A name ends where the small letters begin: "by Sept. 5 buy a goat" names nobody in Bldg. C.
        name = re.match(r"(?:[\W_]*(?:[A-Z0-9][\w&'’-]*|of|the|and)\b)*", party)
        words = [word for word in re.findall(r"[\w&'’-]{2,}", name[0] if name else "") if word[0].isupper() or word[0].isdigit()]
        whole = r"\W+".join(map(re.escape, words))
        if len(words) > 1 and re.search(rf"\b{whole}\b", said, re.IGNORECASE):
            return True
        for word in words:
            # In a quote "HP" is a name and "hp" is none. In the summary all letters are small.
            flags = re.IGNORECASE if len(word) > 3 else re.NOFLAG
            if word.lower() not in COMMON_WORDS and (re.search(rf"\b{re.escape(word)}\b", quote, flags) or word.lower() in re.findall(r"[\w&'’-]+", summary)):
                return True
    return False


def _text(clause: str, heading: str, at: int) -> int:
    """Where the text of a clause begins. What a label quotes is text, also when the splitter took it for the title."""
    first = body(clause, heading)
    number = NUMBER.match(clause)
    after_number = number.end() if number else 0
    return max(first, after_number) if max(first, after_number) <= at else after_number if after_number <= at else 0


def whole_sentences(clause: str, heading: str, at: int, end: int) -> tuple[int, int]:
    """Where the sentences around a label begin and end, so that nothing is missing that turns their sense.

    Here a sentence ends only at a full stop, not at a semicolon or a line. A point of a list takes the words that
    lead into the list with it, and a sentence takes the next one with it when that begins like "However".
    """
    first = _text(clause, heading, at)
    stops = [m.end() for m in STOP.finditer(clause, first) if not NO_STOP.search(clause[: m.start()])]
    starts = [first, *stops]
    pick = max(n for n, one in enumerate(starts) if one <= at)
    while pick and ITEM.match(clause[starts[pick] :].lstrip()):
        pick -= 1
    ends = [one for one in stops if one >= end] or [len(clause)]
    last = 0
    while last + 1 < len(ends) and TURNS.match(clause[ends[last] :].lstrip()):
        last += 1
    start = starts[pick]
    return start + len(clause[start:]) - len(clause[start:].lstrip()), len(clause[: ends[last]].rstrip())


def _above(pile: Pile, demand: Demand, lease: str) -> list[tuple[str, str]]:
    """The title and text of everything that the clause of this demand is a part of, from the outside in: 2, then 2.2."""
    rows = pile.db.execute("SELECT number, heading, start, text FROM clauses WHERE lease = ? ORDER BY start", (demand.lease,)).fetchall()
    own, here = _parts(demand.clause), next(start for number, _, start, _ in rows if number == demand.clause)
    above: dict[tuple[int, ...], tuple[str, str]] = {}
    # A bare title such as "ARTICLE 2" belongs to no clause. The last one in front of the clause is the one, not the one in the contents.
    inside = [(start, start + len(text)) for _, _, start, text in rows]
    lines, at = lease[:here].split("\n"), 0
    for n, line in enumerate(lines):
        if (found := NUMBER.match(line)) and not any(a <= at < b for a, b in inside):
            parts = _parts(found["named"] or found["plain"] or found["single"])
            title = f"{line} {lines[n + 1]}" if n + 1 < len(lines) and not line[found.end() :] and not NUMBER.match(lines[n + 1]) else line
            above[parts] = (title.strip(), "")
        at += len(line) + 1
    for number, heading, start, text in rows:
        if start < here:
            first = _text(text, heading, len(text))
            above[_parts(number)] = (text[:first].strip(), text[first:].strip())
    return [above[own[:size]] for size in range(1, len(own)) if own[:size] in above]


def _entry(pile: Pile, demand: Demand) -> Entry:
    url, status, lease = pile.db.execute("SELECT url, status, text FROM leases WHERE id = ?", (demand.lease,)).fetchone()
    begin, clause, heading = pile.db.execute("SELECT start, text, heading FROM clauses WHERE lease = ? AND number = ?", (demand.lease, demand.clause)).fetchone()
    at = demand.start - begin
    start, stop = whole_sentences(clause, heading, at, at + len(demand.quote))
    # Checked once more against the lease itself, right before it is printed.
    if status != "kept" or lease[begin : begin + len(clause)] != clause or demand.quote not in clause[start:stop]:
        raise ValueError(f"a quote is not in its lease: {demand.quote[:80]!r}")
    title, before = clause[: _text(clause, heading, at)].strip(), clause[:start].strip()
    if re.fullmatch(NUMBER, title) and len(before.split()) <= LONGEST_TITLE + 1 and not DUTY_WORDS.search(before):
        # A few words in front that the splitter did not take for a title are shown as well.
        title = before
    return Entry(demand, url, clause, start, stop, title or demand.clause, _above(pile, demand, lease))


def _in_two_senses(entry: Entry, heading: str) -> bool:
    """Whether the words of the label stand in the clause more than once, in sentences that differ."""
    quote = entry.demand.quote
    if quote.strip(" .;") == entry.quote.strip(" .;"):
        return False
    places = (found.start() for found in re.finditer(re.escape(quote), entry.clause))
    return len({entry.clause[slice(*whole_sentences(entry.clause, heading, at, at + len(quote)))] for at in places}) > 1


def _objection(entry: Entry, heading: str, lease: str) -> str:
    """Why a clause does not go on the page, or nothing."""
    quote, lead_in = entry.quote, " ".join(text for _, text in entry.above)
    if len(quote) > LONGEST:
        return "too long for the page"
    if len(lead_in) > LONGEST:
        return "what stands above it is too long for the page"
    if (quote[:1].islower() or quote[:1].isdigit()) and not ITEM.match(quote):
        return "begins in the middle of a sentence"
    if _in_two_senses(entry, heading):
        return "its words stand in the clause twice, in different sentences"
    if PAGE_NUMBER.search(quote):
        return "a page number stands in it"
    whole = " | ".join([entry.clause, *(part for one in entry.above for part in one)])
    return "names a company" if names_a_company(whole, lease, entry.demand.what) else ""


def choose(groups: list[Group], pile: Pile, want: int = WANT) -> tuple[list[Entry], list[tuple[Group, str]]]:
    """The strangest first, and what was left out although it is single, and why."""
    entries: list[Entry] = []
    left: list[tuple[Group, str]] = []
    singles = [group for group in groups if group.mark == "single"]
    for group in sorted(singles, key=lambda group: (-max(demand.odd for demand in group.demands), group.keys[0])):
        if len(entries) == want:
            break
        demand = max(group.demands, key=lambda demand: demand.odd)
        if not demand.odd:
            left.append((group, "nobody called it odd"))
            continue
        if group.compare:
            left.append((group, "not yet compared with its neighbors"))
            continue
        entry = _entry(pile, demand)
        lease = pile.db.execute("SELECT text FROM leases WHERE id = ?", (demand.lease,)).fetchone()[0]
        heading = pile.db.execute("SELECT heading FROM clauses WHERE lease = ? AND number = ?", (demand.lease, demand.clause)).fetchone()[0]
        if reason := _objection(entry, heading, lease):
            left.append((group, reason))
        elif any(one.url == entry.url and one.quote == entry.quote for one in entries):
            left.append((group, "stands in a sentence that is already there"))
        else:
            entries.append(entry)
    return entries, left


STYLE = """
:root { color-scheme: light dark; --paper: #fdfdfb; --ink: #1b1f2a; --soft: #565c6b; --rule: #b3363e; --note: #f3e9d2; --line: #d5d7dd; }
@media (prefers-color-scheme: dark) { :root { --paper: #14171f; --ink: #e6e8ee; --soft: #a3aaba; --rule: #e08388; --note: #4a3b1f; --line: #3a4050; } }
* { box-sizing: border-box; }
body { margin: 0; background: var(--paper); color: var(--ink); font: 1rem/1.55 system-ui, sans-serif; overflow-wrap: break-word; }
main { --margin: 5.5rem; position: relative; max-width: 50rem; margin: 0 auto; padding: 4rem 1.5rem 4rem calc(var(--margin) + 1.75rem); }
main::before { content: ""; position: absolute; top: 0; bottom: 0; left: var(--margin); width: 5px; border: solid var(--rule); border-width: 0 1px; }
h1 { font: 700 clamp(2rem, 7vw, 3.25rem)/1.08 Charter, "Iowan Old Style", Georgia, serif; margin: 0 0 1.25rem; text-wrap: balance; }
p { margin: 0 0 0.75rem; max-width: 60ch; }
.soft { color: var(--soft); }
.made-up { background: var(--note); padding: 0.75rem 1rem; font-weight: 600; }
ol { list-style: none; margin: 3.5rem 0; padding: 0; }
li { position: relative; margin: 0 0 3rem; }
.number { position: absolute; right: calc(100% + 1.75rem + 0.9rem); color: var(--soft); font-variant-numeric: tabular-nums; line-height: 1.5rem; }
h2 { font-size: 1rem; line-height: 1.5rem; font-weight: 600; color: var(--soft); margin: 0 0 0.4rem; }
blockquote { margin: 0 0 0.75rem; font: 1.375rem/1.45 Charter, "Iowan Old Style", Georgia, serif; white-space: pre-line; }
a { color: inherit; text-underline-offset: 0.2em; display: inline-block; padding: 0.25rem 0; }
a:hover { color: var(--rule); }
.label { font-size: 0.875rem; color: var(--soft); }
summary { cursor: pointer; padding: 0.25rem 0; }
.whole { margin: 0.5rem 0 1rem; padding-left: 1rem; border-left: 3px solid var(--line); white-space: pre-line; }
mark { background: var(--note); color: inherit; }
.paper { display: none; }
a:focus-visible, summary:focus-visible { outline: 3px solid var(--rule); outline-offset: 3px; }
@media (max-width: 40rem) { main { --margin: 2.5rem; padding: 2.5rem 1rem 2.5rem calc(var(--margin) + 1.1rem); } .number { right: calc(100% + 1.1rem + 0.45rem); } blockquote { font-size: 1.2rem; } }
@media print {
  :root { color-scheme: light; --paper: #fff; --ink: #000; --soft: #444; --rule: #888; --note: #fff; --line: #888; }
  .made-up { border: 1px solid; }
  details, .screen { display: none; }
  .paper { display: block; }
  li { break-inside: avoid; margin-bottom: 1.75rem; }
  ol { margin: 2rem 0; }
  blockquote { font-size: 1.1rem; }
  a[href]::after { content: attr(href); display: block; font-size: 0.85rem; overflow-wrap: anywhere; }
}
"""
MADE_UP = "Made up. These leases and their companies do not exist. The clauses were written to try out this page."


def label_of(demand: Demand) -> str:
    who = {"both": "Both parties", "nobody": "Nobody"}.get(demand.who, demand.who.capitalize())
    return f"{who}: {demand.what}" if demand.duty == "states" else f"{who} {demand.duty} {demand.what}"


def _item(number: int, entry: Entry) -> str:
    above = [f"Part of {(title or text).rstrip(' .:')}" + (f", which begins: “{text}”" if title and text else "") for title, text in entry.above]
    whole = "".join(f'<p class="whole">{html.escape(" ".join(part for part in one if part))}</p>' for one in entry.above)
    before, after = (html.escape(part) for part in (entry.clause[: entry.start], entry.clause[entry.stop :]))
    whole += f'<p class="whole">{before}<mark>{html.escape(entry.quote)}</mark>{after}</p>'
    link = f"Made-up lease for number {number} (the link leads nowhere)" if made_up(entry.url) else f"Read number {number} in the filing"
    return (
        f'<li><span class="number" aria-hidden="true">{number}</span>'
        + "".join(f'<p class="soft">{html.escape(line)}</p>\n' for line in above)
        + f"<h2>Clause {html.escape(entry.title.rstrip(' .:'))}</h2>\n"
        f"<blockquote>{html.escape(entry.quote)}</blockquote>\n"
        + (f'<p class="paper">The clause says more {entry.around} this.</p>\n' if entry.around else "")
        + f'<p class="label">Label: {html.escape(label_of(entry.demand))}</p>\n'
        f"<details><summary>Read the whole clause of number {number}</summary>{whole}</details>\n"
        f'<a href="{html.escape(entry.url)}" rel="noreferrer">{link}</a></li>'
    )


def page(entries: list[Entry], leases: int, demands: int, today: date, left_out: dict[str, int] | None = None) -> str:
    fake = any(made_up(entry.url) for entry in entries)
    items = [_item(number, entry) for number, entry in enumerate(entries, 1)]
    said = f"{len(entries)} clauses" if len(entries) != 1 else "1 clause"
    where = f"{leases} made-up office leases" if fake else f"{leases} office leases that companies filed in public"
    reasons = [f"{number} {reason}" for reason, number in (left_out or {}).items() if number]
    left = f" Other leases did not count: {', '.join(reasons)}." if reasons else ""
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<title>The Strangest Lease in the Pile{" (made up)" if fake else ""}</title>
<style>{STYLE}</style>
</head>
<body>
<main>
<h1>The Strangest Lease in the Pile</h1>
{f'<p class="made-up">{MADE_UP}</p>' if fake else ""}
<p>{said} from {where}. Among {demands} different demands, each of these was found in one lease only.{left}</p>
<p><strong>Rare in this pile only. Not legal advice.</strong></p>
<p>The label under each clause was written by a person or a program and can be wrong. It is not part of the lease.</p>
<p class="soft">Names of companies were looked for, and clauses with one were left out. One can still slip through.</p>
<p class="paper">On paper only the quotes are shown. Read each whole clause in the lease before you rely on a quote.</p>
<ol>
{chr(10).join(items)}
</ol>
<p class="soft">The large text is word for word from the lease.<span class="screen"> So is the whole clause that opens below it.</span> Read the whole clause: what stands around a sentence can change what it means, and so can another clause of the lease.</p>
<p class="soft">Counted on {today:%B} {today.day}, {today.year}.</p>
</main>
</body>
</html>
"""
