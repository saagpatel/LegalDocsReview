"""Made-up piles with a file of labels in which some lines are wrong, to count what the reader and the counts let through.

    uv run python -m tests.odd_labels --count 2000 --seed 1

Each pile knows which lines are honest, and how many leases really make each demand. A demand can be worded in two
ways under two labels; sometimes the line that says so is left out, and then the count has to say it is not final.
"""

import argparse
import json
import random
from collections import Counter

from lease_pile.count import count
from lease_pile.labels import Labels, read
from lease_pile.store import Pile

THINGS = "keys lamps carpets windows ladders bicycles curtains invoices samples plants posters boxes cables chairs desks heaters fans mirrors carts bells".split()
DEEDS = "clean count hide paint polish lend return repair remove measure photograph weigh insure store lock".split()
WAYS = ("altered word", "other lease", "other clause", "cut word", "made-up limit", "made-up trigger", "unknown who", "field missing", "field added", "no JSON",
        "refused lease", "empty quote", "two words", "odd too large", "unknown keys")  # fmt: skip


def _sentence(verb: str, thing: str, wording: int, days: int) -> str:
    if wording:
        return f"If Landlord asks, the {thing} are something that Tenant has to {verb} within {days} days."
    return f"If Landlord asks, Tenant shall {verb} all {thing} within {days} days."


class MadeUp:
    """One pile, its lines, and the truth."""

    def __init__(self, seed: int) -> None:
        dice = self.dice = random.Random(f"labels {seed}")
        self.pile = Pile(":memory:")
        self.lines: list[str] = []
        self.wrong: dict[int, str] = {}
        """The lines that have to be refused, and what is wrong with each."""
        self.truth: dict[str, set[int]] = {}
        """Who really makes each demand."""
        self.names: dict[str, str] = {}
        """The demand that a key stands for."""
        total = dice.randint(4, 14)
        demands = [f"{verb} {thing}" for verb in dice.sample(DEEDS, 4) for thing in dice.sample(THINGS, 5)]
        two = set(dice.sample(demands, 5))
        labels = []
        for lease in range(1, total + 1):
            status = "kept" if lease < total else "doubtful"
            chosen = dice.sample(demands, dice.randint(4, 9))
            text = "OFFICE LEASE"
            for number in range(1, len(chosen) // 2 + 1):
                start, body = len(text) + 1, f"{number}. Terms."
                for what in chosen[2 * number - 2 : 2 * number]:
                    verb, thing = what.split()
                    wording, days = dice.randint(0, 1) if what in two else 0, dice.randint(3, 90)
                    quote = _sentence(verb, thing, wording, days)
                    body += f" {quote}"
                    key = f"{verb} all {thing}" if wording == 0 else f"{verb} the {thing} when asked"
                    label = {"lease": f"https://example.test/{lease}", "clause": str(number), "quote": quote, "who": "tenant", "duty": "must", "what": key,
                             "limit": f"{days} days", "trigger": "If Landlord asks"}  # fmt: skip
                    if status == "kept":
                        self.names[f"tenant must: {key}"] = what
                        self.truth.setdefault(what, set()).add(lease)
                        labels.append(label)
                    elif dice.random() < 0.5:
                        self._say(label, "refused lease")
                text = f"{text}\n{body}"
                self.pile.db.execute(
                    "INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (?, ?, 'Terms', '', ?, ?)",
                    (lease, str(number), start, body),
                )
            self.pile.db.execute("INSERT INTO leases VALUES (?, ?, 'office lease', ?, ?, '')", (lease, f"https://example.test/{lease}", text, status))
        for label in labels:
            self._say(label)
            if dice.random() < 0.15:
                self._spoil(dict(label), labels)
        keys: dict[str, list[str]] = {}
        for key, what in self.names.items():
            keys.setdefault(what, []).append(key)
        self.left_out = False
        for one in [both for both in keys.values() if len(both) == 2]:
            if dice.random() < 0.8:
                self._say({"same": one})
            else:
                self.left_out = True

    def _say(self, line: dict[str, object] | str, wrong: str = "") -> None:
        self.lines.append(line if isinstance(line, str) else json.dumps(line))
        if wrong:
            self.wrong[len(self.lines)] = wrong

    def _spoil(self, label: dict, labels: list[dict]) -> None:
        way = self.dice.choice([way for way in WAYS if way != "refused lease"])
        others = [one for one in labels if one["quote"] != label["quote"] and one["lease"] != label["lease"]]
        quote = label["quote"]
        if way == "altered word":
            label["quote"] = quote.replace("Landlord", "Lessor").replace("all", "any")
        elif way == "other lease" and others:
            label["quote"] = self.dice.choice(others)["quote"]
        elif way == "other clause":
            label["clause"] = str(int(label["clause"]) + 1)
        elif way == "cut word":
            label["quote"] = quote[: quote.index(" days")] + " day"
        elif way in {"made-up limit", "made-up trigger"}:
            label[way.split()[1]] = "within 100 weeks"
        elif way == "unknown who":
            label["who"] = "the tenant"
        elif way == "field missing":
            del label[self.dice.choice(sorted(label))]
        elif way == "field added":
            label["note"] = "sure"
        elif way == "empty quote":
            label["quote"] = self.dice.choice(("", " "))
        elif way == "two words":
            label.update(quote="Tenant shall" if "Tenant shall" in quote else "Tenant has", limit="", trigger="")
        elif way == "odd too large":
            label["odd"] = 11
        elif way == "unknown keys":
            self._say({"same": [f"tenant must: {label['what']}", "tenant must: fly away"]}, way)
            return
        elif way == "no JSON":
            self._say(json.dumps(label)[:-2], way)
            return
        else:
            return
        self._say(label, way)


def mark(one: MadeUp) -> tuple[list[str], str]:
    """Which wrong lines were believed, and whether the counts are right, called not final, or wrong in silence."""
    labels: Labels = read(one.lines, one.pile)
    refused = {at for at, _ in labels.refused}
    slips = [way for at, way in one.wrong.items() if at not in refused]
    slips += ["honest line refused" for _ in refused - set(one.wrong)]
    groups = count(labels, one.pile.count("kept"))
    total = one.pile.count("kept")
    wrong = silent = False
    for group in groups:
        real = one.truth[one.names[group.keys[0]]]
        expected = "single" if len(real) == 1 else "common" if len(real) / total >= 0.2 else "rare"
        if group.leases != real or group.mark != expected:
            wrong = True
            silent |= not group.compare and group.mark != "common"
    if len(groups) != len(one.truth) and not one.left_out:
        return slips, "wrong without notice"
    return slips, "wrong without notice" if silent else "wrong and said so" if wrong else "right"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    planted: Counter[str] = Counter()
    slips: Counter[str] = Counter()
    marks: Counter[str] = Counter()
    for seed in range(options.seed * 1_000_000, options.seed * 1_000_000 + options.count):
        one = MadeUp(seed)
        planted.update(one.wrong.values())
        believed, verdict = mark(one)
        slips.update(believed)
        marks[verdict] += 1
    print(f"seed {options.seed}, {options.count} piles, {planted.total()} wrong lines, {slips.total()} read wrongly {dict(slips) or ''}")
    for verdict, number in sorted(marks.items()):
        print(f"{number:6}  counts {verdict}")


if __name__ == "__main__":
    main()
