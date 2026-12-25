import re
import unittest
from dataclasses import replace

from lease_pile.clean import paragraphs
from lease_pile.judge import SAME_LEASE, mixed, problem, shingles, similarity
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
        self.assertEqual((wrong.total(), marks["office lease kept"]), (0, 100), wrong)
        for kind, scores in odd_papers.alike(9, 60).items():
            changed, percent = kind.startswith("same lease"), int(kind.split(", ")[1].split()[0])
            if (changed and percent <= 3) or (not changed and percent == 90):
                self.assertGreater(min(scores), SAME_LEASE, kind)
            elif percent != 5 and (changed or percent <= 70):
                self.assertLess(max(scores), SAME_LEASE, kind)

    def test_what_is_let_decides_and_not_the_name(self) -> None:
        plain = retitled("LEASE AGREEMENT")
        for old, new, reason in (
            ("the office space", "a warehouse", "warehouse"), ("the office space", "twelve acres", "acres"), ("general office work", "retail sales and office work", "retail"),
            ("general office work", "a clinic with an office", ""), ("the office space", "the office suite and equipment", "equipment"),
        ):  # fmt: skip
            lines = paragraphs(plain.replace(old, new))
            self.assertIn(reason, mixed(lines, split(lines).clauses) or "", new)
        for name in ("LEASE AGREEMENT", "LEASE OF OFFICE SPACE"):
            lines = paragraphs(plain.replace("LEASE AGREEMENT", name).replace("the office space", "a clinic").replace("general office work", "a clinic with an office"))
            self.assertIn("in passing", mixed(lines, split(lines).clauses) or "", name)
        lines = paragraphs(plain)
        self.assertIsNone(mixed(lines, split(lines).clauses))
        for old, new in (("as Landlord", "as Sublandlord"), ("as Tenant.", "as Subtenant."), ("Landlord leases to Tenant the office", "Sublessor leases the office"), ("leases to Tenant", "licenses to Tenant")):
            self.assertIn("names of its parties", verdict(plain.replace(old, new)) or "", new)
        for old, new in (
            ("Term</u></b>.", "Surrender of Premises</u></b>. Tenant shall remove every subtenant."), ("as Tenant.</p>", "as Tenant.</p><p>Half the profit from any subtenant.</p>"),
            ("Term</u></b>.", "Condition of Premises</u></b>. Tenant, its employees and any subtenant or licensee take care."),
            ("Term</u></b>.", "Subletting of the Premises</u></b>. Tenant shares the rent it gets from a subtenant."),
        ):  # fmt: skip
            self.assertIn(old, plain)
            self.assertIsNone(verdict(plain.replace(old, new)), new)
        hotel = paragraphs(plain.replace("the office space", "a hotel").replace("general office work", "a hotel with administrative offices"))
        self.assertIn("in passing", mixed(hotel, split(hotel).clauses) or "")
        self.assertIn("something else", verdict(retitled("OFFICE EQUIPMENT LEASE")) or "")
        self.assertIsNone(verdict(retitled("OFFICE AND WAREHOUSE LEASE")), "set apart by its title, not refused")
        lines = paragraphs(retitled("OFFICE AND WAREHOUSE LEASE"))
        self.assertIn("warehouse", mixed(lines, split(lines).clauses) or "")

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
        text = "\n".join(lines)
        for size, fine in ((14_999, False), (15_000, True)):
            short = [*lines[:3], ("Tenant pays. " * 2000)[: size - len("\n".join(lines[:3])) - 1]]
            self.assertEqual("short" not in (problem(short, clauses) or ""), fine)
        for tenants, fine in ((39, False), (40, True)):
            bare = re.sub("tenant", "renter", text, flags=re.IGNORECASE)
            self.assertEqual(problem([*bare.split("\n"), "tenant " * tenants], clauses) is None, fine)
        for size, fine in ((99, False), (100, True)):
            self.assertEqual(problem(lines, [replace(clause, text="y" * size) for clause in clauses]) is None, fine)
        self.assertIn("tenant", verdict(re.sub("tenant", "renter", page, flags=re.IGNORECASE)) or "")
        self.assertIsNone(verdict(re.sub("tenant", "Lessee", page, flags=re.IGNORECASE)))
        self.assertIn("neither the title", verdict(retitled("OFFICE PAPER").replace("This Lease is", "This paper is")) or "")

    def test_the_office_has_to_be_the_space_itself(self) -> None:
        bare = retitled("LEASE").replace("the office space", "the space").replace("general office work", "the Permitted Use")
        for line, fine in (
            ("Permitted Use: General office use", True), ("Paid at the office of Landlord", False), ("A company with its principal office in town", False),
            ("With offices at 1 Main Street", False), ("Paid at its offices", False), ("An executive office in town", False),
        ):  # fmt: skip
            front = bare.replace("<p><b>TABLE OF CONTENTS", f"<p>{line}</p><p><b>TABLE OF CONTENTS")
            self.assertEqual(verdict(front) is None, fine, line)

    def test_similarity_is_the_share_of_the_shorter_text(self) -> None:
        self.assertEqual([similarity({1, 2}, {1, 2, 3, 4}), similarity({1, 2}, {2, 3, 4}), similarity({1}, set())], [1.0, 0.5, 0.0])
        self.assertEqual(shingles("One two, three four FIVE."), shingles("one two three four five"))
