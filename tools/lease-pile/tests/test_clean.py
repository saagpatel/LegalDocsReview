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


if __name__ == "__main__":
    unittest.main()
