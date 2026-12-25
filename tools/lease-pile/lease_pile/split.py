"""Splits a lease at its own numbered headings, with plain code, not a model.

The signature page and the exhibits behind it are not part of any clause. A list of exhibits in the last
clause is, when the signatures follow behind it.

Leases are numbered in too many ways for rules like these to be right every time. So the result
is checked against the numbers that were not used, and `Split.doubts` says what does not add up.
Leave a lease with doubts out, or look at it.
"""

import re
from collections.abc import Callable
from dataclasses import dataclass, replace
from statistics import median

NUMBER = re.compile(
    r"(?:(?P<word>article|section|paragraph)\s+(?P<named>\d{1,3}(?:\.\d{1,3})*|[ivxl]+)\b[.:)]?"
    r"|(?P<plain>\d{1,3}(?:\.\d{1,3})+)[.:)]?(?=\s|$)"
    r"|(?P<single>\d{1,3})[.:)](?=\s|$))\s*[-–—]?\s*",
    re.IGNORECASE,
)
TYPED = re.compile(r"(?:(?:[Aa]rticle|ARTICLE|[Ss]ection|SECTION)\s+)?\d{1,3}(?:\.\d{1,3})*[.)]?[A-Z]")
"""A line such as "9.Notices" or "7A. Storage", which may be a clause although NUMBER cannot read it."""
# A line that can end the lease itself: the signatures, or the heading of an exhibit. It ends the
# lease only when the numbers do not carry on behind it.
BORDER = re.compile(
    r"in witness whereof\b.*|executed (by|as of|on)\b.{0,80}"
    r"|((signature page|signatures)\b.{0,60}|(building )?rules (and|&) regulations"
    r"|(tenant )?work ?letter( agreement)?|guarant(y|ee)( of lease)?"
    r"|(exhibit|schedule|annex|appendix|rider|attachment)\s+[\"“']?([a-z]{1,2}|[ivx]+|\d{1,2})[\"”']?(\W.{0,80})?)(?<!\.)",
    re.IGNORECASE,
)
PARTY = re.compile(r"(landlord|tenant|lessor|lessee)\s*(:.{0,80})?|.{1,80}, (as )?(landlord|tenant|lessor|lessee)[.:]?", re.IGNORECASE)
SIGNS = re.compile(r"by\s*:.{0,80}", re.IGNORECASE)
"""Together, one soon behind the other, these are signatures without any words in front of them."""
LISTED = re.compile(r":$|\b(exhibits?|schedules?|annex(es)?|appendi(x|ces)|riders?|attachments?|attached)\b", re.IGNORECASE)
"""What a line says that may lead in a list of papers, or only mention one."""
LEADS_IN = re.compile(
    r":$|^(?=.*\b(exhibits|schedules|annexes|appendices|riders|attachments)\b).*\b(the following\b|following\W*$|(named|listed|described|set out) (here|below)\b)",
    re.IGNORECASE,
)
"""What a line says that surely does."""
ENTRY = re.compile(r"((?:exhibit|schedule|annex|appendix|rider|attachment)\s+[\"“']?(?:[a-z]{1,2}|[ivx]+|\d{1,2})\b)[\"”']?(?:\s*[-–—:.,(]\s*\w|\s+(?-i:[A-Z])).*", re.IGNORECASE)
"""A paper with its name on the same line, as in a list: "Exhibit A - Floor Plan"."""
LONGEST_TAIL = 1500
"""More letters than this between a list of papers and the signatures are perhaps an exhibit."""
DUTY_WORDS = re.compile(
    r"\b(shall|must|may|will|agrees?|covenants?(?= (?:to|that|and agrees?)\b)"
    r"|(is|are)( not)? (required|entitled|obligated|obliged|prohibited|forbidden|permitted|allowed))\b",
    re.IGNORECASE,
)
VERBS = re.compile(
    r"\b((?<!as[ -])is|are|was|were|has|have|does|do|can|cannot)\b|\b(prohibited|forbidden)\W*$"
    r"|^\W*(tenant|landlord|lessee|lessor)( not)? to (?!(the )?(tenant|landlord|lessee|lessor)\b)|^\W*(?-i:No [a-z])",
    re.IGNORECASE,
)
"""Signs that a short line says something: a verb, or "Pets prohibited", "Tenant to sweep the hall" and "No smoking"."""
SHORT = 90
MOST_LONG_ITEMS = 7
"""More numbered texts than this inside one clause are perhaps the clauses themselves."""
LONGEST_LIST = 15
"""More numbers than this inside one clause are perhaps the rules of an exhibit."""
MOST_NUMBERS = 3000
"""Far more than any lease has. Keeps a page full of numbers from taking minutes."""


@dataclass(frozen=True)
class Clause:
    number: str
    """As it is printed: "7", "7.1", "IV"."""
    heading: str
    text: str
    start: int
    """Where `text` begins in the joined lease; `end` follows from its length."""
    article: str = ""
    """The title of the article it stands in, when that is a line of its own."""

    @property
    def end(self) -> int:
        return self.start + len(self.text)


@dataclass(frozen=True)
class Split:
    clauses: list[Clause]
    doubts: list[str]
    """Signs that the clauses are not the ones of the lease. Empty does not prove that they are."""


@dataclass(frozen=True)
class Candidate:
    """A line that opens with a number, which may or may not be a heading."""

    start: int
    parts: tuple[int, ...]
    number: str
    heading: str
    weight: int
    after_border: int
    """How many borders stand before it."""
    named: bool
    """Whether a word such as "Section" stands in front, as in a cross reference."""
    size: int
    """The letters from here to the next number."""
    line: int
    """The letters of its own line, or of the next one when the number stands alone."""
    style: str
    """How the number is written: its word, or the bracket behind it."""


@dataclass(frozen=True)
class Reading:
    """The lease as it reads from one of its numbers 1."""

    run: list[Candidate]
    split: Split
    at_the_end: list[str]
    """Doubts about the end of the lease. Another start cannot settle them, so they do not count against this one."""


def _roman(value: str) -> int:
    digits = [{"i": 1, "v": 5, "x": 10, "l": 50}[c] for c in value.lower()]
    after = [*digits[1:], 0]
    return sum(-a if a < b else a for a, b in zip(digits, after, strict=True))


def _parts(value: str) -> tuple[int, ...]:
    if not value[0].isdigit():
        return (_roman(value),)
    return tuple(int(part) for part in value.split("."))


def _follows(new: tuple[int, ...], last: tuple[int, ...]) -> bool:
    """True when `new` could be the next heading after `last`: a small step on."""
    if new[0] != last[0]:
        return 0 < new[0] - last[0] <= 3 and all(part <= 1 for part in new[1:])
    # From 3 to 3.1, or from 3.4.2 to 3.5, but not from 3 to a rent of 3.50.
    level = min(len(new) - 1, len(last))
    return new > last and new[level] - (last[level] if level < len(last) else 0) <= 3


def _heading(rest: str) -> str:
    """The title after the number: up to its full stop, or the whole short line."""
    title = re.split(r"(?<=[a-z\")])[.:]\s|[.:]$|\s[-–—]\s", rest, maxsplit=1, flags=re.IGNORECASE)[0].strip()
    return title if 0 < len(title) <= SHORT else ""


def _looks_like_a_title(title: str) -> bool:
    return bool(title) and title[0].isupper() and len(title.split()) <= 10


def _is_a_sentence(line: str) -> bool:
    """Whether a short line says something, and is not only a title.

    "Tenant shall keep the roof clean", "Rent is due monthly" and "No pets on the roof." do, but
    "Repairs by Landlord." does not. A title in small letters with a full stop, such as "Damage by
    fire and other causes.", is taken for a sentence. That costs a clause that says nothing, and the
    parts below it still have to know it as their title.
    """
    if DUTY_WORDS.search(line) or VERBS.search(line):
        return True
    words = re.findall(r"[^\W\d_][\w'’-]*", line)
    small = [word[0].islower() for word in words[1:] if len(word) > 3]
    return line.rstrip().endswith((".", "!", ";", ":")) and len(words) >= 4 and 2 * sum(small) >= len(small) > 0


def _without_lists(found: list[Candidate]) -> list[Candidate]:
    """Leaves out lists that start at 1 again, inside a clause or in an exhibit.

    A number can carry on the list or the lease: after clause 6 with a list of
    six, 7 is the next clause. It belongs to the list when the same number comes
    once more before another list starts, or when a border stands before the list.
    """
    kept = [found[0]]
    lists: list[tuple[int, bool]] = []
    for at, one in enumerate(found[1:], 1):
        number = one.parts[0]
        if len(one.parts) == 1:
            if number == 1:
                lists.append((1, one.after_border > kept[-1].after_border))
                continue
            while lists and lists[-1][0] + 1 != number and any(last + 1 == number for last, _ in lists):
                lists.pop()
            if lists and lists[-1][0] + 1 == number:
                behind = lists[-1][1]
                if behind or number != kept[-1].parts[0] + 1 or _comes_again(found, at):
                    lists[-1] = (number, behind)
                    continue
        if _follows(one.parts, kept[-1].parts):
            lists.clear()
        kept.append(one)
    return kept


def _comes_again(found: list[Candidate], at: int) -> bool:
    for later in found[at + 1 :]:
        if later.parts == (1,):
            return False
        if later.parts == found[at].parts:
            return True
    return False


def _best_run(found: list[Candidate]) -> list[Candidate]:
    """The most convincing sequence of headings that begins with the first one.

    A line may open with a cross reference, so a number can still turn up more
    than once. A title counts for more than none. Of two equals the earlier wins.
    """
    score = [found[0].weight] + [0] * (len(found) - 1)
    before = [-1] * len(found)
    for i, one in enumerate(found[1:], 1):
        for j in range(max(0, i - 200), i):
            if score[j] and score[j] + one.weight > score[i] and _follows(one.parts, found[j].parts):
                score[i], before[i] = score[j] + one.weight, j
    run: list[Candidate] = []
    at = max(range(len(found)), key=score.__getitem__)
    while at >= 0:
        run.append(found[at])
        at = before[at]
    return run[::-1]


def _clauses(run: list[Candidate], end: int, lease: str) -> list[Clause]:
    clauses = []
    article, title = 0, ""
    for at, one in enumerate(run):
        following = run[at + 1] if at + 1 < len(run) else None
        text = lease[one.start : following.start if following else end].rstrip("\n")
        # "ARTICLE 7" with its title, right above "7.1", is a heading and not a clause of its own.
        above = following and following.parts[0] == one.parts[0] and len(following.parts) > len(one.parts)
        rest = text[NUMBER.match(text).end() :]
        # A line behind the title that ends like a sentence is text: "Tenant shall pay the following:".
        bare = len(rest) < SHORT and not re.search(r"[.:]\s+\S", rest) and not re.search(r"\n.*[.:;]$", rest)
        if above and bare:
            article, title = one.parts[0], one.heading
            # A short demand is both: the title of its parts, and a clause of its own.
            if _is_a_sentence(rest):
                clauses.append(Clause(one.number, one.heading, text, one.start))
        else:
            clauses.append(Clause(one.number, one.heading, text, one.start, title if one.parts[0] == article else ""))
    return clauses


def _has_text(clauses: list[Clause]) -> bool:
    return bool(clauses) and median(len(clause.text) for clause in clauses) >= 100


def _skipped(last: tuple[int, ...], new: tuple[int, ...]) -> bool:
    """Whether a number seems to be missing between two clauses: from 6 to 8, from 3.1 to 3.3, or from 3 to 3.2."""
    for a, b in zip(last, new, strict=False):
        if a != b:
            return b - a > 1
    return len(new) > len(last) and new[len(last)] > 1


def _is_a_list(lines: list[str]) -> bool:
    """Whether these lines are papers by name, "Exhibit A - Floor Plan", and then nothing but text, without the heading of an exhibit."""
    count = next((at for at, line in enumerate(lines) if not ENTRY.fullmatch(line)), len(lines))
    papers = [match[1].lower() for line in lines if (match := ENTRY.fullmatch(line))]
    return (
        len(set(papers)) == len(papers) == count > 0
        and not any(line.isupper() for line in lines)
        and all((len(line) > SHORT or _is_a_sentence(line)) and not BORDER.fullmatch(line) for line in lines[count:])
    )


def _end(borders: list[tuple[int, bool]], last: Candidate, found: list[Candidate], lease: str) -> tuple[int, bool, list[str]]:
    """Where the last clause ends, whether signatures stand there, and what is unsure about it.

    An exhibit is named on a line of its own in two places: above the exhibit, and in a list of papers inside the
    last clause. With signatures behind it, it is taken for a list without a doubt only when it plainly is one.
    """
    behind = [border for border in borders if border[0] > last.start]
    if not behind:
        return len(lease), True, [f"nothing shows where clause {last.number} ends: neither signatures nor an exhibit follow"]
    first, by_signature = behind[0]
    if by_signature:
        return first, True, []
    name = lease[first:].split("\n", 1)[0][:40]
    signed = next((start for start, signature in behind if signature), None)
    number = next((one.start for one in found if one.start > first), len(lease))
    lead = lease[last.start : first].rstrip().rsplit("\n", 1)[-1]
    if signed is not None and signed < number:
        if LEADS_IN.search(lead) and signed - first <= LONGEST_TAIL and _is_a_list(lease[first:signed].strip().split("\n")):
            return signed, True, []
        return signed, True, [f"the text behind {name} may be an exhibit and not clause {last.number}"]
    # Above an exhibit stands its title, and then come its numbers. Not so when text stands there, when nothing numbered
    # and no signatures follow at all, or when signatures follow a list of papers with numbers in it.
    led_in = bool(LISTED.search(lead))
    lines = lease[first:number].strip().split("\n")
    text = any(
        not BORDER.fullmatch(line) and (led_in or _is_a_sentence(line) or bool(ENTRY.fullmatch(before) and not line.isupper()))
        for before, line in zip(lines, lines[1:], strict=False)
    )
    if text or (signed is None and number == len(lease)) or (led_in and signed is not None):
        return first, False, [f"clause {last.number} may go on behind {name}"]
    return first, False, []


def _cut_off(found: list[Candidate], run: list[Candidate]) -> list[str]:
    """Whether the contents in front of the lease, counted on from 1, reach a higher number than its last clause."""
    highest: tuple[int, ...] = ()
    last: tuple[int, ...] = ()
    for one in found:
        if one.start >= run[0].start:
            break
        if one.parts in {(1,), (1, 1)} or (last and _follows(one.parts, last)):
            last = one.parts
            highest = max(highest, last)
    highest = highest[: max(len(one.parts) for one in run)]
    if highest <= run[-1].parts:
        return []
    return [f"the contents go on to {'.'.join(map(str, highest))}, but the clauses end with {run[-1].number}"]


def _doubts(found: list[Candidate], run: list[Candidate], end: int, signed: bool) -> list[str]:
    """What the numbers that open no clause say against this run."""
    used = {one.start for one in run}
    unused = [one for one in found if one.start not in used]
    doubts = []
    in_front = [one for one in unused if one.start < run[0].start]
    # The last number of the contents reaches up to clause 1, over the opening words of the lease. Only its line counts.
    if any(one.size >= 100 for one in in_front[:-1]) or any(one.line >= 100 for one in in_front[-1:]):
        doubts.append("numbered text stands in front of the first clause")
    behind = [one for one in unused if one.start >= end]
    if not signed and any(_follows(one.parts, run[-1].parts) for one in behind):
        doubts.append(f"the lease may go on behind clause {run[-1].number}")

    if any(len({one.style for one in run if len(one.parts) == level}) > 1 for level in (1, 2, 3)):
        doubts.append("the clauses are numbered in two ways")
    for one, after in zip(run, run[1:], strict=False):
        if _skipped(one.parts, after.parts):
            doubts.append(f"a number is missing between {one.number} and {after.number}")
    chosen = {one.parts: one for one in run}
    titles = {one.start for one, part in zip(run, run[1:], strict=False) if one.parts[0] == part.parts[0]}
    for one, following in zip(run, [*run[1:], None], strict=True):
        until = following.start if following else end
        lists: list[int] = []
        items = letters = texts = 0
        again = False
        for other in unused:
            if not one.start < other.start < until:
                continue
            # "Section 9 of this Lease applies" is a cross reference, "Section 9 Repairs." is a heading.
            reference = other.named and other.weight == 2
            twin = chosen.get(other.parts)
            if twin and other.weight > twin.weight and not reference:
                doubts.append(f"another line in clause {one.number} looks more like the heading of {other.number}")
            if reference:
                continue
            if len(other.parts) > 1:
                if twin:
                    doubts.append(f"{other.number} stands twice")
                # Not a rent such as 3.50.
                if other.weight == 3 and other.parts[-1] <= 40 and other.parts > one.parts:
                    doubts.append(f"{other.number} opens no clause")
                continue
            number = other.parts[0]
            items += 1
            letters = max(letters, other.size)
            texts += other.size >= 100
            if following and other.parts == following.parts and other.size >= 100:
                doubts.append(f"{number} stands twice in a row")
            if number == 1:
                lists.append(1)
            elif any(last + 1 == number for last in lists):
                while lists[-1] + 1 != number:
                    lists.pop()
                lists[-1] = number
            else:
                doubts.append(f"{number} in clause {one.number} belongs to no list")
            # Clause 6 with six more texts in it, then 7: a list, or a summary in front and then the lease itself.
            if number == one.parts[0] and len(one.parts) == 1 and following and following.parts[0] > number:
                again = True
        if again and letters >= 100:
            doubts.append(f"the numbers in clause {one.number} start again and go on as the lease does")
        # Five points in clause 5 and then 6, no longer than a point: the next clause, or a sixth point.
        if following and lists and lists[-1] + 1 == following.parts[0] and following.start not in titles and following.size < 100:
            doubts.append(f"clause {following.number} may belong to the list in front of it")
        if texts > MOST_LONG_ITEMS:
            doubts.append(f"clause {one.number} holds {texts} numbered texts, perhaps the lease itself")
        if items > LONGEST_LIST:
            doubts.append(f"clause {one.number} holds {items} numbers, perhaps an exhibit")
    return list(dict.fromkeys(doubts))


def split(paragraphs: list[str]) -> Split:
    lease = "\n".join(paragraphs)
    found: list[Candidate] = []
    borders: list[tuple[int, bool]] = []
    signed: int | None = None
    front_signed: int | None = None
    start = 0
    for at, line in enumerate(paragraphs):
        following = paragraphs[at + 1] if at + 1 < len(paragraphs) else ""
        if match := NUMBER.match(line):
            value = match["named"] or match["plain"] or match["single"]
            # The title can stand in a cell or on a line of its own.
            heading = _heading(line[match.end() :] or ("" if NUMBER.match(following) else following))
            in_a_list = len(line) <= SHORT and NUMBER.match(following)
            weight = 1 if in_a_list else 3 if _looks_like_a_title(heading) else 2
            if found:
                found[-1] = replace(found[-1], size=start - found[-1].start)
            style = (match["word"] or (")" if ")" in match[0] else "")).lower()
            own = len(line) if line[match.end() :] else len(following)
            found.append(Candidate(start, _parts(value), value, heading, weight, len(borders), bool(match["word"]), len(lease) - start, own, style))
        elif BORDER.fullmatch(line) and not (at and re.fullmatch(NUMBER, paragraphs[at - 1])):
            signature = bool(re.match(r"in witness|executed|signature", line, re.IGNORECASE))
            borders.append((start, signature))
            signature = signature and not line.lower().startswith("signature")
            if signature and found and signed is None:
                signed = start
            # Signatures before the first number belong to a page in front, unless exhibits follow.
            if not found:
                if not signature and front_signed is not None:
                    signed = front_signed
                front_signed = start if signature else None
        elif PARTY.fullmatch(line) and any(SIGNS.fullmatch(later) for later in paragraphs[at + 1 : at + 5]):
            borders.append((start, True))
        start += len(line) + 1

    too_many = [f"only the first {MOST_NUMBERS} numbers were read"] if len(found) > MOST_NUMBERS else []
    found = found[:MOST_NUMBERS]
    begins = [
        at
        for at, one in enumerate(found)
        if one.parts[0] == 1
        and (signed is None or one.start < signed)
        and not (at and len(one.parts) > 1 and found[at - 1].parts[0] == 1)
    ][:20]
    if not begins:
        return Split([], ["no clause 1"] if found else ["no numbers"])

    def reading(begin: int) -> Reading:
        run = _best_run(_without_lists(found[begin:]))
        if len(run) > 1 and run[1].parts[0] == 1:
            # The title above 1.1 is the one right in front of it, not the one in the contents.
            nearest = found[found.index(run[1]) - 1]
            run[0] = nearest if nearest.parts == run[0].parts else run[0]
        end, by_signature, unsure = _end(borders, run[-1], found, lease)
        clauses = _clauses(run, end, lease)
        doubts = _doubts(found, run, end, by_signature)
        if any(signature and run[0].start < border < run[-1].start for border, signature in borders):
            doubts.append("signatures stand between the clauses")
        # "23 NOTICES" has no stop behind its number. Elsewhere its number is missed, but behind the last clause nothing else shows it.
        without_stop = re.compile(rf"{run[-1].parts[0] + 1}\s*[-–—]?\s*[\"“]?[A-Z]")
        odd = next((line for line in lease[run[0].start : end].split("\n") if TYPED.match(line) and not NUMBER.match(line)), None)
        odd = odd or next((line for line in lease[run[-1].start : end].split("\n") if without_stop.match(line)), None)
        if odd:
            doubts.append(f"a line may open a clause, but its number cannot be read: {odd[:30]}")
        return Reading(run, Split(clauses, too_many + doubts), unsure + _cut_off(found, run))

    first = _first_with_text(found, begins, reading)
    if first.split.doubts:
        # Another start may add up.
        for begin in begins:
            other = reading(begin)
            if not other.split.doubts and _has_text(other.split.clauses):
                first = other
                break
    return Split(first.split.clauses, first.split.doubts + first.at_the_end)


def _first_with_text(found: list[Candidate], begins: list[int], reading: Callable[[int], Reading]) -> Reading:
    """The contents, or a summary in front, are numbered too, but have no text behind their numbers.

    The first run that has is the lease, even when an exhibit behind it is longer.
    """
    best: tuple[int, Reading] = (0, Reading([], Split([], []), []))
    unsure = False
    for begin in begins:
        read = reading(begin)
        run, one = read.run, read.split
        # A numbered summary can run on into the lease, so its own part has to hold text as well.
        again = next((other.start for other in found[begin + 1 :] if other.parts == found[begin].parts), None)
        front = [clause for clause in one.clauses if again is None or clause.start < again]
        if _has_text(one.clauses):
            if _has_text(front):
                if not unsure or _has_text(one.clauses[:1]):
                    return read
            else:
                # Or the lease begins with short clauses. Then no better start follows.
                unsure = True
        best = max(best, (sum(other.weight for other in run), read), key=lambda pair: pair[0])
    return best[1]
