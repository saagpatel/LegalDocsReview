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
PAGE_BREAK, ROW, CELL, RAISED = "\f", "\x1e", "\x1f", "\x1d"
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
LIST_PLACES = {"inside", "outside", "inherit", "initial", "unset"}
SIDES = re.compile(r"(?<![-\w])(margin|padding)(-left|-right)?\s*:\s*([^;]+)", re.IGNORECASE)
APART = re.compile(r"display\s*:\s*(?:inline-|table-cell)|float\s*:\s*(?:left|right)", re.IGNORECASE)
"""Styles that set a piece of a line apart, where the text itself has no space."""
SIZE = re.compile(r"(?<![-\w])font-size\s*:\s*([^;]+)|(?<![-\w])font\s*:[^;]*?([\d.]{1,12}(?:pt|px|em|rem|%))", re.IGNORECASE)
HEIGHT = re.compile(r"(?<![-\w])(vertical-align|top|bottom)\s*:\s*([^;]+)", re.IGNORECASE)
LENGTH = re.compile(r"([-+]?(?:\d{1,9}\.?\d{0,9}|\.\d{1,9}))(pt|px|in|pc|cm|mm|rem|em|ex|%)?", re.IGNORECASE)
POINTS = {"pt": 1.0, "px": 0.75, "in": 72.0, "pc": 12.0, "cm": 28.35, "mm": 2.835, "rem": 12.0}
USUAL_SIZE = 12.0
NAMED_SIZES = {"xx-small": 6.75, "x-small": 7.5, "small": 9.75, "medium": 12.0, "large": 13.5, "x-large": 18.0, "xx-large": 24.0}
FONT_SIZES = (7.5, 9.75, 12.0, 13.5, 18.0, 24.0, 36.0)
"""What <font size=1> to <font size=7> stand for, in points."""
UNKNOWN_SIZE = 0.0
LEVEL = {"baseline", "auto", "inherit", "initial", "unset"}
"""Values that leave a piece of a line at the height of what is around it."""
OWN_LINE = re.compile(r"display\s*:\s*(?:block|flex|table|list-item)\b(?!-)", re.IGNORECASE)

Look = tuple[float, float]
"""The size of a piece of a line and how far it is raised, in points. A digit that looks different is not part
of the number beside it."""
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
        # A kind that is not known here, such as lower-greek, shows no number rather than a wrong one.
        named = [KINDS.get(word) for word in styled[1].lower().split() if word not in LIST_PLACES and not word.startswith("url(")]
        if named:
            return next((kind for kind in named if kind), None)
    return KINDS.get(given.get("type") or "", usual)


def _points(value: str, whole: float) -> float | None:
    """A length in points. `whole` is what 1em and 100% stand for. None when it is not a plain length."""
    found = LENGTH.fullmatch(value.strip())
    if not found:
        return None
    unit = (found[2] or "px").lower()
    return float(found[1]) * (POINTS[unit] if unit in POINTS else whole * {"em": 1, "ex": 0.5, "%": 0.01}[unit])


def _size(tag: str, given: dict[str, str | None], around: float) -> float:
    if found := SIZE.search(given.get("style") or ""):
        value = (found[1] or found[2]).lower().replace("!important", "").strip()
        if value in {"inherit", "unset"}:
            return around
        if value in {"smaller", "larger"}:
            return around * (0.8 if value == "smaller" else 1.2)
        points = NAMED_SIZES.get(value) or _points(value, around)
        return points if points and points > 0 else UNKNOWN_SIZE
    if tag in {"small", "big"}:
        return around * (0.8 if tag == "small" else 1.2)
    if tag == "font" and (named := re.fullmatch(r"\s*([-+]?)(\d)\s*", given.get("size") or "")):
        step = int(named[2]) if not named[1] else 3 + int(named[1] + named[2])
        return FONT_SIZES[min(max(step, 1), 7) - 1]
    return around


def _look(tag: str, given: dict[str, str | None], around: Look) -> Look:
    """How the text in an element looks. Heights add up: what one element raises, another inside it can lower again."""
    size, height = _size(tag, given, around[0]), around[1]
    whole = size or USUAL_SIZE
    moves = {name.lower(): value.lower().replace("!important", "").strip() for name, value in HEIGHT.findall(given.get("style") or "")}
    if "vertical-align" not in moves and tag in {"sub", "sup"}:
        moves["vertical-align"] = tag
    if _points(moves.get("top", ""), whole) is not None:
        # Where both are given, the browser follows the top.
        moves.pop("bottom", None)
    for name, value in moves.items():
        points = _points(value, whole)
        if points is None:
            # A value that is not known here counts as raised, so that a digit in it stays apart.
            points = 0.0 if value in LEVEL else -whole / 5 if value in {"sub", "bottom", "text-bottom"} else whole / 3
        height += -points if name == "top" else points
    return size, height


def _alike(one: Look, other: Look) -> bool:
    """Whether two pieces look the same on paper. 10pt, 13px and <font size=2> are one size."""
    return abs(one[1] - other[1]) <= 0.5 and abs(one[0] - other[0]) <= 0.07 * max(one[0], other[0])


def _is_apart(style: str) -> bool:
    """Whether a style leaves a gap in the line: a margin or padding at a side that is more than nothing, all told."""
    if APART.search(style):
        return True
    sides: dict[tuple[str, str], float] = {}
    for kind, side, value in SIDES.findall(style):
        given = value.lower().replace("!important", "").split()
        if not given:
            continue
        # One value is for all sides, two are for up and across, four go around from the top.
        right = given[0] if side else given[min(1, len(given) - 1)]
        across = {"-left": given[3] if len(given) > 3 else right, "-right": right}
        for at in [side.lower()] if side else list(across):
            points = _points(across[at], USUAL_SIZE)
            # A length that cannot be read, such as calc(...), is more likely a gap than none.
            sides[kind.lower(), at] = points if points is not None else 0.0 if across[at] in LEVEL else 1.0
    return any(sides.get(("margin", at), 0.0) + sides.get(("padding", at), 0.0) > 0 for at in ("-left", "-right"))


def _whole_number(text: str | None) -> int | None:
    found = re.match(r"\s*([-+]?\d{1,6})(?!\d)", text or "")
    return int(found[1]) if found else None


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[Line] = [("", False)]
        self.open: list[tuple[str, bool, str, Look]] = []
        """The elements around the current place, whether a new page follows each, what else does (a gap or a
        new line), and how the text in it looks."""
        self.look: Look = (USUAL_SIZE, 0.0)
        """How the text looked when it last changed."""
        self.depth: Counter[str] = Counter()
        """How many of each kind are open."""
        self.lists: list[tuple[int, str | None, int]] = []
        """For each list around it the next number, its kind, and the step to the one after."""
        self.numbers: list[str] = []
        """The numbers of the list items around it whose text is still to come, outermost first."""

    def _inside(self, *tags: str) -> bool:
        return any(self.depth[tag] for tag in tags)

    def _line(self, text: str = "") -> None:
        self.lines.append((text, self._inside("table")))

    def _apart(self, sign: str) -> None:
        """Sets what follows apart from what came before."""
        if sign == "\n":
            self._line()
        else:
            self.lines[-1] = (self.lines[-1][0] + sign, self.lines[-1][1])

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        given = dict(attrs)
        style = given.get("style") or ""
        after = ""
        if tag not in BLOCKS | CELLS:
            after = "\n" if OWN_LINE.search(style) else " " if _is_apart(style) else ""
        if tag in BLOCKS - {"br", "table"}:
            self._close("p", not_through={"table"})
        # Many old pages never close a list item.
        if tag == "li":
            self._close("li", not_through={"table"} | LISTS)
        if tag not in EMPTY:
            around = self.open[-1][3] if self.open else (USUAL_SIZE, 0.0)
            self.open.append((tag, bool(BREAK_AFTER.search(style)), after, _look(tag, given, around)))
            self.depth[tag] += 1
        if tag == "hr" or BREAK_BEFORE.search(style):
            self._line(PAGE_BREAK)
        if tag in {"tr", "table"}:
            self._line(ROW)
        if tag in CELLS:
            self._line(CELL)
        if tag in BLOCKS | CELLS or BREAK_BEFORE.search(style):
            self._line()
        else:
            self._apart(after)
        if tag in LISTS:
            start = _whole_number(given.get("start")) if tag == "ol" else None
            kind = _list_kind(given, "1" if tag == "ol" else None)
            back = tag == "ol" and "reversed" in given
            # A list that counts down from its length: not known yet, so without numbers.
            self.lists.append((1 if start is None else start, None if back and start is None else kind, -1 if back else 1))
        elif tag == "li":
            following, usual, step = self.lists[-1] if self.lists else (1, None, 1)
            value = _whole_number(given.get("value"))
            number = following if value is None else value
            kind = _list_kind(given, usual)
            self.numbers.append(f"{_list_number(number, kind)}. " if kind else "")
            if self.lists:
                self.lists[-1] = (number + step, usual, step)
        if tag in EMPTY and BREAK_AFTER.search(style):
            self._line(PAGE_BREAK)
            self._line()

    def handle_endtag(self, tag: str) -> None:
        # A browser takes "</br>" for "<br>", and a "</p>" that ends nothing for an empty paragraph.
        # An open paragraph around the table is not the one that ends inside a cell of it.
        around = tag == "p" and self._inside("p") and next(kind for kind, *_ in reversed(self.open) if kind in CELLS | {"p", "table"})
        if tag == "br" or (tag == "p" and around != "p"):
            self._line()
            return
        if tag in HEADINGS:
            tag = next((kind for kind, *_ in reversed(self.open) if kind in HEADINGS), tag)
        if tag in BLOCKS | CELLS:
            # A stray end inside a cell must not end the table around it.
            self._close(tag, not_through=({"table"} | (LISTS if tag == "li" else set())) - {tag})
        elif self._inside(tag):
            # The end of a font or a link ends nothing else, however the page mixed them up.
            at = next(at for at in reversed(range(len(self.open))) if self.open[at][0] == tag)
            _, new_page, after, _ = self.open.pop(at)
            self.depth[tag] -= 1
            self._apart(after)
            if new_page:
                self._line(PAGE_BREAK)
                self._line()

    def _close(self, tag: str, not_through: set[str]) -> None:
        """Closes the innermost `tag` and all that is open inside it, unless one of the others stands between."""
        if not self._inside(tag):
            return
        for kind, *_ in reversed(self.open):
            if kind == tag:
                break
            if kind in not_through:
                return
        closed = ""
        while closed != tag:
            closed, new_page, after, _ = self.open.pop()
            self.depth[closed] -= 1
            self._apart(after)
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
        data = re.sub(f"[\r{PAGE_BREAK}{ROW}{CELL}{RAISED}]", " ", data).replace("\u00ad", "").replace("\u200b", "")
        if data.strip():
            data = "".join(self.numbers) + data
            self.numbers.clear()
        look = self.open[-1][3] if self.open else (USUAL_SIZE, 0.0)
        if data and not _alike(look, self.look):
            data, self.look = RAISED + data, look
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

    Text that a style hides or strikes out is kept like any other, and an empty cell leaves
    no trace.
    """
    if html.rfind("<!--") > max(html.rfind("-->"), html.rfind("--!>")):
        raise ValueError("this page has a comment that never ends, and all behind it would be lost")
    for tag in ("script", "style", "title", "textarea"):
        if len(re.findall(rf"<{tag}\b", html, re.IGNORECASE)) > len(re.findall(rf"</{tag}\b", html, re.IGNORECASE)):
            raise ValueError(f"this page has a {tag} that never ends, and all behind it would be lost")
    parser = _Text()
    parser.feed(html.replace("\r\n", "\n").replace("\r", "\n"))
    parser.close()
    # \s covers the hard spaces these files use for indents, but would eat the marks.
    typed = [(text if text in MARKS else _plain(text), table) for text, table in parser.lines]
    found = _without_furniture(_without_page_numbers(_rows([line for line in typed if line[0]])))
    if html.strip() and not found:
        raise ValueError("this page shows no text")
    return found


def _plain(text: str) -> str:
    # "$500" and a raised 1 behind it are not $5001, but "1" and a raised "st" are 1st.
    text = re.sub(f"(?<=\\d)([.,]?){RAISED}+(?=\\d)", r"\1 ", text).replace(RAISED, "")
    return re.sub(r"\s+", " ", text).strip()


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
