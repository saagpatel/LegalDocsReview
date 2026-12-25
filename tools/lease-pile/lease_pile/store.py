"""One SQLite file holding every candidate, kept or not, and why."""

import sqlite3
from pathlib import Path

from .clean import paragraphs, problem, shingles, similarity
from .split import split

SCHEMA = """
CREATE TABLE IF NOT EXISTS leases (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    refused TEXT
);
CREATE TABLE IF NOT EXISTS clauses (
    id INTEGER PRIMARY KEY,
    lease INTEGER NOT NULL REFERENCES leases(id),
    number TEXT NOT NULL,
    heading TEXT NOT NULL,
    start INTEGER NOT NULL,
    text TEXT NOT NULL
);
"""
SAME_LEASE = 0.8


class Pile:
    def __init__(self, path: Path | str) -> None:
        self.db = sqlite3.connect(path)
        self.db.executescript(SCHEMA)
        self._seen = {
            lease: shingles(text)
            for lease, text in self.db.execute("SELECT id, text FROM leases WHERE refused IS NULL")
        }

    def has(self, url: str) -> bool:
        return self.db.execute("SELECT 1 FROM leases WHERE url = ?", (url,)).fetchone() is not None

    def add(self, url: str, title: str, html: str) -> str | None:
        """Stores one candidate. Returns why it was refused, or None if kept."""
        lines = paragraphs(html)
        text = "\n".join(lines)
        clauses = split(lines)
        marks = shingles(text)
        refused = problem(text, len(clauses))
        if refused is None:
            for lease, other in self._seen.items():
                if similarity(marks, other) > SAME_LEASE:
                    refused = f"nearly the same as lease {lease}"
                    break
        with self.db:
            row = self.db.execute(
                "INSERT INTO leases (url, title, text, refused) VALUES (?, ?, ?, ?)",
                (url, title, text, refused),
            )
            if refused is None:
                assert row.lastrowid is not None
                self._seen[row.lastrowid] = marks
                self.db.executemany(
                    "INSERT INTO clauses (lease, number, heading, start, text) VALUES (?, ?, ?, ?, ?)",
                    [(row.lastrowid, c.number, c.heading, c.start, c.text) for c in clauses],
                )
        return refused

    def counts(self) -> tuple[int, int]:
        """Clean leases, and candidates looked at."""
        return self.db.execute("SELECT count(*) FILTER (WHERE refused IS NULL), count(*) FROM leases").fetchone()
