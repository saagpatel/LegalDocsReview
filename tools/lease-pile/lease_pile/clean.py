"""Turns a lease saved as a web page into plain paragraphs."""

import re
from html.parser import HTMLParser

BLOCKS = {
    "address", "blockquote", "br", "center", "dd", "div", "dl", "dt", "h1", "h2", "h3", "h4",
    "h5", "h6", "hr", "li", "ol", "p", "pre", "table", "tr", "ul",
}  # fmt: skip
SILENT = {"script", "style", "title"}
# "- 12 -", "12", "Page 12 of 40", "A-3", "iv"
PAGE_NUMBER = re.compile(r"(page\s+)?[-–—\s]*([a-z]-)?(\d{1,3}|[ivxl]{1,6})[-–—\s]*(of\s+\d+)?", re.IGNORECASE)
PAGE_BREAK = "\f"
ROW, CELL = "\x1e", "\x1f"
"""Where a table row or a cell begins."""
FURNITURE_LETTERS = 90
"""A running header or footer is shorter than this, and is not a sentence."""
BREAK_STYLE = re.compile(r"(page-)?break-(before|after)\s*:\s*(always|page|left|right)", re.IGNORECASE)


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[str] = [""]
        self.in_table: list[bool] = [False]
        self.silent = self.tables = self.typed = 0

    def _line(self, text: str = "") -> None:
        self.lines.append(text)
        self.in_table.append(self.tables > 0)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.tables += tag == "table"
        self.typed += tag == "pre"
        if tag in SILENT:
            self.silent += 1
        elif tag in BLOCKS:
            if tag == "hr" or any(name == "style" and BREAK_STYLE.search(value or "") for name, value in attrs):
                self._line(PAGE_BREAK)
            if tag == "tr":
                self._line(ROW)
            self._line()
        elif tag in {"td", "th"}:
            self._line(CELL)
            self._line()

    def handle_endtag(self, tag: str) -> None:
        if tag in SILENT:
            self.silent = max(0, self.silent - 1)
        elif tag in BLOCKS:
            if tag in {"tr", "table"}:
                self._line(ROW)
            self._line()
        self.tables = max(0, self.tables - (tag == "table"))
        self.typed = max(0, self.typed - (tag == "pre"))

    def handle_data(self, data: str) -> None:
        if not self.silent:
            data = re.sub(f"[\r{PAGE_BREAK}{ROW}{CELL}]", " ", data)
            # Outside <pre>, line breaks inside a tag are only how the file was typed.
            first, *more = data.split("\n") if self.typed else [data.replace("\n", " ")]
            self.lines[-1] += first
            for line in more:
                self._line(line)


def decode(body: bytes) -> str:
    try:
        return body.decode("utf-8-sig")
    except UnicodeDecodeError:
        return body.decode("cp1252", errors="replace")


def paragraphs(html: str) -> list[str]:
    parser = _Text()
    parser.feed(html)
    parser.close()
    # \s covers the hard spaces these files use for indents, but would eat the marks.
    marks = {PAGE_BREAK, ROW, CELL}
    typed = [line if line in marks else re.sub(r"\s+", " ", line).strip() for line in parser.lines]
    lines: list[str] = []
    for text, in_table in _rows([one for one in zip(typed, parser.in_table, strict=True) if one[0]]):
        # A bare number in a table may be a rent. Anywhere else it is the number of the page.
        if text != PAGE_BREAK and not in_table and PAGE_NUMBER.fullmatch(text):
            text = PAGE_BREAK
        if text != PAGE_BREAK or lines[-1:] != [PAGE_BREAK]:
            lines.append(text)
    return _without_furniture(lines)


def _rows(lines: list[tuple[str, bool]]) -> list[tuple[str, bool]]:
    """Makes one line of a table row such as "1.1 | Grant | 3". A row that lays out whole paragraphs stays as it is."""
    out: list[tuple[str, bool]] = []
    row: list[tuple[str, bool]] = []
    for line in [*lines, (ROW, False)]:
        if line[0] != ROW:
            row.append(line)
            continue
        texts = [one for one in row if one[0] != CELL]
        single = all(a[0] == CELL or b[0] == CELL for a, b in zip(row, row[1:], strict=False))
        if len(texts) > 1 and single and all(one[0] != PAGE_BREAK for one in texts):
            texts = [(" ".join(text for text, _ in texts), True)]
        out += texts
        row = []
    return out


def _without_furniture(lines: list[str]) -> list[str]:
    """Drops running headers and footers: short lines that keep turning up at a page break."""

    def at_a_break(at: int) -> bool:
        return len(lines[at]) < FURNITURE_LETTERS and not lines[at].endswith((".", "]", ")")) and PAGE_BREAK in lines[max(0, at - 2) : at + 3]

    counts: dict[str, int] = {}
    for at, line in enumerate(lines):
        if line != PAGE_BREAK and at_a_break(at):
            counts[line] = counts.get(line, 0) + 1
    often = max(4, lines.count(PAGE_BREAK) // 2)
    return [
        line
        for at, line in enumerate(lines)
        if line != PAGE_BREAK and not (at_a_break(at) and counts[line] >= often)
    ]
