"""The strangest demands of a pile, on one plain web page that asks no server for anything."""

import html
import re
from dataclasses import dataclass
from datetime import date

from .count import Group
from .labels import Demand, sentences
from .store import Pile, made_up

WANT = 12
LONGEST = 700
"""A longer quote is no longer a single clause that one reads for fun."""
COMPANY = re.compile(r"\b(Inc|LLC|L\.L\.C|Corp|Corporation|Incorporated|Ltd|Limited|LLP|L\.?P|N\.A|Co|Company|Holdings|Partners|Partnership|Properties|Associates|Trust|Bank)\b")
PARTY = re.compile(r"\b(?:between|among|and|by)\s+([A-Z][^,;(\"“\n]{1,80})")
NO_NAME = frozenset(
    "Landlord Tenant Lessor Lessee Lease Agreement Office Building Premises This The State County City First Second Base Rent Term Section Article Date".split()
)


@dataclass(frozen=True)
class Entry:
    demand: Demand
    quote: str
    """The whole sentences around the words of the label."""
    url: str


def names_a_company(quote: str, lease: str) -> bool:
    """Whether a quote names somebody. Companies appear only through the link to the filing."""
    if COMPANY.search(quote):
        return True
    parties = PARTY.findall(lease[:3000])
    names = {word for party in parties for word in re.findall(r"\b[A-Z][\w&'-]{2,}", party)} - NO_NAME
    return any(re.search(rf"\b{re.escape(name)}\b", quote, re.IGNORECASE) for name in names)


def _whole(demand: Demand, clause: str, heading: str, at: int) -> tuple[int, str]:
    """The sentences that a label touches: where they begin in the clause, and their words."""
    end = at + len(demand.quote)
    touched = [(a, b) for a, b in sentences(clause, heading) if a < end and at < b] or [(at, end)]
    start, stop = min(at, touched[0][0]), max(end, touched[-1][1])
    return start, clause[start:stop]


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
        start, quote = _whole(demand, clause, heading, demand.start - begin)
        # Checked once more against the lease itself, right before it is printed.
        if status != "kept" or lease[begin + start : begin + start + len(quote)] != quote or demand.quote not in quote:
            raise ValueError(f"a quote is not in its lease: {demand.quote[:80]!r}")
        if len(quote) > LONGEST:
            left.append((group, "too long for the page"))
        elif names_a_company(quote, lease):
            left.append((group, "names a company"))
        elif any(entry.url == url and entry.quote == quote for entry in entries):
            left.append((group, "stands in a sentence that is already there"))
        else:
            entries.append(Entry(demand, quote, url))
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


def page(entries: list[Entry], leases: int, demands: int, today: date, left_out: int = 0) -> str:
    fake = any(made_up(entry.url) for entry in entries)
    items = []
    for number, entry in enumerate(entries, 1):
        link = f"Made-up lease for number {number} (the link leads nowhere)" if made_up(entry.url) else f"Read number {number} in the filing"
        items.append(
            f'<li><span class="number" aria-hidden="true">{number}</span><h2>{html.escape(_heading(entry.demand))}</h2>\n'
            f"<blockquote>{html.escape(entry.quote)}</blockquote>\n"
            f'<a href="{html.escape(entry.url)}" rel="noreferrer">{link}</a></li>'
        )
    said = f"{len(entries)} clauses" if len(entries) != 1 else "1 clause"
    where = f"{leases} made-up office leases" if fake else f"{leases} office leases that companies filed in public"
    left = f" {left_out} more leases did not count, because something in them did not add up." if left_out else ""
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
<p class="soft">The large text is word for word from the lease. The short line above it is a summary and not part of the lease.</p>
<p class="soft">Counted on {today:%B} {today.day}, {today.year}.</p>
</main>
</body>
</html>
"""
