import time
import unittest

from lease_pile.clean import decode, paragraphs
from tests.made_up import lease


class Cleaning(unittest.TestCase):
    def test_words_survive_and_page_furniture_goes(self) -> None:
        for style in ("plain", "article", "table"):
            page, truth = lease(3, style)
            lines = paragraphs(page)
            text = "\n".join(lines)
            self.assertNotIn("\u00a0", text)
            self.assertNotIn("margin:0", text)
            self.assertNotIn("EX-10.1", text)
            self.assertNotRegex(text, r"(?m)^- \d+ -$")
            self.assertNotIn("Sample Tower 3 Office Lease", lines)
            for _, heading in truth:
                self.assertIn(heading.lower(), text.lower())

    def test_lines_follow_the_page_and_not_the_typing(self) -> None:
        self.assertEqual(paragraphs("<p>Tenant shall\npay <b>rent</b>.</p><p>7</p>"), ["Tenant shall pay rent."])
        for cell in ("td", "th"):
            self.assertEqual(paragraphs(f"<table><tr><{cell}>1.</{cell}><{cell}>Use</{cell}></tr></table>"), ["1. Use"])

    def test_numbers_in_a_table_are_not_page_numbers(self) -> None:
        rent = "<table><tr><td><p>36</p></td><td><p>450</p></td></tr></table><p>12</p>"
        self.assertEqual(paragraphs(rent), ["36 450"])
        self.assertEqual(paragraphs("<table><tr><td>36</td></tr></table><p>12</p>"), ["36"])

    def test_a_table_row_is_one_line_unless_it_lays_out_paragraphs(self) -> None:
        contents = "<table><tr><td><p>1.1</p></td><td><p>Grant</p></td><td><p>3</p></td></tr><tr><td>1.2<td>Size<td>4</table>"
        self.assertEqual(paragraphs(contents), ["1.1 Grant 3", "1.2 Size 4"])
        layout = "<table><tr><td><p>1. Use.</p><p>2. Term.</p></td><td><p>Draft</p></td></tr></table>"
        self.assertEqual(paragraphs(layout), ["1. Use.", "2. Term.", "Draft"])
        nested = "<table><tr><td><table><tr><td>1.</td><td>Use</td></tr></table></td></tr></table><p>End</p>"
        self.assertEqual(paragraphs(nested), ["1. Use", "End"])

    def test_only_lines_at_a_page_break_can_be_furniture(self) -> None:
        clause = "<p>7. Reserved.</p><p>Intentionally omitted.</p><p>Tenant pays.</p><p>Tenant leaves.</p>"
        broken = "<p>Tower Lease</p><p>Confidential</p>{}<p>Tenant moves.</p><p>Landlord waits.</p>"
        for mark in ("<hr>", "<p>- 3 -</p>", '<p style="PAGE-BREAK-AFTER: always"></p>'):
            lines = paragraphs((clause + broken.format(mark)) * 5)
            self.assertEqual(lines.count("Intentionally omitted."), 5)
            self.assertNotIn("Tower Lease", lines)
            self.assertNotIn("Confidential", lines)
        self.assertEqual(paragraphs((clause + broken.format("<hr>")) * 3).count("Tower Lease"), 3, "three times is not often")
        long = "x" * 95
        self.assertEqual(paragraphs(f"<p>{long}</p><hr><p>a</p><p>b</p><p>c</p>" * 5).count(long), 5)

    def test_every_way_to_write_a_page_number(self) -> None:
        for number in ("12", "- 12 -", "Page 12", "Page 12 of 40", "A-3", "iv", "XII"):
            self.assertEqual(paragraphs(f"<p>Tenant pays.</p><p>{number}</p>"), ["Tenant pays."], number)
        self.assertEqual(paragraphs("<p>1200</p><p>Page one</p>"), ["1200", "Page one"])

    def test_only_a_real_break_makes_furniture(self) -> None:
        def left(style: str) -> int:
            page = f'<p>Tower Lease</p><p style="{style}">Heading</p><p>Tenant pays.</p><p>Tenant leaves.</p>'
            return paragraphs(page * 6).count("Tower Lease")

        for style in ("page-break-before:always", "break-after: page", "page-break-after:left", "page-break-before: right"):
            self.assertEqual(left(style), 0, style)
        for style in ("page-break-after: avoid", "page-break-inside: avoid", "margin: 0"):
            self.assertEqual(left(style), 6, style)

    def test_a_sentence_beside_a_page_number_is_not_furniture(self) -> None:
        self.assertEqual(paragraphs("<p>Reserved.</p><p>3</p><p>Tenant pays.</p><p>Tenant leaves.</p>" * 6).count("Reserved."), 6)
        self.assertEqual(paragraphs("<p>[Omitted]</p><p>3</p><p>Tenant pays.</p><p>Tenant leaves.</p>" * 6).count("[Omitted]"), 6)

    def test_typed_text_keeps_its_lines(self) -> None:
        self.assertEqual(paragraphs("<pre>1. Use\n   Offices.\r\n2. Term</pre><p>a\nb</p>"), ["1. Use", "Offices.", "2. Term", "a b"])

    def test_a_page_without_an_end_to_its_head_still_has_its_text(self) -> None:
        self.assertEqual(paragraphs("<html><head><title>x</title><body><p>OFFICE LEASE</p>"), ["OFFICE LEASE"])

    def test_old_files_are_read_with_their_own_letters(self) -> None:
        self.assertEqual(decode(b"1.\xa0Use \x93office\x94"), "1.\u00a0Use \u201coffice\u201d")
        self.assertEqual(decode("\ufeffcaf\u00e9".encode()), "caf\u00e9")


class NothingIsLost(unittest.TestCase):
    """A page may be cleaned too little, but never silently lose what the lease says."""

    def test_an_amount_in_a_table_beside_every_page_break(self) -> None:
        page = "<p>Rent for the year</p><table><tr><td>450</td></tr></table><hr><p>Tenant pays.</p>"
        self.assertEqual(paragraphs(page * 6).count("450"), 6)

    def test_a_break_after_an_element_comes_after_its_text(self) -> None:
        page = '<div style="page-break-after:always"><p>Rent</p><p>Tenant pays {n}.</p><p>Tenant stays {n}.</p></div><p>Tower Lease</p><p>Tenant moves.</p>'
        lines = paragraphs("".join(page.replace("{n}", f"part {n}") for n in range(5)))
        self.assertEqual((lines.count("Rent"), lines.count("Tower Lease")), (5, 0))

    def test_an_open_paragraph_ends_where_the_next_begins(self) -> None:
        page = '<p style="page-break-after:always">Tenant pays.<p>Tower Lease<p>Tenant moves.'
        self.assertNotIn("Tower Lease", paragraphs(page * 5))
        self.assertEqual(paragraphs("<p>One.<p>Two.<div>Three.</div>"), ["One.", "Two.", "Three."])
        items = '<ul><li style="page-break-after:always">Tenant pays.<li>Tower Lease<li>One.<li>Two.<li>Three.</ul>'
        self.assertNotIn("Tower Lease", paragraphs(items * 5))

    def test_a_line_at_a_few_of_many_breaks_is_no_furniture(self) -> None:
        pages = [f"<p>{'Rent' if n < 5 else f'Part {chr(65 + n)}'}</p><hr><p>Tenant pays.</p><p>Tenant stays.</p>" for n in range(20)]
        self.assertEqual(paragraphs("".join(pages)).count("Rent"), 5)

    def test_lines_around_a_single_break_are_no_furniture(self) -> None:
        around = "<p>Reserved</p><p>Reserved</p>"
        self.assertEqual(paragraphs(f"{around}<hr>{around}"), ["Reserved"] * 4)

    def test_containers_end_a_line(self) -> None:
        for tag in ("section", "article", "main", "header", "figcaption", "h6"):
            self.assertEqual(paragraphs(f"<{tag}>Tenant pays.</{tag}><{tag}>Landlord agrees.</{tag}>")[-1], "Landlord agrees.", tag)

    def test_the_numbers_of_a_list_are_part_of_the_text(self) -> None:
        for page, wanted in {
            '<ol start="4"><li>Pay rent</li><li>Pay tax</li></ol>': ["4. Pay rent", "5. Pay tax"],
            "<ol><li>One<li value=7>Seven<li>Eight</ol>": ["1. One", "7. Seven", "8. Eight"],
            '<ol type="a"><li>x</li></ol><ol type="A" start=27><li>y</li></ol>': ["a. x", "AA. y"],
            '<ol type="i" start=4><li>x</li></ol><ol type="I" start=9><li>y</li></ol>': ["iv. x", "IX. y"],
            "<ol><li><p>One</p><p>More</p><ol type=a><li>Inner</li></ol></li><li>Two</li></ol>": ["1. One", "More", "a. Inner", "2. Two"],
            "<ul><li>Dot</li></ul><ol style='list-style:none'><li>7.1 Own</li></ol>": ["Dot", "7.1 Own"],
            "<ol><li></li><li>Two</li></ol><p>After</p>": ["2. Two", "After"],
            "<ol><li>One</li><li></li></ol><p>After</p>": ["1. One", "After"],
        }.items():
            self.assertEqual(paragraphs(page), wanted, page)

    def test_what_follows_a_table_is_outside_it(self) -> None:
        self.assertEqual(paragraphs("<table><tr><td>Lease</td></tr></table>12<p>Tenant pays.</p>"), ["Lease", "Tenant pays."])

    def test_every_kind_of_line_end_counts_in_typed_text(self) -> None:
        for end in ("\r", "\n", "\r\n"):
            self.assertEqual(paragraphs(f"<pre>Term{end}Rent</pre><p>a{end}b</p>"), ["Term", "Rent", "a b"])

    def test_signs_nobody_sees_do_not_split_words(self) -> None:
        self.assertEqual(paragraphs("<p>Ten&shy;ant\u200b pays.</p>"), ["Tenant pays."])

    def test_a_stray_end_in_a_cell_does_not_end_the_table(self) -> None:
        page = "<div><table><tr><td>Rent</div></td><td>450</td></tr><tr><td>451</td></tr></table></div>"
        self.assertEqual(paragraphs(page), ["Rent 450", "451"])
        page = "<ol><li>Rent<table><tr><td><li>Year</td><td>450</td></tr></table></ol>"
        self.assertEqual(paragraphs(page), ["1. Rent", "2. Year 450"])

    def test_tables_and_lists_inside_each_other_keep_their_order(self) -> None:
        page = "<table><tr><td>1.<td><table><tr><td>a<td>b<tr><td>c</table><tr><td>2.<td>Use</table><ol><li>x<ul><li>y<li>z</ul><li>w</ol>"
        self.assertEqual(paragraphs(page), ["1.", "a b", "c", "2. Use", "1. x", "y", "z", "2. w"])

    def test_a_page_that_closes_nothing_takes_no_minutes(self) -> None:
        began = time.monotonic()
        paragraphs("<font><b><td>Tenant pays.<li>x" * 40_000)
        self.assertLess(time.monotonic() - began, 10)

    def test_a_stray_end_changes_nothing(self) -> None:
        self.assertEqual(paragraphs("</div><p>One.</td></p></table>Two."), ["One.", "Two."])


if __name__ == "__main__":
    unittest.main()
