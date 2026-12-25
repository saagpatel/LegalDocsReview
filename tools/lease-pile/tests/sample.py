"""Makes the booklet from twelve made-up leases with twelve odd clauses, to look at the page.

uv run python -m tests.sample FOLDER
"""

import sys
from pathlib import Path

from lease_pile import __main__ as tool
from tests import planted


def make(folder: Path, seed: int = 12) -> int:
    folder.mkdir(parents=True, exist_ok=True)
    planted.hunt(folder, planted.prepare(folder, seed, size=12, hidden=12))
    return tool.booklet(folder)


if __name__ == "__main__":
    if len(sys.argv) != 2 or Path(sys.argv[1]).exists():
        sys.exit("Name one folder that does not exist yet.")
    sys.exit(make(Path(sys.argv[1])))
