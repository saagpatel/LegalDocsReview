"""Sorts office leases that were saved as web pages. Nothing here asks the network."""

import argparse
import sqlite3
import sys
from pathlib import Path

from .clean import decode
from .store import Pile, made_up

DATA = Path(__file__).resolve().parent.parent / "data"
WANT, MOST = 20, 200
"""Fewer clean leases than this from so many candidates: this way of finding leases does not work."""


def listed(folder: Path) -> list[tuple[Path, str]]:
    """The saved pages and the filing link of each, from links.tsv: a file name, a tab, a link. All or none are good."""
    pages = []
    for at, line in enumerate((folder / "links.tsv").read_text(encoding="utf-8-sig").splitlines(), 1):
        if not line.strip():
            continue
        name, _, url = line.partition("\t")
        if not name or not url.strip() or Path(name).name != name or name in {".", ".."} or (folder / name).is_symlink():
            raise ValueError(f"line {at} of links.tsv is not a file name in this folder, a tab and a link")
        pages.append((folder / name, url.strip()))
    if len({made_up(url) for _, url in pages}) > 1:
        raise ValueError("made-up leases and real ones do not go into one pile")
    return pages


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
