"""Finds and downloads exhibits from the SEC's public filings, politely.

The SEC asks automated visitors to say who they are and to stay under ten
requests a second. This sends one request every half second, keeps every page
it has fetched, and stops at the first refusal.
"""

import hashlib
import json
import os
import re
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

SEARCH = "https://efts.sec.gov/LATEST/search-index"
ARCHIVE = "https://www.sec.gov/Archives/edgar/data"
PAUSE_SECONDS = 0.5
MAX_BYTES = 8_000_000


class Refused(Exception):
    """The site, or a rule of our own, says stop."""


class Fetcher:
    def __init__(self, cache: Path, contact: str | None = None) -> None:
        contact = contact if contact is not None else os.environ.get("SEC_CONTACT", "")
        if not re.fullmatch(r"[^@\s]+@[^@\s]+\.[^@\s]+", contact):
            raise Refused("Set SEC_CONTACT to an email address first. The SEC asks automated visitors for one.")
        self._agent = f"lease-pile/0.1 ({contact})"
        self._cache = cache
        self._last = 0.0

    def get(self, url: str) -> bytes:
        kept = self._cache / hashlib.sha256(url.encode()).hexdigest()
        if kept.exists():
            return kept.read_bytes()
        time.sleep(max(0.0, self._last + PAUSE_SECONDS - time.monotonic()))
        request = urllib.request.Request(url, headers={"User-Agent": self._agent})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                body = response.read(MAX_BYTES + 1)
        except urllib.error.HTTPError as error:
            if error.code in (403, 429):
                raise Refused(f"The site answered {error.code}. Stop, and try again later.") from error
            raise
        finally:
            self._last = time.monotonic()
        if len(body) > MAX_BYTES:
            raise ValueError(f"{url} is larger than {MAX_BYTES} bytes")
        self._cache.mkdir(parents=True, exist_ok=True)
        kept.write_bytes(body)
        return body


def search_url(page: int) -> str:
    query = {"q": '"office lease" "premises" "landlord"', "forms": "8-K,10-Q,10-K,S-1", "from": page * 100}
    return f"{SEARCH}?{urllib.parse.urlencode(query)}"


def exhibits(answer: bytes) -> list[tuple[str, str]]:
    """Exhibit links and titles from one page of search results.

    The layout of these results is not documented, so anything unexpected is an
    error instead of an empty list.
    """
    try:
        found = json.loads(answer)["hits"]["hits"]
        rows = [(hit["_id"], hit["_source"]) for hit in found]
        links = []
        for identity, source in rows:
            accession, name = identity.split(":", 1)
            if not str(source["file_type"]).upper().startswith("EX-10"):
                continue
            if not re.fullmatch(r"[\w.-]+\.html?", name, re.I) or not re.fullmatch(r"[\d-]+", accession):
                continue
            company = int(source["ciks"][0])
            title = str(source.get("file_description") or source["file_type"])
            links.append((f"{ARCHIVE}/{company}/{accession.replace('-', '')}/{name}", title))
        return links
    except (KeyError, TypeError, ValueError, IndexError) as error:
        raise ValueError(f"The search results no longer look the way this expects: {error!r}") from error
