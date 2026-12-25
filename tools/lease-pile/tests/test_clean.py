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
            self.assertEqual(lines.count("Sample Tower 3 Office Lease"), 1, "the first may be the title")
            for _, heading in truth:
                self.assertIn(heading.lower(), text.lower())

    def test_lines_follow_the_page_and_not_the_typing(self) -> None:
        self.assertEqual(paragraphs("<p>Tenant shall\npay <b>rent</b>.</p>"), ["Tenant shall pay rent."])
        for cell in ("td", "th"):
            self.assertEqual(paragraphs(f"<table><tr><{cell}>1.</{cell}><{cell}>Use</{cell}></tr></table>"), ["1. Use"])

    def test_numbers_in_a_table_are_not_page_numbers(self) -> None:
        rent = "<table><tr><td><p>36</p></td><td><p>450</p></td></tr></table><p>- 12 -</p>"
        self.assertEqual(paragraphs(rent), ["36 450"])
        self.assertEqual(paragraphs("<table><tr><td>3</td></tr></table><hr>"), ["3"])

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
            self.assertEqual((lines.count("Tower Lease"), lines.count("Confidential")), (1, 1))
        self.assertEqual(paragraphs((clause + broken.format("<hr>")) * 3).count("Tower Lease"), 3, "three times is not often")
        long = "x" * 95
        self.assertEqual(paragraphs(f"<p>{long}</p><hr><p>a</p><p>b</p><p>c</p>" * 5).count(long), 5)

    def test_every_way_to_write_a_page_number(self) -> None:
        for number in ("- 12 -", "-12-", "\u2013 iv \u2013", "Page 12", "Page 12 of 40", "12 of 40", "Page A-3"):
            self.assertEqual(paragraphs(f"<p>Tenant pays.</p><p>{number}</p>"), ["Tenant pays."], number)
        for number in ("1", "4", "A-3", "iv", "V"):
            for page in (f"<p>Tenant pays.</p><p>{number}</p><hr>", f"<p>Tenant pays.</p><hr><p>{number}</p>"):
                self.assertEqual(paragraphs(page), ["Tenant pays."], page)
        self.assertEqual(paragraphs("<p>1200</p><p>Page one</p>"), ["1200", "Page one"])

    def test_bare_page_numbers_go_on_every_page_of_a_long_lease(self) -> None:
        page = "".join(f"<p>Tenant pays part {n}.</p><p>Tenant stays.</p><p>{n}</p><hr>" for n in range(1, 131))
        self.assertEqual([line for line in paragraphs(page) if line.isdecimal()], [])

    def test_only_a_real_break_makes_furniture(self) -> None:
        def left(style: str) -> int:
            page = f'<p>Tower Lease</p><p style="{style}">Heading</p><p>Tenant pays.</p><p>Tenant leaves.</p>'
            return paragraphs(page * 6).count("Tower Lease")

        for style in ("page-break-before:always", "break-after: page", "page-break-after:left", "page-break-before: right"):
            self.assertEqual(left(style), 1, style)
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
    """Cases in which a careless reader loses a word, an amount or a number, or makes one up."""

    def test_an_amount_in_a_table_beside_every_page_break(self) -> None:
        page = "<p>Rent for the year</p><table><tr><td>450</td></tr></table><hr><p>Tenant pays.</p>"
        self.assertEqual(paragraphs(page * 6).count("450"), 6)

    def test_a_number_alone_on_its_line_stays(self) -> None:
        for page, wanted in {
            "<p>Monthly Rent<br>450<br>Tenant pays.</p>": ["Monthly Rent", "450", "Tenant pays."],
            "<p>ARTICLE</p><p>IV</p>": ["ARTICLE", "IV"],
            "<p>EXHIBIT<br>B-1</p>": ["EXHIBIT", "B-1"],
            "<dl><dt>1<dd>Use</dl>": ["1", "Use"],
            "<pre>Rent\n  450\nX</pre>": ["Rent", "450", "X"],
            "<p>Rent</p><p>450</p><hr>": ["Rent", "450"],
            "<hr><p>ill</p><p>- 450</p>": ["ill", "- 450"],
        }.items():
            self.assertEqual(paragraphs(page), wanted, page)
        self.assertEqual(paragraphs("<p>Monthly Rent</p><p>450</p>" * 6), ["Monthly Rent", "450"] * 6)

    def test_a_title_that_is_also_the_running_header_stays_once(self) -> None:
        cover = "<p>LEASE AGREEMENT</p><p>Tenant pays.</p><p>Tenant stays.</p><p>Tenant leaves.</p>"
        lines = paragraphs(cover + "<hr><p>LEASE AGREEMENT</p><p>One.</p><p>Two.</p><p>Three.</p>" * 6)
        self.assertEqual((lines[0], lines.count("LEASE AGREEMENT")), ("LEASE AGREEMENT", 1))

    def test_a_break_after_an_element_comes_after_its_text(self) -> None:
        page = '<div style="page-break-after:always"><p>Rent</p><p>Tenant pays {n}.</p><p>Tenant stays {n}.</p></div><p>Tower Lease</p><p>Tenant moves.</p>'
        lines = paragraphs("".join(page.replace("{n}", f"part {n}") for n in range(5)))
        self.assertEqual((lines.count("Rent"), lines.count("Tower Lease")), (5, 1))

    def test_an_open_paragraph_ends_where_the_next_begins(self) -> None:
        page = '<p style="page-break-after:always">Tenant pays.<p>Tower Lease<p>Tenant moves.'
        self.assertEqual(paragraphs(page * 5).count("Tower Lease"), 1)
        self.assertEqual(paragraphs("<p>One.<p>Two.<div>Three.</div>"), ["One.", "Two.", "Three."])
        items = '<ul><li style="page-break-after:always">Tenant pays.<li>Tower Lease<li>One.<li>Two.<li>Three.</ul>'
        self.assertEqual(paragraphs(items * 5).count("Tower Lease"), 1)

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
            "<ol><li><ol type=a><li>Inner</li><li>Next</li></ol></li><li>Two</li></ol>": ["1. a. Inner", "b. Next", "2. Two"],
            "<FONT><OL><LI>One</FONT><LI>Two</OL>": ["1. One", "2. Two"],
            "<P><FONT><OL><LI>One</P><LI>Two</OL></FONT>": ["1. One", "2. Two"],
            "<ol style='list-style-type: lower-alpha'><li>x</li></ol>": ["a. x"],
            "<ol style='list-style: upper-roman inside'><li>x</li></ol>": ["I. x"],
            "<ol style='list-style-image:none'><li>x</li></ol>": ["1. x"],
            "<ol style='list-style:disc'><li>x</li></ol>": ["x"],
            "<ol><li style='list-style:none'>7.1 Own</li><li>y</li></ol>": ["7.1 Own", "2. y"],
            "<ol><li type=disc>x</li></ol><li>alone</li>": ["x", "alone"],
            "<ol start=4 reversed><li>x</li><li>y</li></ol>": ["4. x", "3. y"],
            "<ol reversed><li>x</li><li value=2>y</li></ol>": ["x", "y"],
            "<ol start='4.'><li>x</li></ol>": ["4. x"],
            "<ol style='list-style:lower-greek inside'><li>x</li></ol>": ["x"],
            "<ol style='list-style:inside url(a.gif)'><li>x</li></ol>": ["1. x"],
            "<ul style='list-style-type:decimal'><li>x</li><li>y</li></ul>": ["1. x", "2. y"],
            "<ol><li><p>One</p><p>More</p><ol type=a><li>Inner</li></ol></li><li>Two</li></ol>": ["1. One", "More", "a. Inner", "2. Two"],
            "<ul><li>Dot</li></ul><ol style='list-style:none'><li>7.1 Own</li></ol>": ["Dot", "7.1 Own"],
            "<ol><li></li><li>Two</li></ol><p>After</p>": ["2. Two", "After"],
            "<ol><li>One</li><li></li></ol><p>After</p>": ["1. One", "After"],
        }.items():
            self.assertEqual(paragraphs(page), wanted, page)

    def test_the_end_of_a_font_ends_nothing_else(self) -> None:
        self.assertEqual(paragraphs("<font><pre>1. Use</font>\n2. Term</pre>"), ["1. Use", "2. Term"])
        self.assertEqual(paragraphs("<font><p>Tenant</font> pays <b>rent <i>and</b> tax</i>.</p>"), ["Tenant pays rent and tax."])
        page = '<p>Tower Lease</p><span style="page-break-after:always"></span><p>Tenant pays.</p><p>Tenant stays.</p>'
        self.assertEqual(paragraphs(page * 6).count("Tower Lease"), 1)

    def test_a_heading_ends_with_any_heading_end(self) -> None:
        self.assertEqual(paragraphs("<h2>Use</h3>Offices only."), ["Use", "Offices only."])

    def test_a_table_begins_a_line_even_without_rows(self) -> None:
        self.assertEqual(paragraphs("<p>Rent schedule</p><table><td>Year<td>450</table>"), ["Rent schedule", "Year 450"])
        self.assertEqual(paragraphs("Rent schedule<table><td>Year<td>450</table>"), ["Rent schedule", "Year 450"])

    def test_space_that_only_a_style_makes_is_space(self) -> None:
        self.assertEqual(paragraphs('<p>1.1<span style="margin-left:36pt">Grant</span></p>'), ["1.1 Grant"])
        for style in ("margin-left:0.0pt", "margin: 0pt 0in", "padding:0", "font: 10pt x", "display:inline", "width:36pt"):
            self.assertEqual(paragraphs(f'<p>Gr<span style="{style}">ant</span>s</p>'), ["Grants"], style)
        for style in ("display:inline-block;width:36pt", "padding-right:9pt", "float:left", "margin:0 0 0 36pt", "margin:0 .5in"):
            self.assertEqual(paragraphs(f'<p><span style="{style}">3.1</span>10 days</p>'), ["3.1 10 days"], style)
        self.assertEqual(paragraphs('<span style="display:block">10</span><span style="display: block">20 days</span>'), ["10", "20 days"])
        self.assertEqual(paragraphs('<p><b>3.1<span style="float:left">4</b>10</p>5'), ["3.1 410", "5"])

    def test_raised_digits_do_not_join_a_number(self) -> None:
        for page, wanted in {
            "8<sup>1</sup>/<sub>2</sub>%": "8 1/2%",
            "$500<sup>1</sup>": "$500 1",
            "$500<sup><a>1</a></sup> a month": "$500 1 a month",
            "the 1<sup>st</sup> day<sup>2</sup>": "the 1st day2",
            "H<sub>2</sub>O": "H2O",
            '$500<span style="vertical-align:super">1</span>': "$500 1",
            '$500<span style="position:relative; top:-3pt">1</span>': "$500 1",
            '8<font size="1">1/2</font>%': "8 1/2%",
            '8<span style="font-size:6pt">1</span>/<small>2</small>%': "8 1/2%",
            "$4,500.<sup>1</sup> Tenant": "$4,500. 1 Tenant",
            "$4,500,<sup>1</sup>": "$4,500, 1",
            '<font size="2">$4,500</font><font size="2">.00</font>': "$4,500.00",
            '<font size="2">$4,</font><font size="2">500</font>': "$4,500",
            '<font size=2>$4<b>5</b></font><span style="font-size:10pt">,000</span>': "$45,000",
            '<sup>1</sup><sup>2</sup> x<sub>1</sub><sub>0</sub>': "12 x10",
            '<span style="vertical-align:baseline">$45</span>0': "$450",
            '<font face="Times">$4</font>50': "$450",
        }.items():
            self.assertEqual(paragraphs(f"<p>{page}</p>"), [wanted])

    def test_a_number_is_only_torn_where_the_look_changes(self) -> None:
        for page, wanted in {
            '<font size=2>$4,</font><span style="font-size:10pt">500</span>': "$4,500",
            '<span style="font-size:10pt">$4,<span style="font-size:13.33px">5</span><span style="font-size:1em">0</span><span style="font-size:100%">0</span></span>': "$4,500",
            '<span style="font-size:10pt">$500<span style="font-size:7.5pt">1</span></span>': "$500 1",
            '<font size="-1">$4</font><font size=2>50</font>': "$450",
            '$500<span style="font-size:80%">1</span>': "$500 1",
            '$500<span style="font-size:calc(1px)">1</span>': "$500 1",
            '<sup><span style="vertical-align:baseline">1</span></sup>2': "1 2",
            '$4<sup><span style="position:relative;top:4pt">50</span></sup>': "$450",
            '$4<span style="top:-3pt"><span style="top:4px">50</span></span>': "$450",
            '$4<span style="top:3pt;vertical-align:3pt">50</span>': "$450",
            '$4<span style="top:-0pt; bottom:9pt">50</span>': "$450",
            '$500<span style="vertical-align:text-top">1</span>': "$500 1",
            '$4<span style="margin-left:-2pt">50</span>': "$450",
            '$4<span style="margin:5pt 0">50</span>': "$450",
            '$4<span style="margin-right:-9pt;padding-right:9pt">50</span>0': "$4500",
            '3.1<span style="margin-left:calc(1em + 2pt)">10 days</span>': "3.1 10 days",
            '$4<span style="margin-left:auto">50</span>': "$450",
            '3.1<span style="margin-left:-9pt;padding-left:36pt">10 days</span>': "3.1 10 days",
        }.items():
            self.assertEqual(paragraphs(f"<p>{page}</p>"), [wanted], page)

    def test_an_endless_number_in_a_style_takes_no_minutes(self) -> None:
        began = time.monotonic()
        for style in ("font-size:{}pt", "font:{}", "font:{}pt", "margin-left:{}pt", "top:{}pt"):
            self.assertEqual(paragraphs(f'<p>a<span style="{style.format("9" * 20_000)}">b</span></p>')[0].replace(" ", ""), "ab")
        self.assertLess(time.monotonic() - began, 2)

    def test_a_page_without_text_is_an_error(self) -> None:
        for page in ("<title>Lease", "<style>p {}<p>Lease</p>", "<img src=scan.gif>"):
            with self.assertRaises(ValueError):
                paragraphs(page)
        self.assertEqual(paragraphs(" "), [])
        with self.assertRaises(ValueError):
            paragraphs("<p>Lease</p><!-- a --><!-- <p>Tenant pays.</p>")
        for page in ("<p>Lease</p><SCRIPT>a<p>b</p>", "<p>Lease</p><style>p {}<p>b</p>"):
            with self.assertRaises(ValueError):
                paragraphs(page)
        self.assertEqual(paragraphs("<!-- a --><p>Lease</p><!-- b -->"), ["Lease"])

    def test_what_follows_a_table_is_outside_it(self) -> None:
        self.assertEqual(paragraphs("<table><tr><td>Lease</td></tr></table>3<hr><p>Tenant pays.</p>"), ["Lease", "Tenant pays."])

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

    def test_a_stray_end_that_a_browser_shows_as_a_break_keeps_numbers_apart(self) -> None:
        for page in ("<p>$500</br>12 months</p>", "<body>$500</p>12 months</body>", "<div><b>$500</b></p>12 months</div>", "<p>$500</p></p>12 months"):
            self.assertEqual(paragraphs(page), ["$500", "12 months"], page)
        self.assertNotIn("$50012", "\n".join(paragraphs("<p><table><tr><td>$500</p>12 months</td></tr></table>")))
        self.assertEqual(paragraphs("<table><tr><td>$500</p></td><td>12 months</p></td></tr></table>"), ["$500 12 months"])


if __name__ == "__main__":
    unittest.main()
