"""One SQLite file with every candidate: kept, set apart for its doubts, or refused, and why.

Only a kept lease is counted. A lease whose clauses do not add up is stored with its clauses and
its doubts, so that somebody can look at it, but no count sees it.
"""

import re
import sqlite3
from pathlib import Path
from urllib.parse import urlsplit

from .clean import paragraphs
from .judge import SAME_LEASE, mixed, problem, shingles, similarity, title
from .split import split

SCHEMA = """
CREATE TABLE IF NOT EXISTS leases (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('kept', 'doubtful', 'refused')),
    reason TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS clauses (
    id INTEGER PRIMARY KEY,
    lease INTEGER NOT NULL REFERENCES leases(id),
    number TEXT NOT NULL,
    heading TEXT NOT NULL,
    article TEXT NOT NULL,
    start INTEGER NOT NULL,
    text TEXT NOT NULL,
    UNIQUE (lease, number)
);
CREATE TABLE IF NOT EXISTS doubts (lease INTEGER NOT NULL REFERENCES leases(id), doubt TEXT NOT NULL);
"""
KEPT, DROPPED = "kept by hand", "dropped by hand"
FILINGS = "https://www.sec.gov/Archives/"


def made_up(url: str) -> bool:
    """Whether a link belongs to a made-up lease. Names that end in .test can never be a real site.

    Every other link has to be a filing, so nothing can pass for one that is not.
    """
    if ".." in url:
        raise ValueError(f"not the link of a filing: {url}")
    if re.fullmatch(re.escape(FILINGS) + r"[\w./-]+", url, re.ASCII):
        return False
    parts = urlsplit(url)
    if parts.scheme == "https" and (parts.hostname or "").endswith(".test") and re.fullmatch(r"[\w:./-]+", url, re.ASCII):
        return True
    raise ValueError(f"not the link of a filing: {url}")


class Pile:
    def __init__(self, path: Path | str) -> None:
        self.db = sqlite3.connect(path)
        self.db.executescript(SCHEMA)
        self._load()

    def _load(self) -> None:
        # A dropped lease stays in mind, so that no copy of it comes in.
        rows = self.db.execute("SELECT id, status, text FROM leases WHERE status != 'refused' OR reason = ? ORDER BY id", (DROPPED,))
        self._seen = {lease: (status, shingles(text)) for lease, status, text in rows}

    def has(self, url: str) -> bool:
        return self.db.execute("SELECT 1 FROM leases WHERE url = ?", (url,)).fetchone() is not None

    def add(self, url: str, html: str) -> tuple[str, str]:
        """Stores one candidate. Returns what became of it (kept, doubtful or refused) and why."""
        first = self.db.execute("SELECT url FROM leases LIMIT 1").fetchone()
        if made_up(url) != (made_up(first[0]) if first else made_up(url)):
            raise ValueError("made-up leases and real ones do not go into one pile")
        try:
            lines = paragraphs(html)
        except (ValueError, AssertionError) as error:
            # The parser of Python itself gives up on some broken pages with an AssertionError.
            with self.db:
                self._put(url, "", "", "refused", f"the page cannot be read: {error}")
            return "refused", f"the page cannot be read: {error}"
        text = "\n".join(lines)
        found = split(lines)
        marks = shingles(text)
        reason = problem(lines, found.clauses)
        other_space = mixed(lines, found.clauses)
        doubts = [*found.doubts, *([other_space] if other_space else [])]
        status = "refused" if reason else "doubtful" if doubts else "kept"
        for lease, (other, theirs) in self._seen.items():
            # A lease that adds up is not given up for a copy of it that does not.
            if status == "refused" or (status == "kept" and other == "doubtful"):
                continue
            if similarity(marks, theirs) > SAME_LEASE:
                status, reason = "refused", f"nearly the same as lease {lease}"
        if status == "doubtful":
            reason = "its clauses do not add up" if found.doubts else "it may be more or something else than an office"
        with self.db:
            lease = self._put(url, " ".join(title(lines)), text, status, reason or "")
            if status != "refused":
                self._seen[lease] = (status, marks)
                self.db.executemany(
                    "INSERT INTO clauses (lease, number, heading, article, start, text) VALUES (?, ?, ?, ?, ?, ?)",
                    [(lease, c.number, c.heading, c.article, c.start, c.text) for c in found.clauses],
                )
            self.db.executemany("INSERT INTO doubts VALUES (?, ?)", [(lease, doubt) for doubt in doubts])
        return status, reason or ""

    def _put(self, url: str, name: str, text: str, status: str, reason: str) -> int:
        row = self.db.execute(
            "INSERT INTO leases (url, title, text, status, reason) VALUES (?, ?, ?, ?, ?) RETURNING id", (url, name[:200], text, status, reason)
        )
        return int(row.fetchone()[0])

    def decide(self, lines: list[str]) -> list[str]:
        """Lets a person overrule the judge: "keep" or "drop", a tab, and a link. Returns what could not be done."""
        wanted: dict[str, str] = {}
        for at, line in enumerate(lines, 1):
            word, _, url = (part.strip() for part in line.partition("\t"))
            if line.strip() and (word not in {"keep", "drop"} or wanted.setdefault(url, word) != word):
                raise ValueError(f"line {at} of decisions.tsv is not keep or drop, a tab and a link, or says the opposite of another line")
        undone = []
        with self.db:
            for url, word in wanted.items():
                row = self.db.execute("SELECT status, reason FROM leases WHERE url = ?", (url,)).fetchone()
                if row is None or (row[0] == "refused" and row[1] != DROPPED):
                    undone.append(f"cannot {word} {url}: {'it is not in the pile' if row is None else row[1]}")
                    continue
                status, reason = ("kept", KEPT) if word == "keep" else ("refused", DROPPED)
                self.db.execute("UPDATE leases SET status = ?, reason = ? WHERE url = ?", (status, reason, url))
            kept = [(lease, shingles(text)) for lease, text in self.db.execute("SELECT id, text FROM leases WHERE status = 'kept'")]
            by_hand = {lease for (lease,) in self.db.execute("SELECT id FROM leases WHERE reason = ?", (KEPT,))}
            for lease, marks in kept:
                for other, theirs in kept:
                    if lease in by_hand and lease != other and similarity(marks, theirs) > SAME_LEASE:
                        raise ValueError(f"decisions.tsv keeps lease {lease}, but it is nearly the same as lease {other}, which counts already")
        self._load()
        return undone

    def left_out(self) -> dict[str, int]:
        """The office leases that do not count, by the reason. Papers that are no office lease are not among them."""
        copies = self.db.execute("SELECT count(*) FROM leases WHERE reason LIKE 'nearly the same%'").fetchone()[0]
        return {"set apart because something did not add up": self.count("doubtful"), DROPPED: self.by_hand()[DROPPED], "nearly the same as another": copies}

    def by_hand(self) -> dict[str, int]:
        """How many leases a person has kept and dropped, now or in an earlier run."""
        return {reason: self.db.execute("SELECT count(*) FROM leases WHERE reason = ?", (reason,)).fetchone()[0] for reason in (KEPT, DROPPED)}

    def count(self, status: str) -> int:
        return int(self.db.execute("SELECT count(*) FROM leases WHERE status = ?", (status,)).fetchone()[0])

    def failed(self, want: int, most: int) -> bool:
        """Whether the first `most` candidates gave too few clean leases. More candidates afterwards do not change that."""
        first = [status for (status,) in self.db.execute("SELECT status FROM leases ORDER BY id LIMIT ?", (most,))]
        return len(first) == most and first.count("kept") < want

    def reasons(self) -> list[tuple[str, int]]:
        """Why the others are not counted, most frequent first."""
        return self.db.execute(
            "SELECT CASE WHEN reason LIKE 'nearly the same%' THEN 'nearly the same as another lease' ELSE reason END AS why,"
            " count(*) FROM leases WHERE status != 'kept' GROUP BY why ORDER BY count(*) DESC, why"
        ).fetchall()
