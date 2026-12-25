"""Amounts typed in two pieces that look the same or not, in every unit, to count how often one is torn or glued.

    uv run python -m tests.odd_styles --count 2000 --seed 1

The look is decided first and then written down in some odd way, so the truth does not come from the code under test.
"""

import argparse
import random
from collections import Counter

from lease_pile.clean import paragraphs


def size(dice: random.Random, points: float, around: float) -> str:
    """An element of this size inside text of another."""
    ways = [
        f"font-size:{points:g}pt",
        f"font-size:{points / 0.75:.2f}px",
        f"font-size:{points / around * 100:.1f}%",
        f"font-size:{points / around:.3f}em",
        f"font:{points:g}pt Times",
    ]
    ways += [f"font-size: {points / 72:.4f}in", f"FONT-SIZE:{points / 12:.3f}rem"]
    return dice.choice(ways)


def moved(dice: random.Random, points: float) -> str:
    """The style that raises an element so far. Down when it is less than nothing."""
    return dice.choice(
        (
            f"position:relative;top:{-points:g}pt",
            f"position:relative; bottom:{points / 0.75:.2f}px",
            f"vertical-align:{points:g}pt",
            f"vertical-align: {points / 0.75:.2f}px",
        )
    )


def amount(seed: int) -> tuple[str, str, str]:
    """A page, the line it shows, and what was done to it."""
    dice = random.Random(f"amount {seed}")
    around = dice.choice((9.0, 10.0, 11.0, 12.0))
    front, back = str(dice.randint(1, 999)), f"{dice.randint(0, 999):03}"
    kind = dice.choice(("one look", "raised and lowered again", "pulled closer", "raised", "smaller", "pushed away"))
    if kind == "one look":
        piece = f'<span style="{size(dice, around, around)}">{back}</span>'
    elif kind == "raised and lowered again":
        up = dice.choice((3.0, -2.0, 4.5))
        piece = f'<span style="{moved(dice, up)}"><span style="{moved(dice, -up)}">{back}</span></span>'
    elif kind == "pulled closer":
        near = dice.choice(
            ("margin-left:-1pt", "margin:0 0 0 -.02in", "margin-left:-3pt;padding-left:2pt", "margin: 0 -1px", "margin-left:-4px;padding:0 0 0 3pt")
        )
        piece = f'<span style="{near}">{back}</span>'
    elif kind == "raised":
        piece = f'<span style="{moved(dice, dice.choice((3.0, 4.0, -3.0)))}">{back}</span>'
    elif kind == "smaller":
        piece = f'<span style="{size(dice, around * dice.choice((0.5, 0.6, 0.75)), around)}">{back}</span>'
    else:
        piece = f'<span style="{dice.choice(("margin-left:.5in", "padding:0 0 0 9pt", "margin-left:-2pt;padding-left:14pt", "margin:0 1em"))}">{back}</span>'
    together = kind in {"one look", "raised and lowered again", "pulled closer"}
    return f'<p style="font-size:{around:g}pt">$1,{front}{piece} a year</p>', f"$1,{front}{'' if together else ' '}{back} a year", kind


def count(seed: int, number: int) -> tuple[Counter[str], Counter[str]]:
    kinds: Counter[str] = Counter()
    wrong: Counter[str] = Counter()
    for at in range(seed * 1_000_000, seed * 1_000_000 + number):
        page, wanted, kind = amount(at)
        kinds[kind] += 1
        wrong[kind] += paragraphs(page) != [wanted]
    return kinds, wrong


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    kinds, wrong = count(options.seed, options.count)
    print(f"seed {options.seed}, {options.count} amounts, {wrong.total()} read wrong")
    for kind, number in sorted(kinds.items()):
        print(f"{number:6}  {kind}: {wrong[kind]} wrong")


if __name__ == "__main__":
    main()
