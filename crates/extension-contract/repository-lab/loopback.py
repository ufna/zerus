"""One-shot TUF lab transport and in-memory mirror, restricted to IPv4 loopback."""

import re
import socket
import threading
from collections.abc import Iterator
from contextlib import closing
from http.client import HTTPConnection, HTTPException, HTTPResponse
from http.server import BaseHTTPRequestHandler
from socketserver import TCPServer
from time import monotonic

from tuf.api.exceptions import DownloadError, DownloadHTTPError, DownloadLengthMismatchError
from tuf.ngclient.fetcher import FetcherInterface

_HOST = "127.0.0.1"
_ORIGIN = re.compile(r"http://127\.0\.0\.1:([1-9][0-9]{0,4})")
_PATH = re.compile(
    r"/metadata/(?:timestamp|(?:[1-9][0-9]{0,9}\.)?(?:root|snapshot|targets|orbit))\.json"
    r"|/targets/orbit/(?:[0-9a-f]{64}\.)?catalog\.json"
)
MAX_REQUESTS = 32
MAX_FILE_BYTES = 256 << 10
MAX_TOTAL_BYTES = 2 << 20
REQUEST_SECONDS = 1.0
TOTAL_SECONDS = 10.0
_CHUNK = 16 << 10


class _DeadlineSocket(socket.socket):
    """Bound even a status line or header delivered one byte at a time."""

    def __init__(self, deadline: float):
        super().__init__(socket.AF_INET, socket.SOCK_STREAM)
        self.deadline = deadline

    def arm(self) -> None:
        left = self.deadline - monotonic()
        if left <= 0:
            raise TimeoutError("Loopback request expired")
        self.settimeout(left)

    def recv_into(self, *args):
        # HTTPResponse reads headers and the body through socket.makefile().
        self.arm()
        return super().recv_into(*args)


class LocalFetcher(FetcherInterface):
    """A single updater's budget. No URL resolution, redirects or proxy lookup."""

    def __init__(self, origin: str):
        match = _ORIGIN.fullmatch(origin)
        if not match or int(match[1]) > 65535:
            raise ValueError("Expected an explicit IPv4 loopback origin")
        self._origin = origin
        self._port = int(match[1])
        self.requests = 0
        self.bytes_read = 0
        self._deadline = monotonic() + TOTAL_SECONDS

    def _fetch(self, url: str) -> Iterator[bytes]:
        # Match the raw spelling before handing anything to an HTTP library.
        path = url[len(self._origin):]
        if not url.startswith(self._origin) or not _PATH.fullmatch(path):
            raise DownloadError("Outside the loopback repository")
        return self._stream(path)

    def _stream(self, path: str) -> Iterator[bytes]:
        now = monotonic()
        if self.requests >= MAX_REQUESTS or now >= self._deadline:
            raise DownloadError("Loopback fetch budget exhausted")
        self.requests += 1  # Includes missing next roots, interrupts and refusals.
        deadline = min(now + REQUEST_SECONDS, self._deadline)
        try:
            # Even socket.create_connection() does a getaddrinfo lookup.
            with closing(HTTPConnection(_HOST, self._port)) as connection:
                sock = _DeadlineSocket(deadline)
                connection.sock = sock
                sock.arm()
                sock.connect((_HOST, self._port))
                sock.arm()
                connection.request("GET", path, headers={"Connection": "close"})
                with connection.getresponse() as response:
                    yield from self._body(response, deadline)
        except (OSError, HTTPException) as exc:
            # FetcherInterface.fetch() only wraps errors raised before iteration.
            raise DownloadError("Loopback transfer failed") from exc

    def _body(self, response: HTTPResponse, deadline: float) -> Iterator[bytes]:
        if response.status != 200:
            # In particular the updater uses a 404 to stop rotating roots.
            raise DownloadHTTPError("Loopback mirror response", response.status)
        lengths = response.headers.get_all("Content-Length", [])
        if (
            len(lengths) != 1
            or not re.fullmatch(r"[0-9]{1,9}", lengths[0])
            or "Transfer-Encoding" in response.headers
            or "Content-Encoding" in response.headers
        ):
            raise DownloadError("Expected a single fixed-length identity body")
        remaining = int(lengths[0])
        if remaining > MAX_FILE_BYTES or self.bytes_read + remaining > MAX_TOTAL_BYTES:
            raise DownloadLengthMismatchError("Loopback byte budget exceeded")
        while remaining:
            if monotonic() >= deadline:
                raise DownloadError("Loopback request expired")
            chunk = response.read1(min(_CHUNK, remaining))
            if not chunk:
                raise DownloadLengthMismatchError("Interrupted loopback transfer")
            if self.bytes_read + len(chunk) > MAX_TOTAL_BYTES:
                raise DownloadLengthMismatchError("Loopback byte budget exceeded")
            self.bytes_read += len(chunk)
            remaining -= len(chunk)
            yield chunk


class Mirror:
    """Replace files between steps. Fault switches match one exact path."""

    def __init__(self, files: dict[str, bytes]):
        self.files = files
        self.requests: list[str] = []
        self.cut: str | None = None
        self.stall: str | None = None
        self.redirect: tuple[str, str] | None = None
        self._stop = threading.Event()

    def connection(self, bootstrap: bytes, publisher_key: str) -> dict:
        return {
            "schema": 1,
            "port": self._server.server_address[1],
            "bootstrap": bootstrap.hex(),
            "publisherKey": publisher_key,
        }

    def __enter__(self):
        mirror = self

        class Handler(BaseHTTPRequestHandler):
            timeout = REQUEST_SECONDS

            def log_message(self, *args):
                pass

            def do_GET(self):
                path = self.path
                mirror.requests.append(path[:160])
                del mirror.requests[:-128]
                data = mirror.files.get(path) if _PATH.fullmatch(path) else None
                if mirror.redirect and mirror.redirect[0] == path:
                    self.send_response(302)
                    self.send_header("Location", mirror.redirect[1])
                    data = None
                else:
                    self.send_response(404 if data is None else 200)
                self.send_header("Content-Length", str(len(data) if data else 0))
                self.end_headers()
                if not data:
                    return
                if mirror.stall == path:
                    mirror._stop.wait(2)
                    return
                if mirror.cut == path:
                    data = data[:len(data) // 2]
                try:
                    self.wfile.write(data)
                except (BrokenPipeError, ConnectionResetError):
                    pass  # The client can refuse an oversized response early.

        # HTTPServer performs a reverse lookup at bind time. TCPServer can
        # serve the same request handler directly on the numeric address.
        self._server = TCPServer((_HOST, 0), Handler)
        self.origin = f"http://{_HOST}:{self._server.server_address[1]}"
        self._thread = threading.Thread(
            target=self._server.serve_forever, args=(0.02,), daemon=True
        )
        self._thread.start()
        return self

    def __exit__(self, *exc):
        self._stop.set()
        self._server.shutdown()
        self._server.server_close()
        self._thread.join()
