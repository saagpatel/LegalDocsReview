"""The strangest demands of a pile, on one plain web page that asks no server for anything."""

import html
import re
from dataclasses import dataclass
from datetime import date
from hashlib import sha256

from .count import Group
from .labels import Demand, body
from .store import Pile, made_up

WANT = 12
LONGEST = 700
"""A longer quote is no longer a single clause that one reads for fun."""
ENDINGS = "Inc|LLC|L\\.L\\.C|Corp|Corporation|Incorporated|Ltd|Limited|LLP|L\\.?P|N\\.A|Co|Company|Holdings|Partners|Partnership|Properties|Associates|Trust|Bank"
COMPANY = re.compile(rf"\b({ENDINGS}|{ENDINGS.upper()})\b|\b(inc|llc|corp|ltd|llp)\b")
PARTY = re.compile(
    r"\b(?:[Bb]etween|BETWEEN|[Aa]mong|AMONG|[Aa]nd|AND|[Bb]y|BY)\s+([A-Z][^,;(\"“\n]{1,80})"
    r"|^\W*(?:\d+[.)]\s*)?(?:[Ll]andlord|LANDLORD|[Tt]enant|TENANT|[Ll]essor|LESSOR|[Ll]essee|LESSEE)\s*:\s*([^,;(\"“\n]{2,80})",
    re.MULTILINE,
)
COMMON_WORDS = frozenset(
    "landlord tenant lessor lessee lease agreement office building premises this the state county city term section article date rent base basic information "
    "one two three four five first second third park tower towers street avenue road plaza center centre square place north south east west main new and for "
    "its successors assigns group services limited llc inc corp ltd llp company corporation holdings partners partnership properties associates trust bank".split()
)
"""Words in the name of a party that also stand in many a sentence that names nobody."""
STOP = re.compile(r"[.?!][\"”’')\]]*(?=\s+[A-Z0-9(\"“‘\[]|\s*$|\s*\n)")
NO_STOP = re.compile(r"\b(Nos?|Mrs?|Ms|Dr|St|Ave|Blvd|Secs?|Arts?|Inc|Co|Corp|Ltd|vs|approx|sq|ft|[A-Z]|[ap]\.m|e\.g|i\.e)$")
"""What stands in front of a full stop that may not end the sentence: abbreviations, and letters as in U.S."""
ITEM = re.compile(r"\(?(\d{1,2}|[a-z]|[ivx]{1,4}|[A-Z])[.)]\s")
TURNS = re.compile(r"(provided|however|notwithstanding|except|unless|but|otherwise)\b|(this|the) (foregoing|preceding|previous|prior|last|clause|section|sentence|rule)\b", re.IGNORECASE)
"""How a sentence begins that can take back the one in front of it."""


@dataclass(frozen=True)
class Entry:
    demand: Demand
    quote: str
    """The whole sentences around the words of the label."""
    url: str
    before: bool = False
    after: bool = False
    """Whether the clause says more in front of the quote, and behind it."""


def fingerprint(demands: list[Demand]) -> str:
    """Stands for a list of demands: another key or another quote in it, and the fingerprint is another one."""
    return sha256("\n".join(sorted({f"{demand.key} | {demand.quote}" for demand in demands})).encode()).hexdigest()[:16]


def names_a_company(quote: str, lease: str, summary: str = "") -> bool:
    """Whether a quote, or the short line above it, names somebody. Companies appear only through the link to the filing."""
    said = f"{quote} | {summary}"
    if COMPANY.search(said):
        return True
    for party in (one or other for one, other in PARTY.findall(lease[:3000])):
        words = [word for word in re.findall(r"[\w&'’-]{2,}", party) if word[0].isupper() or word[0].isdigit()]
        whole = r"\W+".join(map(re.escape, words))
        if len(words) > 1 and re.search(rf"\b{whole}\b", said, re.IGNORECASE):
            return True
        for word in words:
            # In a quote "HP" is a name and "hp" is none. In the summary all letters are small.
            flags = re.IGNORECASE if len(word) > 3 else re.NOFLAG
            if word.lower() not in COMMON_WORDS and (re.search(rf"\b{re.escape(word)}\b", quote, flags) or word.lower() in re.findall(r"[\w&'’-]+", summary)):
                return True
    return False


def whole_sentences(clause: str, heading: str, at: int, end: int) -> tuple[int, int]:
    """Where the sentences around a label begin and end, so that nothing is missing that turns their sense.

    Here a sentence ends only at a full stop, not at a semicolon or a line. A point of a list takes the words that
    lead into the list with it, and a sentence takes the next one with it when that begins like "However".
    """
    first = body(clause, heading)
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
        url, status, lease = pile.db.execute("SELECT url, status, text FROM leases WHERE id = ?", (demand.lease,)).fetchone()
        begin, clause, heading = pile.db.execute("SELECT start, text, heading FROM clauses WHERE lease = ? AND number = ?", (demand.lease, demand.clause)).fetchone()
        at = demand.start - begin
        start, stop = whole_sentences(clause, heading, at, at + len(demand.quote))
        quote = clause[start:stop]
        # Checked once more against the lease itself, right before it is printed.
        if status != "kept" or lease[begin + start : begin + start + len(quote)] != quote or demand.quote not in quote:
            raise ValueError(f"a quote is not in its lease: {demand.quote[:80]!r}")
        if len(quote) > LONGEST:
            left.append((group, "too long for the page"))
        elif quote[:1].islower() and not ITEM.match(quote):
            left.append((group, "begins in the middle of a sentence"))
        elif names_a_company(quote, lease, demand.what):
            left.append((group, "names a company"))
        elif any(entry.url == url and entry.quote == quote for entry in entries):
            left.append((group, "stands in a sentence that is already there"))
        else:
            entries.append(Entry(demand, quote, url, bool(clause[body(clause, heading) : start].strip()), bool(clause[stop:].strip())))
    return entries, left


STYLE = """
:root { color-scheme: light dark; --paper: #fdfdfb; --ink: #1b1f2a; --soft: #565c6b; --rule: #b3363e; --note: #f3e9d2; }
@media (prefers-color-scheme: dark) { :root { --paper: #14171f; --ink: #e6e8ee; --soft: #a3aaba; --rule: #e08388; --note: #33291a; } }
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
a:focus-visible { outline: 3px solid var(--rule); outline-offset: 3px; }
@media (max-width: 40rem) { main { --margin: 2.5rem; padding: 2.5rem 1rem 2.5rem calc(var(--margin) + 1.1rem); } .number { right: calc(100% + 1.1rem + 0.45rem); } blockquote { font-size: 1.2rem; } }
@media print {
  :root { color-scheme: light; --paper: #fff; --ink: #000; --soft: #444; --rule: #888; --note: #fff; }
  .made-up { border: 1px solid; }
  li { break-inside: avoid; margin-bottom: 1.75rem; }
  ol { margin: 2rem 0; }
  blockquote { font-size: 1.1rem; }
  a[href]::after { content: attr(href); display: block; font-size: 0.85rem; overflow-wrap: anywhere; }
}
"""
MADE_UP = "Made up. These leases and their companies do not exist. The clauses were written to try out this page."


def _heading(demand: Demand) -> str:
    who = {"both": "Both parties", "nobody": "Nobody"}.get(demand.who, demand.who.capitalize())
    return f"{who}: {demand.what}" if demand.duty == "states" else f"{who} {demand.duty} {demand.what}"


def page(entries: list[Entry], leases: int, demands: int, today: date, left_out: dict[str, int] | None = None) -> str:
    fake = any(made_up(entry.url) for entry in entries)
    items = []
    for number, entry in enumerate(entries, 1):
        link = f"Made-up lease for number {number} (the link leads nowhere)" if made_up(entry.url) else f"Read number {number} in the filing"
        around = " and ".join(word for word, there in (("before", entry.before), ("after", entry.after)) if there)
        more = f'<p class="soft">The clause says more {around} this.</p>\n' if around else ""
        items.append(
            f'<li><span class="number" aria-hidden="true">{number}</span><h2>{html.escape(_heading(entry.demand))}</h2>\n'
            f"<blockquote>{html.escape(entry.quote)}</blockquote>\n{more}"
            f'<a href="{html.escape(entry.url)}" rel="noreferrer">{link}</a></li>'
        )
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
<ol>
{chr(10).join(items)}
</ol>
<p class="soft">The large text is word for word from the lease. The short line above it is a summary and not part of the lease. Read what stands before and after it in the lease: it can change what a sentence means.</p>
<p class="soft">Counted on {today:%B} {today.day}, {today.year}.</p>
</main>
</body>
</html>
"""
