"""Made-up piles with a file of labels in which some lines are wrong, to count what the reader and the counts let through.

    uv run python -m tests.odd_labels --count 2000 --seed 1

Each pile knows which lines are honest, and how many leases really make each demand. Some demands are worded in two
ways, under two labels. Then the pairs that the count asks about are answered truly until no question is open, and
only then is it compared with the truth. With `--far` the two wordings share hardly any words.
"""

import argparse
import json
import random
from collections import Counter

from lease_pile.count import contradictions, count
from lease_pile.labels import read
from lease_pile.store import Pile

THINGS = "keys lamps carpets windows ladders bicycles curtains invoices samples plants posters boxes cables chairs desks heaters fans mirrors carts bells".split()
DEEDS = "clean count hide paint polish lend return repair remove measure photograph weigh insure store lock".split()
OTHER_WORDS = dict(zip(THINGS + DEEDS, (
    "openers lights rugs panes steps cycles drapes bills specimens greenery placards crates wires seats tables radiators blowers looking-glasses trolleys chimes"
    " scrub tally conceal coat shine loan bring-back fix take-away gauge picture heave cover keep secure").split(), strict=True))  # fmt: skip
WAYS = ("altered word", "other lease", "other clause", "cut word", "made-up limit", "made-up trigger", "unknown who", "field missing", "field added", "no JSON",
        "refused lease", "empty quote", "two words", "odd too large", "unknown keys", "two sentences", "half a sign")  # fmt: skip


def _sentence(verb: str, thing: str, wording: int, days: int) -> str:
    if wording == 2:
        return f"If Landlord asks, the {OTHER_WORDS[thing]} are up to Tenant to {OTHER_WORDS[verb]} within {days} days."
    if wording:
        return f"If Landlord asks, the {thing} are something that Tenant has to {verb} within {days} days."
    return f"If Landlord asks, Tenant shall {verb} all {thing} within {days} days."


class MadeUp:
    """One pile, its lines, and the truth."""

    def __init__(self, seed: int, far: bool = False) -> None:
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
                    wording, days = dice.choice((0, 2 if far else 1)) if what in two else 0, dice.randint(3, 90)
                    quote = _sentence(verb, thing, wording, days)
                    body += f" {quote}"
                    key = (f"{verb} all {thing}", f"{verb} the {thing} when asked", f"{OTHER_WORDS[verb]} the {OTHER_WORDS[thing]}")[wording]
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
        elif way == "two sentences":
            lease, number = int(label["lease"].rsplit("/", 1)[1]), label["clause"]
            text = self.pile.db.execute("SELECT text FROM clauses WHERE lease = ? AND number = ?", (lease, number)).fetchone()[0]
            label.update(quote=text.split("Terms. ")[1], limit="", trigger="")
        elif way == "half a sign":
            label["what"] += " \ud800"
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


def slips(one: MadeUp) -> list[str]:
    """Which wrong lines were believed, and honest ones that were not."""
    refused = {at for at, _ in read(one.lines, one.pile).refused}
    return [way for at, way in one.wrong.items() if at not in refused] + ["honest line refused" for _ in refused - set(one.wrong)]


def settled(one: MadeUp) -> str:
    """Drops the wrong lines, answers what the count asks until no question is open, and compares it with the truth."""
    lines = [line for at, line in enumerate(one.lines, 1) if at not in one.wrong]
    total = one.pile.count("kept")
    for _ in range(30):
        labels = read(lines, one.pile)
        groups = count(labels, total)
        pairs = {(min(group.keys[0], other), max(group.keys[0], other)) for group in groups for other in group.compare}
        if labels.refused or labels.open or contradictions(groups, labels):
            return "open questions for ever"
        if not pairs:
            break
        lines += [json.dumps({"same" if one.names[a] == one.names[b] else "different": [a, b]}) for a, b in sorted(pairs)]
    else:
        return "open questions for ever"
    found = sorted((sorted(group.leases), group.mark) for group in groups)
    marks = {what: "single" if len(real) == 1 else "common" if len(real) / total >= 0.2 else "rare" for what, real in one.truth.items()}
    return "no open questions, right" if found == sorted((sorted(real), marks[what]) for what, real in one.truth.items()) else "no open questions, WRONG"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=2000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--far", action="store_true")
    options = parser.parse_args()
    planted: Counter[str] = Counter()
    believed: Counter[str] = Counter()
    marks: Counter[str] = Counter()
    for seed in range(options.seed * 1_000_000, options.seed * 1_000_000 + options.count):
        one = MadeUp(seed, options.far)
        planted.update(one.wrong.values())
        believed.update(slips(one))
        marks[settled(one)] += 1
    print(f"seed {options.seed}, {options.count} piles, {planted.total()} wrong lines, {believed.total()} read wrongly {dict(believed) or ''}")
    for verdict, number in sorted(marks.items()):
        print(f"{number:6}  {verdict}")


if __name__ == "__main__":
    main()
