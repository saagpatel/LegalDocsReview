import contextlib
import gc
import http.client
import json
import socket
import ssl
import tempfile
import threading
import time
import unittest
import warnings
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from unittest import mock

from lease_pile import fetch
from lease_pile.fetch import Fetcher, Refused, Unusable

CONTACT = "someone@example.test"
LIMITS = (fetch.PAUSE_SECONDS, fetch.WAIT_SECONDS, fetch.PAGE_SECONDS, fetch.MAX_BYTES)


class Site(BaseHTTPRequestHandler):
    """A stand-in for the SEC on this computer. `answers` maps a path to what it does."""

    answers: dict = {}
    asked: list = []

    def do_GET(self) -> None:
        self.asked.append((time.monotonic(), self.path, self.headers["User-Agent"]))
        self.answers[self.path](self)

    def log_message(self, *_: object) -> None:
        pass


def page(body: bytes, status: int = 200, promised: int | None = None, **headers: str):
    def answer(site: Site) -> None:
        site.send_response(status)
        site.send_header("Content-Length", str(len(body) if promised is None else promised))
        for name, value in headers.items():
            site.send_header(name, value)
        site.end_headers()
        site.wfile.write(body)

    return answer


def raw(answer: bytes):
    return lambda site: site.wfile.write(answer)


def drip(start: bytes, rest: bytes, pause: float = 0.05):
    """Sends `start` at once and then `rest` letter by letter."""

    def answer(site: Site) -> None:
        with contextlib.suppress(OSError):  # the visitor leaves, as it should
            site.wfile.write(start)
            for letter in rest:
                time.sleep(pause)
                site.wfile.write(bytes([letter]))

    return answer


HEAD = b"HTTP/1.1 200 OK\r\n"


class Fetching(unittest.TestCase):
    def setUp(self) -> None:
        Site.answers, Site.asked = {}, []
        self.server = HTTPServer(("127.0.0.1", 0), Site)
        threading.Thread(target=self.server.serve_forever, args=(0.01,), daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.cache = Path(folder.name) / "pages"
        self.fetcher = Fetcher(self.cache, CONTACT)
        self.addCleanup(self.fetcher.close)
        # Same code path, but to this computer and without the lock on the address.
        self.fetcher._connect = self.here
        for name, value in (("PAUSE_SECONDS", 0.1), ("WAIT_SECONDS", 2)):
            patch = mock.patch.object(fetch, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def here(self, host: str) -> http.client.HTTPConnection:
        self.assertIn(host, fetch.HOSTS)
        return http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=fetch.WAIT_SECONDS)

    def get(self, path: str) -> bytes:
        return self.fetcher.get(f"https://www.sec.gov{path}")

    def kept(self) -> list[Path]:
        return [path for path in self.cache.iterdir() if path.name != "in-use.lock"]

    def test_it_names_itself_waits_its_turn_and_asks_once_for_each_page(self) -> None:
        Site.answers = {"/a": page(b"A"), "/b": page(b"B")}
        self.assertEqual([self.get(p) for p in ("/a", "/b", "/a")], [b"A", b"B", b"A"])
        (first, _, agent), (second, _, _) = Site.asked
        self.assertEqual(agent, f"lease-pile/0.1 ({CONTACT})")
        self.assertGreaterEqual(second - first, 0.09)

    def test_a_search_is_made_every_time(self) -> None:
        url = fetch.search_url(0)
        path = url.removeprefix("https://efts.sec.gov")
        for found in (b"old", b"new"):
            Site.answers = {path: page(found)}
            self.assertEqual(self.fetcher.get(url), found)
        self.assertEqual(self.kept(), [])

    def test_a_redirect_is_not_followed(self) -> None:
        for status, for_good in ((301, True), (302, False), (303, False), (307, False), (308, True)):
            Site.asked.clear()
            Site.answers = {"/a": page(b"", status, Location="/b"), "/b": page(b"B")}
            with self.assertRaises(Unusable) as caught:
                self.get("/a")
            self.assertEqual(caught.exception.for_good, for_good, status)
            self.assertEqual([path for _, path, _ in Site.asked], ["/a"])

    def test_only_whole_pages_are_kept(self) -> None:
        Site.answers = {"/a": page(b"x" * 300, promised=1000)}
        with self.assertRaisesRegex(Unusable, "300 of 1000") as caught:
            self.get("/a")
        self.assertFalse(caught.exception.for_good)
        self.assertEqual(self.kept(), [])
        Site.answers = {"/a": page(b"whole")}
        with mock.patch.object(Path, "replace", side_effect=KeyboardInterrupt), self.assertRaises(KeyboardInterrupt):
            self.get("/a")
        self.assertEqual(self.get("/a"), b"whole")
        self.assertEqual(len(Site.asked), 3, "the half written file must not be used")

    def test_large_pages_are_given_up(self) -> None:
        Site.answers = {"/big": page(b"x" * 200_000)}
        with mock.patch.object(fetch, "MAX_BYTES", 100_000), self.assertRaisesRegex(Unusable, "larger") as caught:
            self.get("/big")
        self.assertTrue(caught.exception.for_good)

    def test_one_clock_runs_for_headers_and_page(self) -> None:
        slow = {
            "headers": drip(HEAD, b"X-Slow: " + b"x" * 100),
            "page": drip(HEAD + b"Content-Length: 100\r\n\r\n", b"x" * 100),
            "chunks": drip(HEAD + b"Transfer-Encoding: chunked\r\n\r\n64\r\n", b"x" * 100),
            "closing": drip(HEAD + b"Connection: close\r\nContent-Length: 100\r\n\r\n", b"x" * 100),
            "old": drip(b"HTTP/1.0 200 OK\r\nContent-Length: 100\r\n\r\n", b"x" * 100),
            "end": drip(HEAD + b"Content-Length: 5\r\n\r\nfour", b"!", pause=0.8),
        }
        for name, answer in slow.items():
            self.again()
            Site.answers = {"/a": answer, "/b": page(b"B")}
            began = time.monotonic()
            with self.subTest(name), mock.patch.object(fetch, "PAGE_SECONDS", 0.4):
                with self.assertRaisesRegex(Unusable, "not here") as caught:
                    self.get("/a")
                self.assertLess(time.monotonic() - began, 1.0)
            self.assertFalse(caught.exception.for_good)
            self.assertEqual(self.kept(), [])

    def test_a_slow_connection_does_not_stop_the_clock(self) -> None:
        def slowly(host: str) -> http.client.HTTPConnection:
            connection = self.here(host)
            connect = connection.connect
            connection.connect = lambda: (time.sleep(0.5), connect())  # type: ignore[method-assign]
            return connection

        self.fetcher._connect = slowly
        for name, answer in {"slow": drip(HEAD + b"Content-Length: 100\r\n\r\n", b"x" * 100), "quick": page(b"whole")}.items():
            Site.answers = {"/a": answer}
            began = time.monotonic()
            with self.subTest(name), mock.patch.object(fetch, "PAGE_SECONDS", 0.2), self.assertRaisesRegex(Unusable, "not here"):
                self.get("/a")
            self.assertLess(time.monotonic() - began, 1.2)
            self.assertEqual(self.kept(), [])

    def test_nothing_is_left_running_or_open(self) -> None:
        before = threading.active_count()
        opened = []

        def remember(host: str) -> http.client.HTTPConnection:
            opened.append(self.here(host))
            return opened[-1]

        self.fetcher._connect = remember
        Site.answers = {"/a": page(b"A"), "/b": page(b"", 500), "/c": raw(b"nonsense\r\n\r\n")}
        with warnings.catch_warnings():
            warnings.simplefilter("error", ResourceWarning)
            self.get("/a")
            for path in ("/b", "/c"):
                with self.assertRaises(Unusable):
                    self.get(path)
            gc.collect()
        self.assertEqual([one.sock for one in opened], [None] * 3)
        self.assertEqual(threading.active_count(), before)

    def test_the_real_connection_wants_a_valid_certificate(self) -> None:
        trust = ssl.create_default_context()
        self.assertEqual((trust.verify_mode, trust.check_hostname), (ssl.CERT_REQUIRED, True))
        fake = mock.Mock()
        with mock.patch("ssl.create_default_context", return_value=fake) as default, mock.patch("socket.create_connection"):
            fetch.Connection("www.sec.gov", timeout=2).connect()
        default.assert_called_once_with()
        self.assertEqual(fake.wrap_socket.call_args.kwargs["server_hostname"], "www.sec.gov")
        self.assertEqual(fake.method_calls[0][0], "wrap_socket", "nothing about the trust is changed")

    def test_the_clock_runs_for_the_handshake_too(self) -> None:
        with socket.create_server(("127.0.0.1", 0)) as silent:
            self.fetcher._connect = lambda _: fetch.Connection("127.0.0.1", silent.getsockname()[1], timeout=2)
            began = time.monotonic()
            with mock.patch.object(fetch, "PAGE_SECONDS", 0.3), self.assertRaisesRegex(Unusable, "not here"):
                self.get("/a")
            self.assertLess(time.monotonic() - began, 1.0)

    def test_the_real_connection_goes_to_the_site_itself(self) -> None:
        connection = Fetcher(self.cache / "other", CONTACT)
        self.addCleanup(connection.close)
        real = connection._connect("www.sec.gov")
        self.assertIsInstance(real, fetch.Connection)
        self.assertEqual((real.host, real.port, real.timeout), ("www.sec.gov", 443, 2))

    def test_a_page_has_to_show_that_it_is_whole(self) -> None:
        for name, answer in {
            "no length": raw(HEAD + b"\r\nhalf of a lease"),
            "empty": page(b""),
            "empty chunks": raw(HEAD + b"Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
            "length and chunks": raw(HEAD + b"Content-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhalf\r\n0\r\n\r\n"),
            "two lengths": raw(HEAD + b"Content-Length: 4\r\nContent-Length: 9\r\n\r\nhalf"),
            "packed": page(b"half", **{"Content-Encoding": "gzip"}),
            "cut between chunks": raw(HEAD + b"Transfer-Encoding: chunked\r\n\r\n4\r\nhalf\r\n"),
            "cut inside a chunk": raw(HEAD + b"Transfer-Encoding: chunked\r\n\r\n9\r\nhalf"),
        }.items():
            Site.answers = {"/a": answer}
            with self.subTest(name), self.assertRaises(Unusable) as caught:
                self.get("/a")
            self.assertFalse(caught.exception.for_good)
            self.assertEqual(self.kept(), [])
        Site.answers = {"/a": raw(HEAD + b"Transfer-Encoding: chunked\r\n\r\n4\r\nhalf\r\n5\r\n more\r\n0\r\n\r\n")}
        self.assertEqual(self.get("/a"), b"half more")

    def again(self) -> None:
        """Like a new run on the same folder."""
        self.fetcher.close()
        self.fetcher = Fetcher(self.cache, CONTACT)
        self.fetcher._connect = self.here
        self.addCleanup(self.fetcher.close)

    def test_a_refusal_ends_the_whole_run(self) -> None:
        for refusal in (page(b"", 403), page(b"", 429), page(b"Undeclared\r\n   Automated Tool"), page(b"request rate threshold exceeded")):
            self.again()
            Site.asked.clear()
            Site.answers = {"/kept": page(b"K"), "/a": refusal, "/b": page(b"B")}
            self.get("/kept")
            with ThreadPoolExecutor(3) as pool:
                calls = [pool.submit(self.get, path) for path in ("/a", "/a", "/a")]
            for call in calls:
                self.assertIsInstance(call.exception(), Refused)
            with self.assertRaises(Refused):
                self.get("/b")
            self.assertEqual([path for _, path, _ in Site.asked if path != "/kept"], ["/a"])
            self.assertEqual(self.get("/kept"), b"K", "what is here can still be read")

    def test_a_block_notice_counts_wherever_it_stands(self) -> None:
        notice = b"<h1>Request Rate Threshold Exceeded</h1>"

        halves = drip(HEAD + b"Content-Length: 9999\r\n\r\n" + b"x" * 9000 + notice[:20], notice[20:], pause=0.01)
        for answer in (page(notice, 503), page(notice, 206), page(b"x" * 100_000 + notice), page(notice, 503, promised=9999), page(notice, 404), halves):
            self.again()
            Site.answers = {"/a": answer}
            with self.assertRaises(Refused):
                self.get("/a")
            self.assertEqual(self.kept(), [])

    def test_other_errors_only_cost_one_page(self) -> None:
        for answer in (b"not a web answer\r\n\r\n", b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\nhi", HEAD + b"Content-Length: " + b"9" * 5000 + b"\r\n\r\nhi"):
            Site.answers = {"/a": raw(answer)}
            with self.assertRaises(Unusable):
                self.get("/a")
        for status, for_good in ((404, True), (410, True), (500, False), (503, False)):
            for answer in (page(b"", status), page(b"cut", status, promised=99)):
                Site.answers = {"/a": answer}
                with self.assertRaisesRegex(Unusable, str(status)) as caught:
                    self.get("/a")
                self.assertEqual(caught.exception.for_good, for_good, status)
                self.assertNotIn(CONTACT, str(caught.exception))
        self.server.shutdown()
        self.server.server_close()
        with self.assertRaisesRegex(Unusable, "connection failed") as caught:
            self.get("/a")
        self.assertFalse(caught.exception.for_good)
        self.assertEqual(self.kept(), [])

    def test_a_part_of_a_page_is_not_the_page(self) -> None:
        part = {"Content-Range": "bytes 0-2/100"}
        Site.answers = {"/a": page(b"abc", 206, **part)}
        with self.assertRaisesRegex(Unusable, "206") as caught:
            self.get("/a")
        self.assertFalse(caught.exception.for_good)
        self.assertEqual(self.kept(), [])
        Site.answers = {"/a": page(b"x" * 100)}
        self.assertEqual(len(self.get("/a")), 100)

    def test_calls_at_the_same_time_wait_for_each_other(self) -> None:
        Site.answers = {f"/{n}": page(b"x") for n in range(4)}
        with ThreadPoolExecutor(8) as pool:
            got = list(pool.map(self.get, [f"/{n % 4}" for n in range(8)]))
        self.assertEqual(got, [b"x"] * 8)
        times = [at for at, _, _ in Site.asked]
        self.assertEqual(len(times), 4)
        self.assertTrue(all(b - a >= 0.09 for a, b in zip(times, times[1:], strict=False)), times)

    def test_a_second_run_on_the_same_folder_is_refused(self) -> None:
        with self.assertRaisesRegex(Refused, "Another run"):
            Fetcher(self.cache, CONTACT)

        def slow(site: Site) -> None:
            time.sleep(0.3)
            page(b"whole")(site)

        Site.answers = {"/a": slow}
        with ThreadPoolExecutor(1) as pool:
            call = pool.submit(self.get, "/a")
            while not Site.asked:
                time.sleep(0.01)
            self.fetcher.close()
            self.assertEqual(len(self.kept()), 1, "closing waits for the page that is on its way")
        self.assertEqual(call.result(), b"whole")
        Fetcher(self.cache, CONTACT).close()
        with self.assertRaisesRegex(Refused, "closed"):
            self.get("/a")

    def test_the_next_run_keeps_the_pace_too(self) -> None:
        Site.answers = {"/a": page(b"A"), "/b": page(b"B")}
        self.get("/a")
        self.again()
        self.get("/b")
        (first, _, _), (second, _, _) = Site.asked
        self.assertGreaterEqual(second - first, 0.09)

    def test_it_visits_nobody_else(self) -> None:
        for url in ("https://example.test/a", "http://www.sec.gov/a", "https://www.sec.gov.example.test/a", "file:///etc/hosts"):
            with self.assertRaises(ValueError):
                self.fetcher.get(url)
        self.assertEqual(Site.asked, [])

    def test_nothing_starts_without_a_contact(self) -> None:
        with mock.patch.dict("os.environ", {}, clear=True):
            for contact in (None, "", "nobody", "two words@example.test\n", "\u0142ukasz@example.test", "some\x01one@example.test"):
                with self.subTest(contact), self.assertRaisesRegex(Refused, "SEC_CONTACT"):
                    Fetcher(self.cache / "other", contact)

    def test_the_documented_pace(self) -> None:
        self.assertEqual(LIMITS, (0.5, 30, 120, 8_000_000))


def hit(name: str, kind: str) -> dict:
    source = {"file_type": kind, "ciks": ["0000012345"], "file_description": "OFFICE LEASE"}
    return {"_id": f"0001234567-20-000123:{name}", "_source": source}


def answer(*rows: dict) -> bytes:
    return json.dumps({"hits": {"hits": rows}}).encode()


class Searching(unittest.TestCase):
    def test_contracts_become_links(self) -> None:
        got = fetch.results(answer(hit("a.htm", "EX-10.2"), hit("b.pdf", "EX-10.3"), hit("c.htm", "EX-99"), hit("../d.htm", "EX-10"), hit("leas\u00e9.htm", "EX-10"), hit("x.htm", "EX-101.INS")))
        self.assertEqual(got.links, [(f"{fetch.ARCHIVE}/12345/000123456720000123/a.htm", "OFFICE LEASE")])
        self.assertEqual(len(got.rows), 6)

    def test_a_page_without_contracts_is_not_the_end(self) -> None:
        got = fetch.results(answer(hit("c.htm", "EX-99.1")))
        self.assertEqual((got.links, len(got.rows)), ([], 1))
        self.assertEqual(len(fetch.results(answer(hit("k.htm", "10-K"))).rows), 1)
        self.assertEqual(fetch.results(answer()).rows, ())

    def test_a_search_that_did_not_finish_is_not_the_end(self) -> None:
        for sign in ({"timed_out": True}, {"_shards": {"failed": 1}}):
            for rows in ([], [hit("a.htm", "EX-10.1")]):
                with self.assertRaises(Unusable) as caught:
                    fetch.results(json.dumps({**sign, "hits": {"hits": rows}}).encode())
                self.assertFalse(caught.exception.for_good)
        fine = {"timed_out": False, "_shards": {"failed": 0}, "hits": {"hits": []}}
        self.assertEqual(fetch.results(json.dumps(fine).encode()).rows, ())

    def test_fewer_results_than_announced_are_not_the_end(self) -> None:
        def empty(total: int) -> bytes:
            return json.dumps({"hits": {"total": {"value": total}, "hits": []}}).encode()

        with self.assertRaisesRegex(Unusable, "more than it sent"):
            fetch.results(empty(500))
        with self.assertRaises(Unusable):
            fetch.results(empty(201), page=2)
        for total, number in ((0, 0), (200, 2), (150, 3)):
            self.assertEqual(fetch.results(empty(total), page=number).rows, ())

    def test_a_changed_layout_is_an_error(self) -> None:
        for ciks in ("0000012345", [], ["x"], [None], ["1/2"], ["-5"], ["12345678901"]):
            row = hit("a.htm", "EX-10")
            row["_source"]["ciks"] = ciks
            with self.assertRaises(ValueError):
                fetch.results(answer(row))
        for name, value in (("file_type", ["EX-10.1"]), ("file_type", None), ("_id", "a/b:y.htm"), ("_id", "0001234567-20-000123")):
            row = hit("a.htm", "EX-10.1")
            (row if name == "_id" else row["_source"])[name] = value
            with self.assertRaises(ValueError):
                fetch.results(answer(hit("k.htm", "10-K"), row))
        number = {"_id": 7, "_source": {"file_type": "EX-10", "ciks": ["1"]}}
        for changed in (b"<html>", b"[" * 200_000, b"[]", answer({**hit("a.htm", "EX-10"), "_source": {**hit("a.htm", "EX-10")["_source"], "file_description": ["A"]}}), b"{}", b'{"hits": {"hits": {}}}', answer({"_id": "x"}), answer(number), answer(hit("a.htm", "Exhibit 10.1"))):
            with self.assertRaises(ValueError):
                fetch.results(changed)

    def test_each_page_starts_where_the_last_one_ended(self) -> None:
        self.assertIn("from=0", fetch.search_url(0))
        self.assertIn("from=200", fetch.search_url(2))


if __name__ == "__main__":
    unittest.main()
