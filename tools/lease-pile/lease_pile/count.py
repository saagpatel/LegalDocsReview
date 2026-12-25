"""Counts how many leases make each demand: common, rare, or single.

A demand that is worded in two ways, under two labels, would be counted as two. So a demand only counts as checked
once somebody has said of its nearest neighbors that they are different. The other way around nothing helps: two
demands that were given the same label are one here.
"""

import math
import re
from collections import Counter, defaultdict
from dataclasses import dataclass, field

from .labels import NO_DEMAND, Demand, Labels

NEIGHBORS = 5
WORD = re.compile(r"[a-z]{3,}")
EMPTY = frozenset(
    "the and any all for that this with its not shall must may will has have been which from into such than "
    "tenant landlord lease premises building space other party either under without upon".split()
)


@dataclass
class Group:
    demands: list[Demand]
    mark: str = ""
    compare: list[str] = field(default_factory=list)
    """The keys of neighbors that nobody has compared it with. Empty: checked."""

    @property
    def leases(self) -> set[int]:
        return {demand.lease for demand in self.demands}

    @property
    def keys(self) -> list[str]:
        return list(dict.fromkeys(demand.key for demand in self.demands))


def rarity(leases: int, total: int) -> str:
    """Common: a fifth of the leases or more. Rare: two leases up to that. Single: one."""
    if leases == 1:
        return "single"
    return "common" if 5 * leases >= total else "rare"


def _bag(group: Group) -> Counter[str]:
    text = " ".join(f"{demand.what} {demand.what} {demand.quote}" for demand in group.demands[:4])
    words = (word for word in WORD.findall(text.lower()) if word not in EMPTY)
    return Counter(re.sub(r"(ations?|ments?|ings?|ed|es|s|e|ly)$", "", word) if len(word) > 4 else word for word in words)


def nearest(groups: list[Group]) -> list[list[int]]:
    """For each group the others that share most of its words, uncommon words first."""
    bags = [_bag(group) for group in groups]
    seen = Counter(word for bag in bags for word in bag)
    having: dict[str, list[tuple[int, float]]] = defaultdict(list)
    vectors = []
    for at, bag in enumerate(bags):
        weights = {word: (1 + math.log(n)) * math.log(1 + len(bags) / seen[word]) for word, n in bag.items()}
        size = math.sqrt(sum(x * x for x in weights.values())) or 1.0
        vectors.append({word: x / size for word, x in weights.items()})
        for word, x in vectors[-1].items():
            having[word].append((at, x))
    near = []
    for at, vector in enumerate(vectors):
        score: dict[int, float] = defaultdict(float)
        for word, x in vector.items():
            for other, y in having[word]:
                score[other] += x * y
        score.pop(at, None)
        near.append(sorted(score, key=lambda other: (-score[other], other))[:NEIGHBORS])
    return near


def count(labels: Labels, total: int) -> list[Group]:
    """The demands, most frequent first. `total` is the number of leases in the pile."""
    by_key: dict[str, list[Demand]] = defaultdict(list)
    for demand in labels.demands:
        if demand.what != NO_DEMAND:
            by_key[demand.key].append(demand)
    root = {key: key for key in by_key}

    def top(key: str) -> str:
        while root[key] != key:
            key = root[key]
        return key

    for a, b in sorted(labels.same):
        if a in root and b in root:
            root[top(b)] = top(a)
    joined: dict[str, list[Demand]] = defaultdict(list)
    for key, demands in by_key.items():
        joined[top(key)] += demands
    groups = [Group(demands) for demands in joined.values()]
    groups.sort(key=lambda group: (-len(group.leases), group.keys[0]))
    near = nearest(groups)
    for at, group in enumerate(groups):
        group.mark = rarity(len(group.leases), total)
        group.compare = [groups[other].keys[0] for other in near[at] if not told_apart(group, groups[other], labels)]
    return groups


def told_apart(one: Group, other: Group, labels: Labels) -> bool:
    return any((min(a, b), max(a, b)) in labels.different for a in one.keys for b in other.keys)


def contradictions(groups: list[Group], labels: Labels) -> list[tuple[str, str]]:
    """Pairs that are called different although other lines make them the same."""
    home = {key: at for at, group in enumerate(groups) for key in group.keys}
    return sorted(pair for pair in labels.different if pair[0] in home and home[pair[0]] == home.get(pair[1]))
