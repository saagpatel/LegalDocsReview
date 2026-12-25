"""Hides ten odd clauses in ten made-up leases and looks for them, through the real commands.

    uv run python -m tests.planted --count 200 --seed 1

The labels are written by hand, by whoever wrote the leases, and not by a model. So this shows that storing,
counting and finding work. It does not show that a model would label a clause well. `--slips` gives some labels
other words than the rest, as a labeller would now and then, and leaves it unsaid that they mean the same.

An eleventh lease breaks off before its signatures and has to be set apart. And every sentence of the ten, not only the
odd one, has to be offered for a label in its own clause.
"""

import argparse
import contextlib
import io
import json
import random
import sqlite3
import tempfile
from collections import Counter
from dataclasses import dataclass
from pathlib import Path

from lease_pile import __main__ as tool
from lease_pile.count import NEIGHBORS, Group, count
from lease_pile.labels import NO_DEMAND, Demand, Labels, sentences
from lease_pile.split import NUMBER
from tests.varied import LABELS, ODD, ORDINARY, MadeUp, cut_off, pile

ENOUGH, MOST_FALSE = 9, 5


@dataclass
class Result:
    found: list[str]
    """The odd clauses that came back alone, in their exact words."""
    false: list[str]
    """Ordinary clauses that came back as well."""
    settled: bool
    """Whether no question was open."""
    rounds: int


@dataclass
class Loss:
    sentences: list[str]
    """What stands in a lease and is not offered for a label in its own clause, or stands in a clause and is not of the lease."""
    cut_off: str
    """What became of the lease that breaks off: "doubtful" is right."""


def label(url: str, number: str, sentence: str, key: str, other_words: bool = False) -> dict[str, object]:
    who, duty, what = LABELS[key] if key else ("nobody", "states", NO_DEMAND)
    # Another labeller would say it in the first words of the sentence itself.
    what = " ".join(sentence.lower().rstrip(".").split()[:9]) if other_words else what
    fixed = {"who": who, "duty": duty, "what": what, "limit": "", "trigger": ""}
    return {"lease": url, "clause": number, "quote": sentence, **fixed, "odd": 9 if key in ODD else 1}


def _links(number: int) -> list[str]:
    return [f"https://made-up-lease-{at}.test/filing.htm" for at in range(1, number + 1)]


def astray(lease: MadeUp, clauses: list[tuple[str, str, str]]) -> list[str]:
    """The sentences of a lease that are not offered for a label in their own clause, that are offered in another one, and
    those of an exhibit that stand in a clause. Each clause is given as its number, text and heading.
    """
    offered = {(clause, text[a:b]) for clause, text, heading in clauses for a, b in sentences(text, heading)}
    # Without a title the number of the clause is offered with its first sentence.
    offered |= {(clause, one[number.end() :]) for clause, one in offered if (number := NUMBER.match(one))}
    wrong = set(lease.where.items()) ^ {(sentence, clause) for clause, sentence in offered if sentence in lease.where}
    return sorted({sentence for sentence, _ in wrong} | {one for one in lease.outside if any(one in text for _, text, _ in clauses)})


def loss(folder: Path, seed: int, size: int = 10, hidden: int = 10) -> Loss:
    """What the stored pile that `prepare` made no longer holds."""
    *links, last = _links(size + 1)
    with contextlib.closing(sqlite3.connect(folder / "pile.sqlite")) as db:
        rows = "SELECT number, clauses.text, heading FROM clauses JOIN leases ON leases.id = lease WHERE status = 'kept' AND url = ?"
        lost = [one for url, lease in zip(links, pile(size, seed, hidden), strict=True) for one in astray(lease, db.execute(rows, (url,)).fetchall())]
        status = db.execute("SELECT status FROM leases WHERE url = ?", (last,)).fetchone()
    return Loss(lost, status[0] if status else "nowhere")


def prepare(folder: Path, seed: int, size: int = 10, hidden: int = 10, slips: float = 0.0) -> dict[str, str]:
    """Stores a made-up pile, labels it, and answers what the count asks. Returns the sentences and their true demands."""
    dice = random.Random(f"slips {seed}")
    leases = pile(size, seed, hidden)
    links = _links(size + 1)
    for at, page in enumerate([*(lease.page for lease in leases), cut_off(seed)]):
        (folder / f"{at}.htm").write_text(page, encoding="utf-8")
    (folder / "links.tsv").write_text("".join(f"{at}.htm\t{url}\n" for at, url in enumerate(links)), encoding="utf-8")
    tool.store(folder)
    with contextlib.closing(sqlite3.connect(folder / "pile.sqlite")) as db:
        clauses = db.execute("SELECT url, number, clauses.text FROM clauses JOIN leases ON leases.id = lease WHERE status = 'kept'").fetchall()
    lines: list[dict[str, object]] = []
    truths = dict(zip(links, (lease.truth for lease in leases), strict=False))
    for url, number, text in clauses:
        for sentence, key in truths.get(url, {}).items():
            if sentence in text:
                lines.append(label(url, number, sentence, key, key in ORDINARY_KEYS and dice.random() < slips))
    (folder / "labels.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines), encoding="utf-8")
    return {sentence: key for lease in leases for sentence, key in lease.truth.items()}


ORDINARY_KEYS = {key for demands in ORDINARY.values() for key in demands}


def hunt(folder: Path, truth: dict[str, str], truly: bool = True) -> Result:
    """Counts, says of each pair that the count asks about whether it is the same, and counts again.

    Not `truly`: it calls every pair different, as somebody would who does not look.
    """
    for rounds in range(1, 30):
        _, groups, settled = tool.tally(folder)
        asked = [json.loads(line) for line in (folder / "to-compare.jsonl").read_text(encoding="utf-8").splitlines()]
        if not asked:
            break
        with (folder / "labels.jsonl").open("a", encoding="utf-8") as file:
            for pair in asked:
                same = truly and truth[pair["one says"]] == truth[pair["other says"]]
                file.write(json.dumps({"same" if same else "different": [pair["one"], pair["other"]]}) + "\n")
    alone = [group.demands[0].quote for group in groups if group.mark == "single"]
    odd = {sentence for sentence, key in truth.items() if key in ODD}
    return Result([one for one in alone if one in odd], [one for one in alone if one not in odd], settled, rounds)


def twins_proposed(seed: int, size: int = 10) -> tuple[int, int]:
    """If every wording had a label of its own: for how many of them is a true twin among the neighbors to compare?"""
    wordings = [(sentence, key) for demands in ORDINARY.values() for key, ways in demands.items() for sentence in ways]
    wordings += [(sentence, key) for key, (_, sentence) in ODD.items()]
    random.Random(f"twins {seed}").shuffle(wordings)
    demands = [Demand(at % size, "1", 0, sentence, "tenant", "must", f"wording number {at}", "", "") for at, (sentence, _) in enumerate(wordings)]
    groups: list[Group] = count(Labels(demands), 10 * len(demands))
    key_of = dict(wordings)
    by_name = {group.keys[0]: key_of[group.demands[0].quote] for group in groups}
    ordinary = [group for group in groups if by_name[group.keys[0]] in ORDINARY_KEYS]
    return sum(by_name[group.keys[0]] in {by_name[other] for other in group.compare} for group in ordinary), len(ordinary)


def run(seed: int, slips: float = 0.0, compare: bool = True) -> tuple[Result, Loss]:
    with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
        truth = prepare(Path(name), seed, slips=slips)
        return hunt(Path(name), truth, compare), loss(Path(name), seed)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=200)
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    print(f"seed {options.seed}, {options.count} piles of ten leases with ten odd clauses each")
    print(" slips  pairs compared  least found  most false  piles that pass  no open question")
    for slips, compare in ((0.0, True), (0.05, True), (0.05, False), (0.2, True), (0.2, False)):
        both = [run(at, slips, compare) for at in range(options.seed * 1_000_000, options.seed * 1_000_000 + options.count)]
        results = [result for result, _ in both]
        if not slips:
            lost = sum(len(one.sentences) for _, one in both)
            unseen = sum(one.cut_off != "doubtful" for _, one in both)
        good = Counter(len(one.found) >= ENOUGH and len(one.false) <= MOST_FALSE for one in results)
        least, most = min(len(one.found) for one in results), max(len(one.false) for one in results)
        settled = sum(one.settled for one in results)
        print(f"{slips:6.0%}  {'truly' if compare else 'all different':14}  {least:11}  {most:10}  {good[True]:15}  {settled:16}")
    print(f"Sentences that were lost or are in the wrong clause: {lost}. Leases with a cut end that were not set apart: {unseen}.")
    proposed, wordings = twins_proposed(options.seed)
    print(f"With a label of its own for each wording, {proposed} of {wordings} find a true twin among their {NEIGHBORS} neighbors.")


if __name__ == "__main__":
    main()
