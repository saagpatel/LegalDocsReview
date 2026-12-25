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
HEADINGS = {"h1", "h2", "h3", "h4", "h5", "h6"}
LISTS = {"dir", "menu", "ol", "ul"}
CELLS = {"td", "th"}
# "- 12 -", "Page 12", "12 of 40": a page number wherever it stands
DRESSED_NUMBER = re.compile(
    r"[-–—]\s*(\d{1,3}|[ivxl]{1,6})\s*[-–—]|page\s+[-–—\s]*([a-z]-)?(\d{1,3}|[ivxl]{1,6})[-–—\s]*(of\s+\d+)?|\d{1,3}\s+of\s+\d+", re.IGNORECASE
)
# "12", "A-3", "iv": may as well be an amount, an exhibit or an article
BARE_NUMBER = re.compile(r"(?:[a-z]-)?(\d{1,3}|[ivxl]{1,6})", re.IGNORECASE)
PAGES_AHEAD = 5
"""How much larger than the pages seen so far a bare page number may be."""
PAGE_BREAK, ROW, CELL = "\f", "\x1e", "\x1f"
"""Marks between the lines: a new page, and where a table row or a cell begins."""
MARKS = {PAGE_BREAK, ROW, CELL}
FURNITURE_LETTERS = 90
"""A running header or footer is shorter than this, and is not a sentence."""
BREAK = r"(page-)?break-{}\s*:\s*(always|page|left|right)"
BREAK_BEFORE = re.compile(BREAK.format("before"), re.IGNORECASE)
BREAK_AFTER = re.compile(BREAK.format("after"), re.IGNORECASE)
LIST_KIND = re.compile(r"list-style(?:-type)?\s*:([^;]*)", re.IGNORECASE)
KINDS = {
    "1": "1", "a": "a", "A": "A", "i": "i", "I": "I", "decimal": "1", "decimal-leading-zero": "1",
    "lower-alpha": "a", "lower-latin": "a", "upper-alpha": "A", "upper-latin": "A", "lower-roman": "i", "upper-roman": "I",
    "none": None, "disc": None, "circle": None, "square": None,
}  # fmt: skip
"""What the tags and their own style can call the numbers of a list. None shows no number."""
GAP = re.compile(r"(margin|padding)-left\s*:\s*(?=[\d.]*[1-9])", re.IGNORECASE)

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


ROMAN = {_list_number(number, "i"): number for number in range(1, 100)}


def _list_kind(given: dict[str, str | None], usual: str | None) -> str | None:
    """How the items of a list, or one item, are numbered: its own style first, then its type, then the usual way."""
    if styled := LIST_KIND.search(given.get("style") or ""):
        named = [KINDS[word] for word in styled[1].lower().split() if word in KINDS]
        if named:
            return next((kind for kind in named if kind), None)
    return KINDS.get(given.get("type") or "", usual)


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
        self.lists: list[tuple[int, str | None]] = []
        """For each list around it the next number and its kind."""
        self.numbers: list[str] = []
        """The numbers of the list items around it whose text is still to come, outermost first."""

    def _inside(self, *tags: str) -> bool:
        return any(self.depth[tag] for tag in tags)

    def _line(self, text: str = "") -> None:
        self.lines.append((text, self._inside("table")))

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        given = dict(attrs)
        style = given.get("style") or ""
        if tag in BLOCKS - {"br", "table"}:
            self._close("p", not_through={"table"})
        # Many old pages never close a list item.
        if tag == "li":
            self._close("li", not_through={"table"} | LISTS)
        if tag not in EMPTY:
            self.open.append((tag, bool(BREAK_AFTER.search(style))))
            self.depth[tag] += 1
        if tag == "hr" or BREAK_BEFORE.search(style):
            self._line(PAGE_BREAK)
        if tag in {"tr", "table"}:
            self._line(ROW)
        if tag in CELLS:
            self._line(CELL)
        if tag in BLOCKS | CELLS or BREAK_BEFORE.search(style):
            self._line()
        elif GAP.search(style):
            self.lines[-1] = (self.lines[-1][0] + " ", self.lines[-1][1])
        if tag in LISTS:
            start = _whole_number(given.get("start")) if tag == "ol" else None
            self.lists.append((1 if start is None else start, _list_kind(given, "1" if tag == "ol" else None)))
        elif tag == "li":
            following, usual = self.lists[-1] if self.lists else (1, None)
            value = _whole_number(given.get("value"))
            number = following if value is None else value
            kind = _list_kind(given, usual)
            self.numbers.append(f"{_list_number(number, kind)}. " if kind else "")
            if self.lists:
                self.lists[-1] = (number + 1, usual)
        if tag in EMPTY and BREAK_AFTER.search(style):
            self._line(PAGE_BREAK)
            self._line()

    def handle_endtag(self, tag: str) -> None:
        if tag in HEADINGS:
            tag = next((kind for kind, _ in reversed(self.open) if kind in HEADINGS), tag)
        if tag in BLOCKS | CELLS:
            # A stray end inside a cell must not end the table around it.
            self._close(tag, not_through=({"table"} | (LISTS if tag == "li" else set())) - {tag})
        elif self._inside(tag):
            # The end of a font or a link ends nothing else, however the page mixed them up.
            at = next(at for at in reversed(range(len(self.open))) if self.open[at][0] == tag)
            _, new_page = self.open.pop(at)
            self.depth[tag] -= 1
            if new_page:
                self._line(PAGE_BREAK)
                self._line()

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
            if closed in LISTS:
                self.lists.pop()
            if closed == "li" and self.numbers:
                self.numbers.pop()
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
            data = "".join(self.numbers) + data
            self.numbers.clear()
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
    """The text of a page, one paragraph or table row a line.

    Text that a style hides or strikes out is kept like any other, an empty cell leaves
    no trace, and what follows a comment that never ends is missing.
    """
    parser = _Text()
    parser.feed(html.replace("\r\n", "\n").replace("\r", "\n"))
    parser.close()
    # \s covers the hard spaces these files use for indents, but would eat the marks.
    typed = [(text if text in MARKS else re.sub(r"\s+", " ", text).strip(), table) for text, table in parser.lines]
    found = _without_furniture(_without_page_numbers(_rows([line for line in typed if line[0]])))
    if html.strip() and not found:
        raise ValueError("this page shows no text")
    return found


def _without_page_numbers(lines: list[Line]) -> list[Line]:
    """Makes one page break of page numbers and the breaks beside them. Numbers in a table stay."""
    marked = [(PAGE_BREAK, False) if not table and DRESSED_NUMBER.fullmatch(text) else (text, table) for text, table in lines]
    out: list[Line] = []
    pages = 0
    for at, (text, in_table) in enumerate(marked):
        beside = any(one == PAGE_BREAK for one, _ in marked[max(0, at - 1) : at + 2])
        if beside and not in_table and (bare := BARE_NUMBER.fullmatch(text)):
            number = int(bare[1]) if bare[1].isdecimal() else ROMAN.get(bare[1].lower())
            # Far more than the pages so far: an amount.
            if number is not None and number <= pages + PAGES_AHEAD:
                text = PAGE_BREAK
        if text == PAGE_BREAK and out and out[-1][0] == PAGE_BREAK:
            continue
        pages += text == PAGE_BREAK
        out.append((text, in_table))
    return out


def _rows(lines: list[Line]) -> list[Line]:
    """Makes one line of a table row such as "1.1 | Grant | 3". A row with several lines in a cell stays as it is."""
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

    The first one stays, because it may be the title. Nothing in a table is dropped: it may be an amount.
    """
    breaks: dict[str, set[int]] = {}
    near: dict[int, set[int]] = {}
    for at, (text, in_table) in enumerate(lines):
        if text == PAGE_BREAK or in_table or len(text) >= FURNITURE_LETTERS or text.endswith((".", "]", ")")):
            continue
        near[at] = {i for i in range(max(0, at - 2), min(len(lines), at + 3)) if lines[i][0] == PAGE_BREAK}
        breaks.setdefault(text, set()).update(near[at])
    often = max(4, sum(text == PAGE_BREAK for text, _ in lines) // 2)
    out: list[str] = []
    seen: set[str] = set()
    for at, (text, _) in enumerate(lines):
        if text != PAGE_BREAK and not (text in seen and near.get(at) and len(breaks[text]) >= often):
            out.append(text)
            seen.add(text)
    return out
