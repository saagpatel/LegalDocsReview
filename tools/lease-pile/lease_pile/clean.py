"""Turns a lease saved as a web page into plain paragraphs."""

import re
from html.parser import HTMLParser

BLOCKS = {
    "address", "blockquote", "br", "center", "dd", "div", "dl", "dt", "h1", "h2", "h3", "h4",
    "h5", "h6", "hr", "li", "ol", "p", "pre", "table", "tr", "ul",
}  # fmt: skip
SILENT = {"head", "script", "style", "title"}
# "- 12 -", "12", "Page 12 of 40", "A-3", "iv"
PAGE_NUMBER = re.compile(r"(page\s+)?[-–—\s]*([a-z]-)?(\d{1,3}|[ivxl]{1,6})[-–—\s]*(of\s+\d+)?", re.I)


class _Text(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[str] = [""]
        self.silent = 0

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag in SILENT:
            self.silent += 1
        elif tag in BLOCKS:
            self.lines.append("")
        elif tag == "td":
            self.lines[-1] += " "

    def handle_endtag(self, tag: str) -> None:
        if tag in SILENT:
            self.silent = max(0, self.silent - 1)
        elif tag in BLOCKS:
            self.lines.append("")

    def handle_data(self, data: str) -> None:
        if not self.silent:
            # Line breaks inside a tag are only how the file was typed.
            self.lines[-1] += data.replace("\n", " ").replace("\r", " ")


def paragraphs(html: str) -> list[str]:
    parser = _Text()
    parser.feed(html)
    parser.close()
    # \s covers the hard spaces these files use for indents.
    lines = [re.sub(r"\s+", " ", line).strip() for line in parser.lines]
    lines = [line for line in lines if line]
    # A short line on most pages is a header or footer, not part of the lease.
    counts: dict[str, int] = {}
    for line in lines:
        if len(line) < 90:
            counts[line] = counts.get(line, 0) + 1
    pages = sum(1 for line in lines if PAGE_NUMBER.fullmatch(line))
    often = max(4, pages // 2)
    return [
        line
        for line in lines
        if not PAGE_NUMBER.fullmatch(line) and counts.get(line, 0) < often
    ]


def problem(text: str, clause_count: int) -> str | None:
    """Why this is not a usable office lease, or None when it is."""
    opening = text[:6000].lower()
    if len(text) < 15_000:
        return "too short to be a whole lease"
    if "lease" not in opening:
        return "the opening does not say lease"
    if re.search(r"\b(amendment|sublease|assignment and assumption|termination) (to|of|agreement)\b", opening[:1500]):
        return "an amendment, sublease or ending, not a lease"
    if "office" not in text.lower():
        return "not about office space"
    if len(re.findall(r"\btenant\b", text, re.I)) < 40:
        return "hardly mentions a tenant"
    if clause_count < 15:
        return "fewer than 15 numbered clauses found"
    return None


def shingles(text: str) -> set[int]:
    words = re.findall(r"[a-z0-9']+", text.lower())
    return {hash(tuple(words[i : i + 5])) for i in range(len(words) - 4)}


def similarity(a: set[int], b: set[int]) -> float:
    """Over 0.8 counts as the same lease: a landlord's form, or a later copy."""
    if not a or not b:
        return 0.0
    return len(a & b) / len(a | b)
