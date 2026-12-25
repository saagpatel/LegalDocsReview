import contextlib
import io
import json
import re
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from lease_pile import __main__ as tool
from lease_pile.store import Pile, made_up
from tests.made_up import lease

LINK = "https://example.test/{}.htm"


def doubtful(seed: int) -> str:
    """A lease whose numbers jump from 9 to 12 and back."""
    page = lease(seed, "plain")[0]
    at = page.index("<p><b>10.</b>")
    return page[:at] + "<p>12. Added Term. " + "Tenant shall keep to the added term at its own cost. " * 4 + "</p>" + page[at:]


class Storing(unittest.TestCase):
    def setUp(self) -> None:
        self.pile = Pile(":memory:")

    def add(self, name: str, page: str) -> tuple[str, str]:
        return self.pile.add(LINK.format(name), page)

    def test_the_text_the_clauses_and_the_link_are_kept(self) -> None:
        page, truth = lease(1, "article")
        self.assertEqual(self.add("a", page), ("kept", ""))
        url, text = self.pile.db.execute("SELECT url, text FROM leases").fetchone()
        rows = self.pile.db.execute("SELECT number, heading, start, text FROM clauses ORDER BY start").fetchall()
        self.assertEqual((url, [row[:2] for row in rows]), (LINK.format("a"), truth))
        self.assertTrue(all(text[start : start + len(clause)] == clause for _, _, start, clause in rows))

    def test_a_lease_with_doubts_is_set_apart_and_not_counted(self) -> None:
        self.assertEqual(self.add("a", doubtful(1)), ("doubtful", "its clauses do not add up"))
        self.assertEqual((self.pile.count("kept"), self.pile.count("doubtful")), (0, 1))
        self.assertTrue(self.pile.db.execute("SELECT doubt FROM doubts WHERE lease = 1").fetchall())
        self.assertGreater(self.pile.db.execute("SELECT count(*) FROM clauses").fetchone()[0], 15)
        self.assertEqual(self.pile.reasons(), [("its clauses do not add up", 1)])

    def test_the_judge_finds_the_use_below_a_title_that_reads_like_a_sentence(self) -> None:
        page = lease(1, "plain")[0].replace("OFFICE LEASE", "LEASE AGREEMENT").replace("Premises</u>", "Grant</u>").replace(". Premises . ", ". Grant . ")
        page = page.replace("the office space shown", "the space shown")
        before, clause, after = re.split(r"<p><b>(\d+)\.</b>&#160;<b><u>Use</u></b>\. [^\n]*", page)
        titles = ("Use of the Premises", "Use of the premises by tenant.", "How Tenant May Use the Premises", "Tenant shall use the Premises with care.")
        for at, title in enumerate(titles):
            for use, status, reason in (("for general office use", "kept", ""), ("for office use and as a warehouse", "doubtful", "it may be more or something else than an office")):
                parts = f"<p>{clause}. {title}</p><p>{clause}.1 Purpose. Tenant shall use the space {use}.</p><p>{clause}.2 Care. Tenant shall keep it clean at all times.</p>"
                with self.subTest(title=title, use=use):
                    self.assertEqual(Pile(":memory:").add(LINK.format(at), before + parts + after), (status, reason))

    def test_a_copy_counts_once(self) -> None:
        page = lease(1, "plain")[0]
        copy = page.replace("Sample Co. 1", "Another Co.").replace("sixty months", "seventy months")
        self.assertEqual(self.add("doubt", doubtful(1))[0], "doubtful")
        self.assertEqual(self.add("a", page)[0], "kept", "a copy with doubts does not push out the lease that adds up")
        self.assertEqual(self.add("b", copy), ("refused", "nearly the same as lease 2"))
        self.assertEqual(self.add("doubt2", doubtful(1).replace("Sample", "Another"))[0], "refused")
        self.assertEqual(self.add("c", lease(2, "table")[0])[0], "kept")
        self.assertEqual(self.pile.reasons(), [("nearly the same as another lease", 2), ("its clauses do not add up", 1)])

    def test_four_fifths_is_the_limit(self) -> None:
        self.add("a", lease(1, "plain")[0])
        for name, score, status in (("b", 0.8, "kept"), ("c", 0.81, "refused")):
            with mock.patch("lease_pile.store.similarity", return_value=score):
                self.assertEqual(self.add(name, lease(2, "table")[0])[0], status)

    def test_copies_are_still_known_after_reopening(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            pages = (("a", lease(1, "plain")[0], "kept"), ("b", lease(1, "plain")[0], "refused"), ("c", doubtful(2), "doubtful"), ("d", doubtful(2), "refused"))
            for name, page, status in pages:
                pile = Pile(Path(folder) / "pile.sqlite")
                self.assertEqual(pile.add(LINK.format(name), page)[0], status)
                pile.db.close()

    def test_a_lease_is_stored_whole_or_not_at_all(self) -> None:
        self.pile.db.execute("CREATE TRIGGER broken BEFORE INSERT ON clauses WHEN NEW.number = '9' BEGIN SELECT RAISE(ABORT, 'full'); END")
        with self.assertRaises(sqlite3.Error):
            self.add("a", lease(1, "plain")[0])
        self.assertEqual([self.pile.db.execute(f"SELECT count(*) FROM {table}").fetchone()[0] for table in ("leases", "clauses")], [0, 0])

    def test_space_for_something_else_is_set_apart(self) -> None:
        page = lease(1, "plain")[0].replace("general office work", "general office work and retail sales")
        self.assertEqual(self.add("a", page), ("doubtful", "it may be more or something else than an office"))
        self.assertIn("retail", self.pile.db.execute("SELECT doubt FROM doubts").fetchone()[0])

    def test_a_page_that_cannot_be_read_is_refused_with_its_reason(self) -> None:
        for name, page in (("a", "<img src=scan.gif>"), ("b", "<p>Lease</p><![bad[x"), ("c", "<!-- <p>Lease")):
            status, reason = self.add(name, page)
            self.assertEqual(status, "refused", page)
            self.assertTrue(reason)
        with mock.patch("lease_pile.store.paragraphs", side_effect=AssertionError("unknown status keyword")):
            self.assertIn("cannot be read", self.add("d", "<p>Lease</p>")[1], "Python's own parser can give up like this")

    def test_only_filings_or_links_that_cannot_be_real(self) -> None:
        self.assertFalse(made_up("https://www.sec.gov/Archives/edgar/data/1/2/ex_10-1.htm"))
        self.assertTrue(made_up(LINK.format("a")))
        for url in (
            "https://www.sec.gov.example/Archives/a.htm", "http://www.sec.gov/Archives/a.htm", "https://example.com/a.htm", "javascript:alert(1)",
            "https://www.sec.gov/Archives/a.htm?x=\"", "https://example.test/a b", "https://test/a", "", "https://www.sec.gov/Archives/../a.htm",
        ):  # fmt: skip
            with self.assertRaises(ValueError, msg=url):
                made_up(url)
        self.add("a", lease(1, "plain")[0])
        with self.assertRaisesRegex(ValueError, "one pile"):
            self.pile.add("https://www.sec.gov/Archives/a.htm", lease(2, "plain")[0])


class Deciding(unittest.TestCase):
    def test_a_person_has_the_last_word(self) -> None:
        pile = Pile(":memory:")
        for name, page in (("a", lease(1, "plain")[0]), ("b", doubtful(2)), ("c", "<p>Dear Tenant</p>")):
            pile.add(LINK.format(name), page)
        pile.decide([f"drop\t{LINK.format('a')}", "", f"keep\t{LINK.format('b')}"])
        self.assertEqual([row[0] for row in pile.db.execute("SELECT status FROM leases ORDER BY id")], ["refused", "kept", "refused"])
        self.assertIn(("dropped by hand", 1), pile.reasons())
        self.assertTrue(pile.db.execute("SELECT 1 FROM doubts WHERE lease = 2").fetchone(), "its doubts stay on record")
        pile.decide([f"keep\t{LINK.format('a')}"])
        self.assertEqual(pile.count("kept"), 2, "and a person can change their mind")
        self.assertEqual(pile.by_hand(), {"kept by hand": 2, "dropped by hand": 0})
        undone = pile.decide([f"keep\t{LINK.format('c')}", f"drop\t{LINK.format('x')}"])
        self.assertEqual([line.split(": ")[1] for line in undone], ["too short to be a whole lease", "it is not in the pile"])
        for wrong in ([f"maybe\t{LINK.format('a')}"], [f"keep\t{LINK.format('a')}", f"drop\t{LINK.format('a')}"]):
            with self.assertRaises(ValueError, msg=wrong):
                pile.decide([f"drop\t{LINK.format('b')}", *wrong])
            self.assertEqual(pile.count("kept"), 2, "all lines are good, or none counts")

    def test_a_decision_lets_no_copy_in(self) -> None:
        pile = Pile(":memory:")
        self.assertEqual(pile.add(LINK.format("a"), doubtful(1))[0], "doubtful")
        self.assertEqual(pile.add(LINK.format("b"), lease(1, "plain")[0])[0], "kept")
        with self.assertRaisesRegex(ValueError, "nearly the same as lease 2"):
            pile.decide([f"keep\t{LINK.format('a')}"])
        self.assertEqual((pile.count("kept"), pile.count("doubtful")), (1, 1))
        pile.decide([f"drop\t{LINK.format('b')}", f"keep\t{LINK.format('a')}"])
        self.assertEqual(pile.count("kept"), 1)
        pile.decide([f"drop\t{LINK.format('a')}"])
        self.assertEqual(pile.add(LINK.format("c"), lease(1, "plain")[0])[0], "refused", "a copy of a dropped lease")


class Command(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def run_on(self, pages: dict[str, str | None], **limits: int) -> int:
        with (self.folder / "links.tsv").open("a", encoding="utf-8") as links:
            for name, page in pages.items():
                links.write(f"{name}\t{LINK.format(name)}\n")
                if page is not None:
                    (self.folder / name).write_text(page, encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()) as said:
            code = tool.store(self.folder, **limits)
        self.said = said.getvalue()
        return code

    def test_when_to_go_on_and_when_to_stop(self) -> None:
        pages = {"a": lease(1, "plain")[0], "b": lease(1, "plain")[0], "c": "<p>Dear Tenant</p>", "d": doubtful(2), "gone": None}
        self.assertEqual(self.run_on(pages, want=2, most=5), 1)
        for line in ("Of 4 candidates, 1 are clean leases. 1 are set apart", "1  nearly the same as another lease", "1 pages in links.tsv are missing", "Go on"):
            self.assertIn(line, self.said)
        self.assertEqual(self.run_on({"e": "<p>Dear Tenant</p>"}, want=2, most=5), 3)
        self.assertIn("STOP: the first 5 candidates gave fewer than 2", self.said)
        self.assertNotIn(LINK.format("a"), self.said, "nothing is looked at twice")
        self.assertEqual(self.run_on({"f": lease(3, "table")[0], "g": lease(4, "plain")[0]}, want=2, most=5), 3, "good ones afterwards change nothing")
        self.assertNotIn(LINK.format("f"), self.said)

    def test_one_long_list_is_judged_by_its_first_candidates(self) -> None:
        bad = {f"bad{n}": "<p>Dear Tenant</p>" for n in range(4)}
        self.assertEqual(self.run_on({**bad, "a": lease(1, "plain")[0], "b": lease(2, "plain")[0]}, want=2, most=5), 3)
        self.assertIn("look at the 0 that are set apart", self.said)
        self.assertEqual(self.run_on({}, want=1, most=5), 0, "one of the first five is enough here")

    def test_an_empty_page_is_looked_at_once_it_is_there(self) -> None:
        self.assertEqual(self.run_on({"a": " "}, want=1), 1)
        self.assertIn("1 pages in links.tsv are missing or empty", self.said)
        (self.folder / "a").write_text(lease(1, "plain")[0], encoding="utf-8")
        self.assertEqual(self.run_on({}, want=1), 0)

    def test_the_commands_read_the_decisions(self) -> None:
        self.assertEqual(self.run_on({"a": lease(1, "plain")[0]}, want=1), 0)
        (self.folder / "decisions.tsv").write_text(f"\ufeffdrop\t{LINK.format('a')}\n", encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()) as said:
            tool.tally(self.folder)
        self.assertIn("0 kept by hand, 1 dropped by hand\n0 leases count, 0 are set apart", said.getvalue())
        self.assertEqual(json.loads((self.folder / "rarity.json").read_text())["dropped by hand"], 1)
        (self.folder / "decisions.tsv").write_text("", encoding="utf-8")
        self.assertEqual(self.run_on({}, want=1), 1)
        self.assertIn("1 dropped by hand", self.said, "also when the file is empty by now")

    def test_a_new_pile_can_have_decisions_before_it_has_leases(self) -> None:
        (self.folder / "decisions.tsv").write_text(f"keep\t{LINK.format('a')}\ndrop\t{LINK.format('later')}\n", encoding="utf-8")
        self.assertEqual(self.run_on({"a": doubtful(1), "b": doubtful(2)}, want=1), 0)
        self.assertIn("cannot drop https://example.test/later.htm: it is not in the pile", self.said)
        self.assertIn("1 kept by hand, 0 dropped by hand", self.said)
        with contextlib.redirect_stdout(io.StringIO()) as said:
            tool.tally(self.folder)
        self.assertIn("1 leases count, 1 are set apart", said.getvalue())

    def test_the_list_is_checked_before_anything_is_stored(self) -> None:
        (self.folder / "a").write_text(lease(1, "plain")[0], encoding="utf-8")
        for second in ("b\thttps://example.com/b", "b\thttps://www.sec.gov/Archives/b.htm", "link\thttps://example.test/b"):
            with contextlib.suppress(FileExistsError):
                (self.folder / "link").symlink_to("/etc/hosts")
            (self.folder / "links.tsv").write_text(f"\ufeffa\t{LINK.format('a')}\n{second}\n", encoding="utf-8")
            with self.assertRaises(ValueError, msg=second):
                tool.store(self.folder)
            self.assertFalse((self.folder / "pile.sqlite").exists())
        (self.folder / "links.tsv").write_text(f"\ufeffa\t{LINK.format('a')}\n", encoding="utf-8")
        self.assertEqual(tool.listed(self.folder)[0][0].name, "a", "a byte order mark is no part of the name")

    def test_the_limits_of_the_command(self) -> None:
        self.assertEqual((tool.WANT, tool.MOST), (20, 200))
        with mock.patch("sys.argv", ["lease_pile", "store", str(self.folder)]), contextlib.redirect_stderr(io.StringIO()) as said:
            self.assertEqual(tool.main(), 2)
        self.assertIn("links.tsv", said.getvalue())

    def test_a_list_that_points_outside_the_folder_is_refused(self) -> None:
        for line in ("../a\thttps://example.test/a", "/etc/hosts\thttps://example.test/a", "a", "\thttps://example.test/a", "..\thttps://example.test/a"):
            (self.folder / "links.tsv").write_text(line, encoding="utf-8")
            with self.assertRaises(ValueError, msg=line):
                tool.listed(self.folder)
