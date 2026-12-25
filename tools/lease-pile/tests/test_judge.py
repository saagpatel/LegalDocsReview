import re
import unittest
from dataclasses import replace

from lease_pile.clean import paragraphs
from lease_pile.judge import problem, shingles, similarity
from lease_pile.split import split
from tests import odd_papers
from tests.made_up import lease


def verdict(page: str) -> str | None:
    lines = paragraphs(page)
    return problem(lines, split(lines).clauses)


def retitled(title: str) -> str:
    return lease(1, "plain")[0].replace("OFFICE LEASE", title)


class Refusing(unittest.TestCase):
    def test_every_name_in_the_odd_papers(self) -> None:
        for name in odd_papers.GOOD:
            self.assertIsNone(verdict(retitled(name.replace("|", "</p><p>"))), name)
        for name in odd_papers.OTHER:
            page = retitled(name.replace("|", "</p><p>")).replace("This Lease is made", "This paper is made")
            self.assertIsNotNone(verdict(page), name)
        for words in odd_papers.FIRST_WORDS:
            self.assertIsNotNone(verdict(retitled("Exhibit 10.2").replace("This Lease is made", f"This {words} is made")), words)

    def test_the_odd_papers_and_pairs(self) -> None:
        marks, wrong = odd_papers.count(9, 200)
        self.assertEqual(wrong.total(), 0, wrong)
        self.assertEqual((marks["copy, counted twice"], marks["two leases, counted once"]), (0, 0))

    def test_each_reason(self) -> None:
        page = lease(1, "plain")[0]
        lines = paragraphs(page)
        clauses = split(lines).clauses
        for title, reason in (
            ("OFFICE SUBLEASE", "sublease"), ("FIRST AMENDMENT TO OFFICE LEASE", "amendment"), ("GUARANTY OF LEASE", "guaranty"),
            ("RULES AND REGULATIONS", "building rules"), ("SUMMARY OF LEASE", "a summary"), ("WAREHOUSE LEASE", "something else"), ("SCHEDULE OF LEASES", "not one that is known"),
        ):  # fmt: skip
            self.assertIn(reason, verdict(retitled(title)) or "", title)
        self.assertIn("short", problem(lines[:40], clauses) or "")
        self.assertIn("fewer than 15", problem(lines, clauses[:14]) or "")
        self.assertIsNone(problem(lines, clauses[:15]))
        for size, fine in ((99, False), (100, True)):
            self.assertEqual(problem(lines, [replace(clause, text="y" * size) for clause in clauses]) is None, fine)
        self.assertIn("tenant", verdict(re.sub("tenant", "renter", page, flags=re.IGNORECASE)) or "")
        self.assertIsNone(verdict(re.sub("tenant", "Lessee", page, flags=re.IGNORECASE)))
        self.assertIn("neither the title", verdict(retitled("OFFICE PAPER").replace("This Lease is", "This paper is")) or "")

    def test_the_office_has_to_be_the_space_itself(self) -> None:
        bare = retitled("LEASE").replace("the office space", "the space").replace("general office work", "the Permitted Use")
        for line, fine in (
            ("Permitted Use: General office use", True), ("Paid at the office of Landlord", False), ("A company with its principal office in town", False),
            ("With offices at 1 Main Street", False), ("An executive office in town", False),
        ):  # fmt: skip
            front = bare.replace("<p><b>TABLE OF CONTENTS", f"<p>{line}</p><p><b>TABLE OF CONTENTS")
            self.assertEqual(verdict(front) is None, fine, line)

    def test_similarity_is_the_share_of_the_shorter_text(self) -> None:
        text = " ".join(f"word{i}" for i in range(104))
        half = " ".join(f"word{i}" for i in range(54))
        self.assertEqual(similarity(shingles(text), shingles(half.upper())), 1.0)
        other = half + " " + " ".join(f"other{i}" for i in range(50))
        self.assertAlmostEqual(similarity(shingles(text), shingles(other)), 0.5, places=1)
        self.assertEqual(similarity(shingles(text), set()), 0.0)


if __name__ == "__main__":
    unittest.main()
