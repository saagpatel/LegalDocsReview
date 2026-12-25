"""Turns a lease saved as a web page into plain paragraphs."""

import re
from collections import Counter
from html.parser import HTMLParser

BLOCKS = {
    "address", "article", "aside", "blockquote", "body", "br", "caption", "center", "dd", "details", "dir", "div",
    "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hr", "legend", "li", "main", "menu", "nav", "ol", "p", "pre", "section", "summary", "table", "tbody", "tfoot",
    "thead", "tr", "ul",
}  # fmt: skip
EMPTY = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}
SILENT = {"script", "style", "template", "title"}
# "- 12 -", "12", "Page 12 of 40", "A-3", "iv"
PAGE_NUMBER = re.compile(r"(page\s+)?[-–—\s]*([a-z]-)?(\d{1,3}|[ivxl]{1,6})[-–—\s]*(of\s+\d+)?", re.IGNORECASE)
PAGE_BREAK, ROW, CELL = "\f", "\x1e", "\x1f"
"""Marks between the lines: a new page, and where a table row or a cell begins."""
MARKS = {PAGE_BREAK, ROW, CELL}
FURNITURE_LETTERS = 90
"""A running header or footer is shorter than this, and is not a sentence."""
BREAK = r"(page-)?break-{}\s*:\s*(always|page|left|right)"
BREAK_BEFORE = re.compile(BREAK.format("before"), re.IGNORECASE)
BREAK_AFTER = re.compile(BREAK.format("after"), re.IGNORECASE)
NO_NUMBERS = re.compile(r"list-style(-type)?\s*:\s*none", re.IGNORECASE)

Line = tuple[str, bool]
"""A line or a mark, and whether it stands in a table."""


def _list_number(number: int, kind: str) -> str:
    """The number in front of a list item, as a browser shows it."""
    if kind in {"a", "A"} and number > 0:
        letters = ""
        while number > 0:
            number, rest = divmod(number - 1, 26)
            letters = chr(97 + rest) + letters
        return letters.upper() if kind == "A" else letters
    if kind in {"i", "I"} and 0 < number < 4000:
        roman = ""
        values = (1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1)
        for value, sign in zip(values, ("m", "cm", "d", "cd", "c", "xc", "l", "xl", "x", "ix", "v", "iv", "i"), strict=True):
            count, number = divmod(number, value)
            roman += sign * count
        return roman.upper() if kind == "I" else roman
    return str(number)


def _whole_number(text: str | None) -> int | None:
    return int(text) if text and re.fullmatch(r"\s*-?\d{1,6}\s*", text) else None


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[Line] = [("", False)]
        self.open: list[tuple[str, bool]] = []
        """The elements around the current place, and whether a new page follows each."""
        self.depth: Counter[str] = Counter()
        """How many of each kind are open."""
        self.lists: list[tuple[int, str] | None] = []
        """For each list around it the next number and its kind, or None without numbers."""
        self.number = ""
        """The number of a list item whose text is still to come."""

    def _inside(self, *tags: str) -> bool:
        return any(self.depth[tag] for tag in tags)

    def _line(self, text: str = "") -> None:
        self.lines.append((text, self._inside("table")))

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        given = dict(attrs)
        style = given.get("style") or ""
        if tag in BLOCKS and tag != "br" and self.open and self.open[-1][0] == "p":
            self.handle_endtag("p")
        # Many old pages never close a list item.
        if tag == "li":
            self._close("li", not_through={"table", "ol", "ul", "menu", "dir"})
        if tag not in EMPTY:
            self.open.append((tag, bool(BREAK_AFTER.search(style))))
            self.depth[tag] += 1
        if tag == "hr" or BREAK_BEFORE.search(style):
            self._line(PAGE_BREAK)
        if tag == "tr":
            self._line(ROW)
        if tag in {"td", "th"}:
            self._line(CELL)
        if tag in BLOCKS or tag in {"td", "th"} or BREAK_BEFORE.search(style):
            self._line()
        if tag == "ol":
            start = _whole_number(given.get("start"))
            plain = bool(NO_NUMBERS.search(style))
            self.lists.append(None if plain else (1 if start is None else start, given.get("type") or "1"))
        elif tag in {"ul", "menu", "dir"}:
            self.lists.append(None)
        elif tag == "li" and self.lists and (numbers := self.lists[-1]):
            value = _whole_number(given.get("value"))
            number = numbers[0] if value is None else value
            self.number = f"{_list_number(number, given.get('type') or numbers[1])}. "
            self.lists[-1] = (number + 1, numbers[1])
        if tag in EMPTY and BREAK_AFTER.search(style):
            self._line(PAGE_BREAK)
            self._line()

    def handle_endtag(self, tag: str) -> None:
        # A stray end inside a cell must not end the table around it.
        self._close(tag, not_through={"table"} - {tag})

    def _close(self, tag: str, not_through: set[str]) -> None:
        """Closes the innermost `tag` and all that is open inside it, unless one of the others stands between."""
        if not self._inside(tag):
            return
        for kind, _ in reversed(self.open):
            if kind == tag:
                break
            if kind in not_through:
                return
        closed = ""
        while closed != tag:
            closed, new_page = self.open.pop()
            self.depth[closed] -= 1
            if closed in {"ol", "ul", "menu", "dir"} and self.lists:
                self.lists.pop()
            if closed == "li":
                self.number = ""
            if new_page:
                self._line(PAGE_BREAK)
            if closed in {"tr", "table"}:
                self._line(ROW)
            if closed in BLOCKS or new_page:
                self._line()

    def handle_data(self, data: str) -> None:
        if self._inside(*SILENT):
            return
        data = re.sub(f"[\r{PAGE_BREAK}{ROW}{CELL}]", " ", data).replace("\u00ad", "").replace("\u200b", "")
        if data.strip():
            data, self.number = self.number + data, ""
        # Outside <pre>, line breaks inside a tag are only how the file was typed.
        first, *more = data.split("\n") if self._inside("pre") else [data.replace("\n", " ")]
        self.lines[-1] = (self.lines[-1][0] + first, self.lines[-1][1])
        for line in more:
            self._line(line)


def decode(body: bytes) -> str:
    try:
        return body.decode("utf-8-sig")
    except UnicodeDecodeError:
        return body.decode("cp1252", errors="replace")


def paragraphs(html: str) -> list[str]:
    parser = _Text()
    parser.feed(html.replace("\r\n", "\n").replace("\r", "\n"))
    parser.close()
    # \s covers the hard spaces these files use for indents, but would eat the marks.
    typed = [(text if text in MARKS else re.sub(r"\s+", " ", text).strip(), table) for text, table in parser.lines]
    lines: list[Line] = []
    for text, in_table in _rows([line for line in typed if line[0]]):
        # A bare number in a table may be a rent. Anywhere else it is the number of the page.
        if text != PAGE_BREAK and not in_table and PAGE_NUMBER.fullmatch(text):
            text = PAGE_BREAK
        if text != PAGE_BREAK or [one for one, _ in lines[-1:]] != [PAGE_BREAK]:
            lines.append((text, in_table))
    return _without_furniture(lines)


def _rows(lines: list[Line]) -> list[Line]:
    """Makes one line of a table row such as "1.1 | Grant | 3". A row that lays out whole paragraphs stays as it is."""
    out: list[Line] = []
    row: list[Line] = []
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


def _without_furniture(lines: list[Line]) -> list[str]:
    """Drops running headers and footers: short lines that turn up at many different page breaks.

    Nothing in a table is dropped: it may be an amount.
    """
    breaks: dict[str, set[int]] = {}
    near: dict[int, set[int]] = {}
    for at, (text, in_table) in enumerate(lines):
        if text == PAGE_BREAK or in_table or len(text) >= FURNITURE_LETTERS or text.endswith((".", "]", ")")):
            continue
        near[at] = {i for i in range(max(0, at - 2), min(len(lines), at + 3)) if lines[i][0] == PAGE_BREAK}
        breaks.setdefault(text, set()).update(near[at])
    often = max(4, sum(text == PAGE_BREAK for text, _ in lines) // 2)
    return [
        text
        for at, (text, _) in enumerate(lines)
        if text != PAGE_BREAK and not (near.get(at) and len(breaks[text]) >= often)
    ]
