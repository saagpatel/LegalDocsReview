"""Sorts office leases that were saved as web pages. Nothing here asks the network."""

import argparse
import sqlite3
import sys
from pathlib import Path

from .clean import decode
from .store import Pile

DATA = Path(__file__).resolve().parent.parent / "data"
WANT, MOST = 20, 200
"""Fewer clean leases than this from so many candidates: this way of finding leases does not work."""


def listed(folder: Path) -> list[tuple[Path, str]]:
    """The saved pages and the filing link of each, from links.tsv: a file name, a tab, a link."""
    pages = []
    for at, line in enumerate((folder / "links.tsv").read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        name, _, url = line.partition("\t")
        if not name or not url.strip() or Path(name).name != name or name in {".", ".."}:
            raise ValueError(f"line {at} of links.tsv is not a file name, a tab and a link")
        pages.append((folder / name, url.strip()))
    return pages


def store(folder: Path, want: int = WANT, most: int = MOST) -> int:
    """0: enough clean leases. 1: go on with more candidates. 3: stop, too few of them are any good."""
    pages = listed(folder)
    pile = Pile(folder / "pile.sqlite")
    missing = 0
    for path, url in pages:
        if pile.has(url):
            continue
        try:
            body = path.read_bytes()
        except OSError as error:
            missing += 1
            print(f"missing   {url}  {error.strerror}")
            continue
        status, reason = pile.add(url, decode(body))
        print(f"{status:9} {url}  {reason}".rstrip())
    kept, doubtful, refused = (pile.count(status) for status in ("kept", "doubtful", "refused"))
    print(f"\nOf {kept + doubtful + refused} candidates, {kept} are clean leases. {doubtful} are set apart, because their clauses do not add up.")
    for reason, count in pile.reasons():
        print(f"{count:5}  {reason}")
    if missing:
        print(f"{missing} pages in links.tsv are missing and were not looked at.")
    if kept >= want:
        return 0
    if kept + doubtful + refused < most:
        print(f"Go on: {want} clean leases are wanted, and {most} candidates may be looked at.")
        return 1
    print(f"STOP: {most} candidates gave fewer than {want} clean leases. Do not go on this way.")
    return 3


def main() -> int:
    parser = argparse.ArgumentParser(prog="lease_pile", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    storing = commands.add_parser("store", help="clean, split, judge and store the pages listed in links.tsv")
    storing.add_argument("folder", type=Path, nargs="?", default=DATA)
    options = parser.parse_args()
    try:
        return store(options.folder)
    except (OSError, ValueError, sqlite3.Error) as error:
        print(f"Stopped: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
