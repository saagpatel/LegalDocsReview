"""Makes the booklet from twelve made-up leases with twelve odd clauses, to look at the page.

uv run python -m tests.sample FOLDER
"""

import json
import sys
from pathlib import Path

from lease_pile import __main__ as tool
from tests import planted


def _key(truth: dict[str, str], says: str) -> str:
    """Which demand a quote holds. Behind a list of exhibits, whose lines have no full stop, it begins with that list."""
    return truth.get(says) or next(key for sentence, key in truth.items() if key and says.endswith(f"\n{sentence}"))


def make(folder: Path, seed: int = 12) -> int:
    folder.mkdir(parents=True, exist_ok=True)
    truth = planted.prepare(folder, seed, size=12, hidden=12)
    planted.hunt(folder, truth)
    tool.booklet(folder)
    asked = json.loads((folder / "to-search.json").read_text(encoding="utf-8"))
    with (folder / "labels.jsonl").open("a", encoding="utf-8") as labels:
        # A "not" in a clause above the quote makes the tool ask. The labels are those of the made-up sentences, so they fit.
        labels.writelines(json.dumps({"right": one["right"], "words": one["words"]}) + "\n" for one in asked["look"])
        meant = [_key(truth, demand["says"]) for demand in asked["demands"]]
        for one in asked["search"]:
            if meant.count(_key(truth, one["says"])) == 1:
                labels.write(json.dumps({"alone": one["alone"], "list": one["list"]}) + "\n")
    return tool.booklet(folder)


if __name__ == "__main__":
    if len(sys.argv) != 2 or Path(sys.argv[1]).exists():
        sys.exit("Name one folder that does not exist yet.")
    sys.exit(make(Path(sys.argv[1])))
