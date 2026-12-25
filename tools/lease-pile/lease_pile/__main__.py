"""Sorts office leases that were saved as web pages. Nothing here asks the network."""

import argparse
import json
import sqlite3
import sys
from collections import Counter
from datetime import date
from pathlib import Path
from typing import Any

from . import labels as reading
from .booklet import choose, fingerprint, page
from .clean import decode
from .count import NEIGHBORS, Group, contradictions, count
from .store import Pile, made_up

DATA = Path(__file__).resolve().parent.parent / "data"
OWN_FILES = {"links.tsv", "decisions.tsv", "labels.jsonl", "pile.sqlite", "rarity.json", "booklet.html"}
OWN_FILES |= {"to-label.jsonl", "to-compare.jsonl", "to-check.jsonl", "to-search.json"}
"""What the commands read, write and delete. No saved page may have such a name."""
WANT, MOST = 20, 200
"""Fewer clean leases than this from so many candidates: this way of finding leases does not work."""


def listed(folder: Path) -> list[tuple[Path, str]]:
    """The saved pages and the filing link of each, from links.tsv: a file name, a tab, a link. All or none are good."""
    pages = []
    for at, line in enumerate((folder / "links.tsv").read_text(encoding="utf-8-sig").splitlines(), 1):
        if not line.strip():
            continue
        name, _, url = line.partition("\t")
        if not name or not url.strip() or Path(name).name != name or name in {".", ".."} or (folder / name).is_symlink() or name.lower() in OWN_FILES:
            raise ValueError(f"line {at} of links.tsv is not the name of a saved page in this folder, a tab and a link")
        pages.append((folder / name, url.strip()))
    if len({made_up(url) for _, url in pages}) > 1:
        raise ValueError("made-up leases and real ones do not go into one pile")
    return pages


def decide(folder: Path, pile: Pile) -> list[str]:
    """Does what a person has decided in decisions.tsv, says how much was decided by hand, and returns what could not be done."""
    skipped: list[str] = []
    if (decisions := folder / "decisions.tsv").exists():
        skipped = pile.decide(decisions.read_text(encoding="utf-8-sig").splitlines())
        for undone in skipped:
            print(f"decisions.tsv: {undone}")
    print(", ".join(f"{number} {how}" for how, number in pile.by_hand().items()))
    return skipped


def store(folder: Path, want: int = WANT, most: int = MOST) -> int:
    """0: enough clean leases. 1: go on with more candidates. 3: stop, too few of the first ones are any good."""
    pages = listed(folder)
    pile = Pile(folder / "pile.sqlite")
    missing = 0
    for path, url in pages:
        if pile.failed(want, most):
            break
        if pile.has(url):
            continue
        body = path.read_bytes() if path.is_file() else b""
        if not body.strip():
            # Not stored, so that it is looked at once the page is there.
            missing += 1
            print(f"missing   {url}")
            continue
        status, reason = pile.add(url, decode(body))
        print(f"{status:9} {url}  {reason}".rstrip())
    decide(folder, pile)
    kept, doubtful, refused = (pile.count(status) for status in ("kept", "doubtful", "refused"))
    print(f"\nOf {kept + doubtful + refused} candidates, {kept} are clean leases. {doubtful} are set apart, because something does not add up.")
    for reason, number in pile.reasons():
        print(f"{number:5}  {reason}")
    if missing:
        print(f"{missing} pages in links.tsv are missing or empty and were not looked at.")
    if pile.failed(want, most):
        print(f"STOP: the first {most} candidates gave fewer than {want} clean leases. Do not go on this way.")
        print(f"But first look at the {doubtful} that are set apart: a cafe on the ground floor is enough to put a good lease there.")
        return 3
    if kept >= want:
        return 0
    print(f"Go on: {want} clean leases are wanted, and {most} candidates may be looked at.")
    return 1


def _lines(rows: list[dict[str, Any]]) -> str:
    return "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows)


def tally(folder: Path) -> tuple[reading.Labels, list[Group], bool]:
    """Reads the labels, counts, and writes what is known and what is still to do. True when no question is open."""
    if not (folder / "pile.sqlite").exists():
        raise ValueError(f"there is no pile in {folder}. Store some leases first")
    for name in ("rarity.json", "to-label.jsonl", "to-compare.jsonl", "to-check.jsonl"):
        # An old file would pass for the one of this run if this run fails.
        (folder / name).unlink(missing_ok=True)
    pile = Pile(folder / "pile.sqlite")
    skipped = decide(folder, pile)
    typed = folder / "labels.jsonl"
    # Not splitlines(): a lease can hold signs that Python takes for the end of a line.
    found = reading.read(typed.read_text(encoding="utf-8").split("\n") if typed.exists() else [], pile)
    total = pile.count("kept")
    groups = count(found, total)
    quotes = {key: demand.quote for group in groups for demand in reversed(group.demands) for key in [demand.key]}
    pairs = {(min(group.keys[0], other), max(group.keys[0], other)) for group in groups for other in group.compare}
    against = contradictions(groups, found)
    done = bool(groups) and not (skipped or found.refused or found.open or pairs or against)
    (folder / "to-label.jsonl").write_text(_lines(found.open), encoding="utf-8")
    (folder / "to-check.jsonl").write_text(_lines(found.look), encoding="utf-8")
    (folder / "to-compare.jsonl").write_text(
        _lines([{"one": a, "one says": quotes[a], "other": b, "other says": quotes[b]} for a, b in sorted(pairs)]), encoding="utf-8"
    )
    rows = [
        {"mark": group.mark, "leases": len(group.leases), "twin": "not all compared" if group.compare else "none found among its nearest", "keys": group.keys, "text": group.demands[0].quote[:400]}
        for group in groups
    ]
    result = {"leases": total, "set apart": pile.count("doubtful"), "open questions": not done, **pile.by_hand(), "demands": rows}
    (folder / "rarity.json").write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    marks = Counter(group.mark for group in groups)
    print(f"{total} leases count, {pile.count('doubtful')} are set apart. {len(groups)} demands: {marks['common']} common, {marks['rare']} rare, {marks['single']} single")
    for at, reason in found.refused:
        print(f"refused   line {at} of labels.jsonl: {reason}")
    for a, b in against:
        print(f"refused   called both the same and different: {a!r} and {b!r}")
    if total <= 10:
        print("With ten leases or fewer nothing can be rare: two leases are already a fifth.")
    silent = sum(demand.what == reading.NO_DEMAND for demand in found.demands)
    print(f"{silent} sentences were labelled as no demand. Nobody has checked that.")
    if found.look:
        print(f"{len(found.look)} clauses have sentences with more words of duty than labels, perhaps a demand nobody named: see to-check.jsonl")
    if found.open:
        print(f"{len(found.open)} clauses have words that no label quotes: see to-label.jsonl")
    if pairs:
        print(f"{len(pairs)} pairs of demands are still to be compared: see to-compare.jsonl")
    if not done:
        print("There are open questions, so these counts can still change." + (" A decision was skipped." if skipped else ""))
    else:
        print("No open questions" + (", but look at the hints in to-check.jsonl." if found.look else "."))
    print(f"Single means: no twin found among its {NEIGHBORS} nearest. In quite different words a twin stays unseen.")
    return found, groups, done


def booklet(folder: Path) -> int:
    """Writes the page, but only when no question is open, and somebody has searched the whole list for a twin of each clause."""
    path, search = folder / "booklet.html", folder / "to-search.json"
    # An older page would pass for the one of this run.
    path.unlink(missing_ok=True)
    search.unlink(missing_ok=True)
    labels, groups, done = tally(folder)
    if not done:
        print("No booklet while there are open questions.")
        return 1
    pile = Pile(folder / "pile.sqlite")
    entries, left = choose(groups, pile)
    for group, reason in left:
        print(f"left out  {group.keys[0]}: {reason}")
    if not entries:
        print("No booklet: no single demand is called odd.")
        return 1
    # Another list than the one that was read can hold a twin that nobody has seen.
    read_list = fingerprint(labels.demands)
    unsure = [{"alone": one.demand.key, "list": read_list, "says": one.quote} for one in entries if labels.alone.get(one.demand.key) != read_list]
    doubtful = [
        {"right": one.demand.key, "words": one.words, "because": one.opposite, "above": [text for _, text in one.above if text], "says": one.quote}
        for one in entries
        if one.opposite and (one.demand.key, one.words) not in labels.right
    ]
    if unsure or doubtful:
        every = [{"key": group.keys[0], "says": group.demands[0].quote[:200]} for group in groups]
        search.write_text(json.dumps({"look": doubtful, "search": unsure, "demands": every}, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"No booklet yet, see to-search.json. Look for a twin of {len(unsure)} clauses among all {len(groups)} demands.")
        print(f"{len(doubtful)} labels may say the opposite of the lease. Correct each, or record that it is right.")
        return 1
    path.write_text(page(entries, pile.count("kept"), len(groups), date.today(), pile.left_out()), encoding="utf-8")
    print(f"{len(entries)} clauses in {path}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(prog="lease_pile", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    storing = commands.add_parser("store", help="clean, split, judge and store the pages listed in links.tsv")
    storing.add_argument("folder", type=Path, nargs="?", default=DATA)
    counting = commands.add_parser("count", help="read labels.jsonl, count the demands, and list what is still to be labelled or compared")
    counting.add_argument("folder", type=Path, nargs="?", default=DATA)
    printing = commands.add_parser("booklet", help="count, and write the twelve strangest single demands as a web page")
    printing.add_argument("folder", type=Path, nargs="?", default=DATA)
    options = parser.parse_args()
    try:
        if options.command == "count":
            return 0 if tally(options.folder)[2] else 1
        return booklet(options.folder) if options.command == "booklet" else store(options.folder)
    except (OSError, ValueError, sqlite3.Error) as error:
        print(f"Stopped: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
