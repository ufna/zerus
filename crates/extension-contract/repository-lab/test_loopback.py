"""Exercise the actual bounded transport, only against ephemeral test listeners."""

import os
import unittest
from unittest.mock import patch

from tuf.api.exceptions import DownloadError, DownloadHTTPError, DownloadLengthMismatchError

import loopback
from loopback import LocalFetcher, Mirror

TIMESTAMP = "/metadata/timestamp.json"
TARGET = "/targets/orbit/" + "a" * 64 + ".catalog.json"


class LoopbackTests(unittest.TestCase):
    def test_numeric_only_and_no_proxy_or_dns_even_at_bind(self):
        paths = [
            TIMESTAMP, "/metadata/1.root.json", "/metadata/3.snapshot.json",
            "/metadata/2.targets.json", "/metadata/2.orbit.json", TARGET,
        ]
        files = {path: path.encode() for path in paths}
        with (
            patch("socket.getaddrinfo", side_effect=AssertionError),
            patch("socket.getfqdn", side_effect=AssertionError),
            patch("socket.gethostbyaddr", side_effect=AssertionError),
            Mirror(files) as mirror,
            Mirror({}) as proxy,
            patch.dict(os.environ, {
                "HTTP_PROXY": proxy.origin, "http_proxy": proxy.origin,
                "ALL_PROXY": proxy.origin, "NO_PROXY": "", "no_proxy": "",
            }),
        ):
            client = LocalFetcher(mirror.origin)
            for path in paths:
                self.assertEqual(client.download_bytes(mirror.origin + path, 128), files[path])
            mirror.files = {TIMESTAMP: b"replaced"}
            self.assertEqual(client.download_bytes(mirror.origin + TIMESTAMP, 8), b"replaced")
            self.assertEqual(mirror.requests, paths + [TIMESTAMP])
            self.assertEqual(proxy.requests, [])
            self.assertEqual(client.bytes_read, sum(map(len, files.values())) + 8)

    def test_origin_and_raw_path_rejections_precede_any_connection(self):
        with Mirror({}) as mirror, patch("socket.socket.connect") as connect:
            for origin in [
                "https://127.0.0.1:8000", "http://localhost:8000", "http://127.1:8000",
                "http://[::1]:8000", "http://127.0.0.2:8000", "http://127.0.0.1",
                "http://127.0.0.1:0", "http://127.0.0.1:00080", "http://127.0.0.1:65536",
                "http://name@127.0.0.1:8000", mirror.origin + "/", mirror.origin + "?x",
            ]:
                with self.subTest(origin=origin), self.assertRaises(ValueError):
                    LocalFetcher(origin)
            client = LocalFetcher(mirror.origin)
            bad = [
                TIMESTAMP, "//127.0.0.1" + TIMESTAMP,
                mirror.origin + "@example.invalid" + TIMESTAMP,
                mirror.origin + "1" + TIMESTAMP, " " + mirror.origin + TIMESTAMP,
            ]
            bad.extend(mirror.origin + path for path in [
                "/", "/metadata/../timestamp.json", "/metadata/%74imestamp.json",
                "/metadata/../targets/orbit/catalog.json", "/metadata/1.nova.json",
                "//metadata/timestamp.json", "/metadata/1.timestamp.json",
                TIMESTAMP + "?x", TIMESTAMP + "#", TIMESTAMP + "\r\nX-Test: value",
                "/targets/orbit/other.json", "/targets/nova/catalog.json",
                "/targets/orbit/%2e%2e/catalog.json", TARGET.upper(), TARGET + "\n",
            ])
            for url in bad:
                with self.subTest(url=url), self.assertRaises(DownloadError):
                    list(client.fetch(url))
            connect.assert_not_called()
            self.assertEqual(client.requests, 0)
            self.assertEqual(mirror.requests, [])

    def test_redirect_is_never_followed_even_to_another_local_mirror(self):
        with Mirror({}) as mirror, Mirror({TIMESTAMP: b"excluded"}) as other:
            client = LocalFetcher(mirror.origin)
            mirror.redirect = (TIMESTAMP, other.origin + TIMESTAMP)
            with self.assertRaises(DownloadHTTPError) as error:
                client.download_bytes(mirror.origin + TIMESTAMP, 128)
            self.assertEqual(error.exception.status_code, 302)
            self.assertEqual(other.requests, [])
            self.assertEqual(mirror.requests, [TIMESTAMP])

    def test_missing_roots_preserve_tuf_status_and_count_towards_budget(self):
        with Mirror({}) as mirror:
            client = LocalFetcher(mirror.origin)
            url = mirror.origin + "/metadata/2.root.json"
            for _ in range(loopback.MAX_REQUESTS):
                with self.assertRaises(DownloadHTTPError) as error:
                    client.download_bytes(url, 100)
                self.assertEqual(error.exception.status_code, 404)
            with self.assertRaisesRegex(DownloadError, "budget"):
                client.download_bytes(url, 100)
            self.assertEqual(len(mirror.requests), loopback.MAX_REQUESTS)
            self.assertEqual(client.bytes_read, 0)

    def test_interrupted_file_is_rejected_without_retry(self):
        data = b"catalog" * 5000
        with Mirror({TARGET: data}) as mirror:
            mirror.cut = TARGET
            client = LocalFetcher(mirror.origin)
            with self.assertRaises(DownloadLengthMismatchError):
                client.download_bytes(mirror.origin + TARGET, len(data))
            self.assertEqual(client.bytes_read, len(data) // 2)
            self.assertEqual(mirror.requests, [TARGET])
            mirror.cut = None
            self.assertEqual(client.download_bytes(mirror.origin + TARGET, len(data)), data)

    def test_streams_with_independent_file_total_and_tuf_limits(self):
        full = b"x" * loopback.MAX_FILE_BYTES
        with Mirror({TARGET: full, TIMESTAMP: full + b"x"}) as mirror:
            client = LocalFetcher(mirror.origin)
            with self.assertRaises(DownloadLengthMismatchError):
                client.download_bytes(mirror.origin + TIMESTAMP, len(full) * 2)
            self.assertEqual(client.bytes_read, 0)
            for _ in range(loopback.MAX_TOTAL_BYTES // len(full)):
                chunks = list(client.fetch(mirror.origin + TARGET))
                self.assertGreater(len(chunks), 1)
                self.assertEqual(b"".join(chunks), full)
            with self.assertRaises(DownloadLengthMismatchError):
                client.download_bytes(mirror.origin + TARGET, len(full))
            self.assertEqual(client.bytes_read, loopback.MAX_TOTAL_BYTES)
            mirror.files = {TARGET: b"12345"}
            with self.assertRaises(DownloadLengthMismatchError):
                LocalFetcher(mirror.origin).download_bytes(mirror.origin + TARGET, 4)

    def test_connection_refusal_and_stall_as_tuf_errors(self):
        with Mirror({TARGET: b"catalog"}) as mirror:
            client = LocalFetcher(mirror.origin)
            with patch("socket.socket.connect", side_effect=ConnectionRefusedError):
                with self.assertRaises(DownloadError):
                    client.download_bytes(mirror.origin + TARGET, 32)
            mirror.stall = TARGET
            with patch.object(loopback, "REQUEST_SECONDS", 0.15):
                with self.assertRaises(DownloadError) as error:
                    client.download_bytes(mirror.origin + TARGET, 32)
            self.assertIsInstance(error.exception.__cause__, TimeoutError)
            self.assertEqual(client.requests, 2)
            self.assertEqual(mirror.requests, [TARGET])

    def test_aggregate_deadline_and_retained_request_log_are_bounded(self):
        with Mirror({TIMESTAMP: b"x"}) as mirror:
            with patch.object(loopback, "monotonic", return_value=100) as now:
                client = LocalFetcher(mirror.origin)
                now.return_value += loopback.TOTAL_SECONDS
                with self.assertRaisesRegex(DownloadError, "budget"):
                    client.download_bytes(mirror.origin + TIMESTAMP, 1)
                self.assertEqual(mirror.requests, [])
            mirror.requests = ["old"] * 128
            LocalFetcher(mirror.origin).download_bytes(mirror.origin + TIMESTAMP, 1)
            self.assertEqual(len(mirror.requests), 128)
            self.assertEqual(mirror.requests[-1], TIMESTAMP)


if __name__ == "__main__":
    unittest.main()
