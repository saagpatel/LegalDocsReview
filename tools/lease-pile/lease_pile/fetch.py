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
import socket
import ssl
import threading
import time
import urllib.parse
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

SEARCH = "https://efts.sec.gov/LATEST/search-index"
ARCHIVE = "https://www.sec.gov/Archives/edgar/data"
HOSTS = {"efts.sec.gov", "www.sec.gov"}
PAUSE_SECONDS = 0.5
WAIT_SECONDS = 30
"""For a single answer from the network."""
PAGE_SECONDS = 120
"""For a whole page with its headers and the handshake. Looking up the name and connecting come on top."""
MAX_BYTES = 8_000_000
GONE = {301, 308, 404, 410}
BLOCKED = re.compile(rb"Undeclared\s+Automated\s+Tool|Request\s+Rate\s+Threshold\s+Exceeded", re.IGNORECASE)


class Refused(Exception):
    """The site, or a rule of our own, says stop."""


class Unusable(Exception):
    """This one page cannot be had. The next one may be fine."""

    def __init__(self, reason: str, *, for_good: bool) -> None:
        super().__init__(reason)
        self.for_good = for_good
        """False when a later run should try again."""


class Connection(http.client.HTTPSConnection):
    """Has its socket at hand before the handshake, so that the clock can end that too."""

    def connect(self) -> None:
        context = ssl.create_default_context()
        plain = socket.create_connection((self.host, self.port), self.timeout)
        self.sock = context.wrap_socket(plain, server_hostname=self.host, do_handshake_on_connect=False)
        self.sock.do_handshake()


class _Clock:
    """Shuts the socket of a connection once the time for a page is over, whatever it is waiting for."""

    def __init__(self, connection: http.client.HTTPConnection) -> None:
        self._connection = connection
        # The connection lets go of its socket when the site announces the end. The page still comes through it.
        self._held: socket.socket | None = None
        self._over = threading.Event()
        self._late = threading.Event()
        self._thread = threading.Thread(target=self._watch, daemon=True)

    def __enter__(self) -> "_Clock":
        self._thread.start()
        return self

    def __exit__(self, *_: object) -> None:
        self._over.set()
        self._thread.join()

    def connect(self) -> None:
        self._connection.connect()
        self._held = self._connection.sock

    def check(self) -> None:
        if self._late.is_set():
            raise Unusable(f"not here after {PAGE_SECONDS} seconds", for_good=False)

    def _watch(self) -> None:
        if self._over.wait(PAGE_SECONDS):
            return
        self._late.set()
        # Again and again, because the socket may only come into being now.
        while not self._over.wait(0.05):
            for one in (self._held, self._connection.sock):
                if one is not None:
                    with contextlib.suppress(OSError):
                        socket.socket.shutdown(one, socket.SHUT_RDWR)


class Fetcher:
    """One at a time: a second one on the same cache would double the pace and mix up the files.

    After the first refusal it sends nothing more, whoever asks.
    """

    def __init__(self, cache: Path, contact: str | None = None) -> None:
        contact = contact if contact is not None else os.environ.get("SEC_CONTACT", "")
        if not re.fullmatch(r"[!-?A-~]+@[!-?A-~]+\.[!-?A-~]+", contact):
            raise Refused("Set SEC_CONTACT to a plain email address first. The SEC asks automated visitors for one.")
        self._agent = f"lease-pile/0.1 ({contact})"
        self._connect: Callable[[str], http.client.HTTPConnection] = lambda host: Connection(host, timeout=WAIT_SECONDS)
        self._cache = cache
        cache.mkdir(parents=True, exist_ok=True)
        self._stopped: str | None = None
        # Counts as a request, so that a run right after another one keeps the pace too.
        self._last = time.monotonic()
        self._turn = threading.Lock()
        self._alone = (cache / "in-use.lock").open("w")
        try:
            fcntl.flock(self._alone, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            self._alone.close()
            if isinstance(error, BlockingIOError):
                raise Refused("Another run is using this folder. Wait until it is done.") from None
            raise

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
                with part.open("wb") as file:
                    file.write(body)
                    file.flush()
                    os.fsync(file.fileno())
                part.replace(kept)
            return body

    def _download(self, url: str) -> bytes:
        where = urllib.parse.urlsplit(url)
        if where.scheme != "https" or where.netloc not in HOSTS:
            raise ValueError(f"not an address of the SEC: {url}")
        time.sleep(max(0.0, self._last + PAUSE_SECONDS - time.monotonic()))
        connection = self._connect(where.netloc)
        try:
            with _Clock(connection) as clock:
                try:
                    clock.connect()
                    # A redirect is an answer like any other here. Nothing follows it.
                    connection.request("GET", url.removeprefix(f"https://{where.netloc}"), headers={"User-Agent": self._agent})
                    with connection.getresponse() as answer:
                        body = _page(answer)
                    clock.check()
                    return body
                except Unusable:
                    clock.check()
                    raise
                # http.client raises a ValueError for some answers that make no sense.
                except (OSError, http.client.HTTPException, ValueError) as error:
                    clock.check()
                    raise Unusable(f"the connection failed: {type(error).__name__}", for_good=False) from None
        finally:
            connection.close()
            self._last = time.monotonic()


def _page(answer: http.client.HTTPResponse) -> bytes:
    """The whole page of a good answer. Whatever the status, a page that says stop is obeyed."""
    status = answer.status
    if status in (403, 429):
        raise Refused(f"The site answered {status}. Stop, and try again later.")
    if status == 200:
        return _read(answer)
    with contextlib.suppress(Unusable, OSError, http.client.HTTPException):
        _read(answer)
    raise Unusable(f"the site answered {status}", for_good=status in GONE)


def _read(answer: http.client.HTTPResponse) -> bytes:
    body = bytearray()
    # A page sent in chunks that is cut off raises an error of its own.
    while piece := answer.read1(65_536):
        # The notice can be split between two pieces.
        seen = max(0, len(body) - 200)
        body += piece
        if BLOCKED.search(body, seen):
            raise Refused("The site blocks this visitor. Check SEC_CONTACT, and try again later.")
        if len(body) > MAX_BYTES:
            raise Unusable(f"larger than {MAX_BYTES:,} bytes", for_good=True)
    if not body:
        raise Unusable("the page is empty", for_good=False)
    if answer.headers.get("Content-Encoding", "identity").strip().lower() != "identity":
        raise Unusable("the page is packed, which nobody asked for", for_good=False)
    lengths = answer.headers.get_all("Content-Length") or []
    if answer.chunked and not lengths:
        return bytes(body)
    if answer.chunked or len(lengths) != 1:
        raise Unusable("the site does not say clearly how long the page is, so it may be cut off", for_good=False)
    if lengths[0].strip() != str(len(body)):
        raise Unusable(f"cut off after {len(body):,} of {lengths[0]} bytes", for_good=False)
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


def results(answer: bytes, page: int = 0) -> Results:
    """The search results on the page with this number.

    Their layout is not documented, so anything unexpected is an error instead
    of an empty list.
    """
    try:
        whole = json.loads(answer)
        if whole.get("timed_out") or whole.get("_shards", {}).get("failed"):
            raise Unusable("the search did not finish, so results are missing", for_good=False)
        found = whole["hits"]["hits"]
        if not isinstance(found, list):
            raise TypeError("the hits are not a list")
        total = whole["hits"].get("total") or {}
        if not found and total.get("value", 0) > page * 100:
            raise Unusable("the search found more than it sent", for_good=False)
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
            title = source.get("file_description") or source["file_type"]
            if not isinstance(title, str):
                raise TypeError("a title is not a text")
            ciks = source["ciks"]
            if not isinstance(ciks, list) or not re.fullmatch(r"\d{1,10}", str(ciks[0]), re.ASCII):
                raise ValueError("a company number does not look like one")
            links.append((f"{ARCHIVE}/{int(ciks[0])}/{accession.replace('-', '')}/{name}", title))
        if found and not any(re.match(r"EX-\d|\d+-[KQ]|S-\d", kind) for kind in kinds):
            raise ValueError(f"no known form or exhibit among {len(found)} results")
        return Results(links, tuple(str(hit["_id"]) for hit in found))
    except (AttributeError, KeyError, TypeError, ValueError, IndexError, RecursionError) as error:
        raise ValueError(f"The search results no longer look the way this expects: {error!r}") from error
