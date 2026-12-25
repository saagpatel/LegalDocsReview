"""uv run python -m lease_pile gather --want 20"""

import argparse
import sys
from pathlib import Path

from .fetch import Fetcher, Refused, exhibits, search_url
from .store import Pile

DATA = Path(__file__).resolve().parent.parent / "data"


def gather(want: int, most: int) -> int:
    fetcher = Fetcher(DATA / "pages")
    DATA.mkdir(exist_ok=True)
    pile = Pile(DATA / "pile.sqlite")
    page = 0
    while (clean := pile.counts()[0]) < want and pile.counts()[1] < most:
        links = exhibits(fetcher.get(search_url(page)))
        if not links:
            break
        for url, title in links:
            if pile.has(url):
                continue
            refused = pile.add(url, title, fetcher.get(url).decode("utf-8", errors="replace"))
            print(f"{'keep' if refused is None else 'skip'}  {url}{'' if refused is None else '  ' + refused}")
            if pile.counts()[0] >= want or pile.counts()[1] >= most:
                break
        page += 1
    clean, looked = pile.counts()
    print(f"\n{clean} clean leases from {looked} candidates.")
    if clean < want:
        print("Clean leases are scarce. Stop here and look at the reasons above.")
        return 1
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(prog="lease_pile", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    collect = commands.add_parser("gather", help="find, fetch and clean leases")
    collect.add_argument("--want", type=int, default=20, help="clean leases to stop at")
    collect.add_argument("--most", type=int, default=200, help="candidates to look at before giving up")
    options = parser.parse_args()
    try:
        return gather(options.want, options.most)
    except Refused as refusal:
        print(refusal, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
