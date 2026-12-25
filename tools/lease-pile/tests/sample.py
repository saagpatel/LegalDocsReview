"""Makes the booklet from twelve made-up leases with twelve odd clauses, to look at the page.

uv run python -m tests.sample FOLDER
"""

import json
import sys
from pathlib import Path

from lease_pile import __main__ as tool
from tests import planted


def make(folder: Path, seed: int = 12) -> int:
    folder.mkdir(parents=True, exist_ok=True)
    truth = planted.prepare(folder, seed, size=12, hidden=12)
    planted.hunt(folder, truth)
    if tool.booklet(folder) == 0:
        raise RuntimeError("a page before anybody has searched for twins")
    asked = json.loads((folder / "to-search.json").read_text(encoding="utf-8"))
    with (folder / "labels.jsonl").open("a", encoding="utf-8") as labels:
        for one in asked["search"]:
            if [truth[one["says"]]] == [truth[demand["says"]] for demand in asked["demands"] if truth[demand["says"]] == truth[one["says"]]]:
                labels.write(json.dumps({"alone": one["alone"], "list": one["list"]}) + "\n")
    return tool.booklet(folder)


if __name__ == "__main__":
    if len(sys.argv) != 2 or Path(sys.argv[1]).exists():
        sys.exit("Name one folder that does not exist yet.")
    sys.exit(make(Path(sys.argv[1])))
