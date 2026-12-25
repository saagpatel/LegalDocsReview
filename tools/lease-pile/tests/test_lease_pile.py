import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from lease_pile import fetch
from lease_pile.clean import paragraphs, problem, shingles, similarity
from lease_pile.split import split
from lease_pile.store import Pile
from tests.made_up import lease

STYLES = ("plain", "article", "table")


class Cleaning(unittest.TestCase):
    def test_words_survive_and_page_furniture_goes(self) -> None:
        for style in STYLES:
            page, truth = lease(3, style)
            lines = paragraphs(page)
            text = "\n".join(lines)
            self.assertNotIn("\u00a0", text)
            self.assertNotIn("margin:0", text)
            self.assertNotRegex(text, r"(?m)^- \d+ -$")
            self.assertNotIn("Sample Tower 3 Office Lease", lines)
            for _, heading in truth:
                self.assertIn(heading.lower(), text.lower())

    def test_a_line_typed_over_two_rows_stays_one_paragraph(self) -> None:
        self.assertEqual(paragraphs("<p>Tenant shall\npay <b>rent</b>.</p><p>7</p>"), ["Tenant shall pay rent."])

    def test_each_reason_to_refuse(self) -> None:
        text = "\n".join(paragraphs(lease(1, "plain")[0]))
        self.assertIsNone(problem(text, 22))
        self.assertIn("short", problem(text[:9000], 22) or "")
        self.assertIn("amendment", problem("First amendment to office lease. " + text, 22) or "")
        self.assertIn("office", problem(text.replace("office", "shop").replace("OFFICE", "SHOP").replace("Office", "Shop"), 22) or "")
        self.assertIn("tenant", problem(text.replace("Tenant", "Renter").replace("tenant", "renter"), 22) or "")
        self.assertIn("clauses", problem(text, 14) or "")


class Splitting(unittest.TestCase):
    def test_every_boundary_in_thirty_leases(self) -> None:
        right = found = wanted = 0
        for seed in range(30):
            page, truth = lease(seed, STYLES[seed % 3])
            lines = paragraphs(page)
            clauses = split(lines)
            got = [(c.number, c.heading.lower()) for c in clauses]
            expected = [(number, heading.lower()) for number, heading in truth]
            right += sum(1 for pair in got if pair in expected)
            found += len(got)
            wanted += len(expected)
        self.assertEqual((right, found), (wanted, wanted))

    def test_the_text_of_a_clause_is_the_text_of_the_lease(self) -> None:
        lines = paragraphs(lease(8, "article")[0])
        whole = "\n".join(lines)
        for clause in split(lines):
            self.assertEqual(whole[clause.start : clause.end], clause.text)

    def test_lists_cross_references_and_contents_open_nothing(self) -> None:
        long = "Tenant shall keep the interior in good order and mend whatever it breaks at its own cost."
        lines = [
            "1. Use . . . . . . 3", "2. Repairs 9",
            f"1. Use. {long}", "1. first item of a list inside the clause", "2. second item, still inside the clause,",
            f"Section 14 of this Lease applies. {long}", f"2. Repairs. {long}", f"ARTICLE IV. Entry. {long}",
        ]  # fmt: skip
        got = [(c.number, c.heading) for c in split(lines)]
        self.assertEqual(got[0], ("1", "Use"))
        self.assertEqual(got[-1], ("4", "Entry"))
        self.assertIn(("2", "Repairs"), got)


class Storing(unittest.TestCase):
    def test_copies_count_once_and_reasons_are_kept(self) -> None:
        pile = Pile(":memory:")
        page, truth = lease(1, "plain")
        self.assertIsNone(pile.add("https://example.test/1", "Lease", page))
        copy = page.replace("Sample Co. 1", "Another Co.").replace("sixty months", "seventy months")
        self.assertIn("nearly the same as lease 1", pile.add("https://example.test/2", "Lease", copy) or "")
        self.assertIsNone(pile.add("https://example.test/3", "Lease", lease(2, "table")[0]))
        self.assertIsNotNone(pile.add("https://example.test/4", "Letter", "<p>Dear Tenant</p>"))
        self.assertEqual(pile.counts(), (2, 4))
        clauses = pile.db.execute("SELECT count(*) FROM clauses WHERE lease = 1").fetchone()[0]
        self.assertEqual(clauses, len(truth))

    def test_copies_are_still_known_after_reopening(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "pile.sqlite"
            page, _ = lease(1, "plain")
            first = Pile(path)
            first.add("https://example.test/1", "Lease", page)
            first.db.close()
            again = Pile(path)
            self.assertIn("nearly the same", again.add("https://example.test/2", "Lease", page) or "")
            again.db.close()

    def test_similarity_bounds(self) -> None:
        text = " ".join(f"word{i}" for i in range(50))
        self.assertEqual(similarity(shingles(text), shingles(text.upper())), 1.0)
        self.assertEqual(similarity(shingles(text), set()), 0.0)


class Fetching(unittest.TestCase):
    def test_nothing_is_fetched_without_a_contact(self) -> None:
        with mock.patch.dict("os.environ", {}, clear=True), mock.patch("urllib.request.urlopen") as opened:
            for contact in (None, "", "nobody", "two words@example.test\n"):
                with self.assertRaises(fetch.Refused):
                    fetch.Fetcher(Path("unused"), contact)
        opened.assert_not_called()

    def test_it_names_itself_waits_its_turn_and_asks_once_for_each_page(self) -> None:
        with tempfile.TemporaryDirectory() as folder, mock.patch("urllib.request.urlopen") as opened, \
                mock.patch("time.sleep") as slept:  # fmt: skip
            opened.return_value.__enter__.return_value.read.return_value = b"page"
            fetcher = fetch.Fetcher(Path(folder), "someone@example.test")
            for url in ("https://example.test/a", "https://example.test/b", "https://example.test/a"):
                self.assertEqual(fetcher.get(url), b"page")
            self.assertEqual(opened.call_count, 2)
            request = opened.call_args_list[0].args[0]
            self.assertEqual(request.get_header("User-agent"), "lease-pile/0.1 (someone@example.test)")
            self.assertGreater(slept.call_args_list[1].args[0], 0.4)

    def test_a_refusal_stops_the_run_and_is_not_kept(self) -> None:
        from urllib.error import HTTPError

        with tempfile.TemporaryDirectory() as folder, mock.patch("urllib.request.urlopen") as opened:
            opened.side_effect = HTTPError("https://example.test", 429, "slow down", None, None)  # type: ignore[arg-type]
            with self.assertRaises(fetch.Refused):
                fetch.Fetcher(Path(folder), "someone@example.test").get("https://example.test/a")
            self.assertEqual(list(Path(folder).iterdir()), [])

    def test_search_results_become_links_or_a_clear_error(self) -> None:
        def hit(name: str, kind: str) -> dict:
            source = {"file_type": kind, "ciks": ["0000012345"], "file_description": "OFFICE LEASE"}
            return {"_id": f"0001234567-20-000123:{name}", "_source": source}

        rows = [hit("a.htm", "EX-10.2"), hit("b.pdf", "EX-10.3"), hit("c.htm", "EX-99"), hit("../d.htm", "EX-10")]
        links = fetch.exhibits(json.dumps({"hits": {"hits": rows}}).encode())
        self.assertEqual(links, [(f"{fetch.ARCHIVE}/12345/000123456720000123/a.htm", "OFFICE LEASE")])
        for changed in (b"<html>", b"{}", json.dumps({"hits": {"hits": [{"_id": "x"}]}}).encode()):
            with self.assertRaises(ValueError):
                fetch.exhibits(changed)


if __name__ == "__main__":
    unittest.main()
