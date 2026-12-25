"""Finds and downloads exhibits from the SEC's public filings, politely.

The SEC asks automated visitors to say who they are and to stay under ten
requests a second. This sends one request every half second, follows no
redirects, keeps every filing it has fetched, and stops at the first refusal.
"""

import contextlib
import fcntl
import hashlib
import http.client
import json
import os
import re
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path

SEARCH = "https://efts.sec.gov/LATEST/search-index"
ARCHIVE = "https://www.sec.gov/Archives/edgar/data"
HOSTS = {"efts.sec.gov", "www.sec.gov"}
PAUSE_SECONDS = 0.5
WAIT_SECONDS = 30
"""For a single answer from the network. The whole page may take longer."""
PAGE_SECONDS = 120
MAX_BYTES = 8_000_000
GONE = {301, 308, 404, 410}
BLOCKED = re.compile(rb"Undeclared Automated Tool|Request Rate Threshold Exceeded", re.IGNORECASE)


class Refused(Exception):
    """The site, or a rule of our own, says stop."""


class Unusable(Exception):
    """This one page cannot be had. The next one may be fine."""

    def __init__(self, reason: str, *, for_good: bool) -> None:
        super().__init__(reason)
        self.for_good = for_good
        """False when a later run should try again."""


class _NoRedirects(urllib.request.HTTPRedirectHandler):
    """A redirect would skip the pause, and could carry the contact address to another site."""

    def redirect_request(self, *_: object, **__: object) -> None:
        return None


class Fetcher:
    """One at a time: a second one on the same cache would double the pace and mix up the files.

    After the first refusal it sends nothing more, whoever asks.
    """

    def __init__(self, cache: Path, contact: str | None = None) -> None:
        contact = contact if contact is not None else os.environ.get("SEC_CONTACT", "")
        if not re.fullmatch(r"[^@\s]+@[^@\s]+\.[^@\s]+", contact):
            raise Refused("Set SEC_CONTACT to an email address first. The SEC asks automated visitors for one.")
        self._agent = f"lease-pile/0.1 ({contact})"
        self._open = urllib.request.build_opener(_NoRedirects).open
        self._cache = cache
        cache.mkdir(parents=True, exist_ok=True)
        self._stopped: str | None = None
        # Counts as a request, so that a run right after another one keeps the pace too.
        self._last = time.monotonic()
        self._turn = threading.Lock()
        self._alone = (cache / "in-use.lock").open("w")
        try:
            fcntl.flock(self._alone, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            self._alone.close()
            raise Refused("Another run is using this folder. Wait until it is done.") from None

    def close(self) -> None:
        """Waits for the page that is being fetched, then lets another run have the folder."""
        with self._turn:
            self._stopped = "This run is closed."
            self._alone.close()

    def get(self, url: str) -> bytes:
        """The page at `url`. A filing comes from the network only once, a search every time."""
        with self._turn:
            if self._alone.closed:
                raise Refused("This run is closed.")
            kept = None if url.startswith(SEARCH) else self._cache / hashlib.sha256(url.encode()).hexdigest()
            if kept and kept.exists():
                return kept.read_bytes()
            if self._stopped:
                raise Refused(self._stopped)
            try:
                body = self._download(url)
            except Refused as stop:
                self._stopped = str(stop)
                raise
            if kept:
                # Under its own name only once it is whole, so a run that is cut off leaves no half page.
                part = kept.with_suffix(".part")
                part.write_bytes(body)
                part.replace(kept)
            return body

    def _download(self, url: str) -> bytes:
        where = urllib.parse.urlsplit(url)
        if where.scheme != "https" or where.netloc not in HOSTS:
            raise ValueError(f"not an address of the SEC: {url}")
        time.sleep(max(0.0, self._last + PAUSE_SECONDS - time.monotonic()))
        request = urllib.request.Request(url, headers={"User-Agent": self._agent})
        try:
            try:
                answer = self._open(request, timeout=WAIT_SECONDS)
            except urllib.error.HTTPError as error:
                answer = error
            with answer:
                return _page(answer)
        except (OSError, http.client.HTTPException) as error:
            raise Unusable(f"the connection failed: {type(error).__name__}", for_good=False) from None
        finally:
            self._last = time.monotonic()


Answer = http.client.HTTPResponse | urllib.error.HTTPError


def _page(answer: Answer) -> bytes:
    """The whole page of a good answer. Whatever the status, a page that says stop is obeyed."""
    status = answer.status
    if status in (403, 429):
        raise Refused(f"The site answered {status}. Stop, and try again later.")
    if status == 200:
        return _read(answer)
    with contextlib.suppress(Unusable, OSError, http.client.HTTPException):
        _read(answer)
    raise Unusable(f"the site answered {status}", for_good=status in GONE)


def _read(answer: Answer) -> bytes:
    until = time.monotonic() + PAGE_SECONDS
    body = bytearray()
    # read1 returns what has arrived, so a slow page cannot outlast the deadline.
    # One read can wait for WAIT_SECONDS, so a page is given up that much after the deadline at most.
    more = True
    while more:
        piece = answer.read1(65_536)
        more = bool(piece)
        # The notice can be split between two pieces.
        seen = max(0, len(body) - 50)
        body += piece
        if BLOCKED.search(body, seen):
            raise Refused("The site blocks this visitor. Check SEC_CONTACT, and try again later.")
        if len(body) > MAX_BYTES:
            raise Unusable(f"larger than {MAX_BYTES:,} bytes", for_good=True)
        if time.monotonic() > until:
            raise Unusable(f"not here after {PAGE_SECONDS} seconds", for_good=False)
    promised = answer.headers.get("Content-Length")
    if promised is not None and promised.strip() != str(len(body)):
        raise Unusable(f"cut off after {len(body):,} of {promised} bytes", for_good=False)
    return bytes(body)


def search_url(page: int) -> str:
    query = {"q": '"office lease" "premises" "landlord"', "forms": "8-K,10-Q,10-K,S-1", "from": page * 100}
    return f"{SEARCH}?{urllib.parse.urlencode(query)}"


@dataclass(frozen=True)
class Results:
    links: list[tuple[str, str]]
    """Address and title of each exhibit that can be a contract."""
    rows: tuple[str, ...]
    """What the search found in all. Empty only at the end of the results."""


def results(answer: bytes) -> Results:
    """One page of search results.

    Their layout is not documented, so anything unexpected is an error instead
    of an empty list.
    """
    try:
        found = json.loads(answer)["hits"]["hits"]
        if not isinstance(found, list):
            raise TypeError("the hits are not a list")
        links, kinds = [], []
        for hit in found:
            source = hit["_source"]
            if not isinstance(hit["_id"], str) or not isinstance(source["file_type"], str):
                raise TypeError("a row is not made of texts")
            accession, name = hit["_id"].split(":", 1)
            if not re.fullmatch(r"\d{10}-\d{2}-\d{6}", accession, re.ASCII):
                raise ValueError("a filing number does not look like one")
            kinds.append(source["file_type"].upper())
            if not re.fullmatch(r"EX-10(\.\d+)?", kinds[-1]):
                continue
            if not re.fullmatch(r"[\w.-]+\.html?", name, re.IGNORECASE | re.ASCII):
                continue
            title = str(source.get("file_description") or source["file_type"])
            ciks = source["ciks"]
            if not isinstance(ciks, list) or not re.fullmatch(r"\d{1,10}", str(ciks[0]), re.ASCII):
                raise ValueError("a company number does not look like one")
            links.append((f"{ARCHIVE}/{int(ciks[0])}/{accession.replace('-', '')}/{name}", title))
        if found and not any(re.match(r"EX-\d|\d+-[KQ]|S-\d", kind) for kind in kinds):
            raise ValueError(f"no known form or exhibit among {len(found)} results")
        return Results(links, tuple(str(hit["_id"]) for hit in found))
    except (AttributeError, KeyError, TypeError, ValueError, IndexError) as error:
        raise ValueError(f"The search results no longer look the way this expects: {error!r}") from error
