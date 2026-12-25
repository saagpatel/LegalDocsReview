import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from lease_pile import __main__ as tool
from lease_pile.store import Pile, made_up
from tests.made_up import lease

LINK = "https://example.test/{}.htm"


def doubtful(seed: int) -> str:
    """A lease in which clause 9 stands twice."""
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
            for name, status in (("a", "kept"), ("b", "refused")):
                pile = Pile(Path(folder) / "pile.sqlite")
                self.assertEqual(pile.add(LINK.format(name), lease(1, "plain")[0])[0], status)
                pile.db.close()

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
            "https://www.sec.gov/Archives/a.htm?x=\"", "https://example.test/a b", "https://test/a", "",
        ):  # fmt: skip
            with self.assertRaises(ValueError, msg=url):
                made_up(url)
        self.add("a", lease(1, "plain")[0])
        with self.assertRaisesRegex(ValueError, "one pile"):
            self.pile.add("https://www.sec.gov/Archives/a.htm", lease(2, "plain")[0])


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
        self.assertIn("STOP: 5 candidates gave fewer than 2", self.said)
        self.assertNotIn(LINK.format("a"), self.said, "nothing is looked at twice")
        self.assertEqual(self.run_on({"f": lease(3, "table")[0]}, want=2, most=5), 0)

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


if __name__ == "__main__":
    unittest.main()
