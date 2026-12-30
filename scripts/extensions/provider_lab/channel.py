"""Private, bounded channel for the two trusted lab fixtures. No live operations."""

from hashlib import sha256
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time

if __name__ != "__main__":
    if __package__:
        from .lab import EFFECTS
    else:
        from lab import EFFECTS

MAX_BYTES = 4096
VIEW_BYTES = 65536
DISPLAY_METHODS = ("view", "command", "outcome", "groups")
METHODS = DISPLAY_METHODS + ("migrate", "notify")
MAX_CALLS = 4
SECONDS = 5


class ProtocolError(Exception):
    pass


class UnsupportedMethod(ProtocolError):
    """The worker explicitly reported that it did not invoke this method."""


def _unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ProtocolError("duplicate key")
    return result


def _reject_float(_):
    raise ProtocolError("integer values only")


def _send(pipe, payload, limit=MAX_BYTES):
    raw = json.dumps(payload, allow_nan=False, ensure_ascii=False).encode()
    if len(raw) > limit:
        raise ProtocolError("frame size")
    pipe.sendall(len(raw).to_bytes(4, "big") + raw)


def _receive(pipe, deadline=None, limit=MAX_BYTES):
    def exact(n):
        data = bytearray()
        while len(data) < n:
            if deadline is not None:
                left = deadline - time.monotonic()
                if left <= 0:
                    raise TimeoutError("step deadline")
                pipe.settimeout(left)
            part = pipe.recv(n - len(data))
            if not part:
                raise EOFError("channel closed")
            data.extend(part)
        return data

    n = int.from_bytes(exact(4), "big")
    if not 0 < n <= limit:
        raise ProtocolError("frame size")
    try:
        msg = json.loads(exact(n).decode(), object_pairs_hook=_unique,
                         parse_float=_reject_float, parse_constant=_reject_float)
    except (ValueError, RecursionError) as error:
        raise ProtocolError("invalid JSON") from error
    if type(msg) is not dict:
        raise ProtocolError("invalid envelope")
    return msg


def _serve():
    if os.name == "posix":
        import fcntl
        # Held until process exit, including if the supervising process dies.
        state = os.open(".", os.O_RDONLY)
        fcntl.flock(state, fcntl.LOCK_EX | fcntl.LOCK_NB)
    # Only the child loads the staged module. No package metadata on this wire.
    spec = importlib.util.spec_from_file_location("fixture", Path(__file__).with_name("fixture.py"))
    fixture = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fixture)
    with socket.socket(fileno=0) as pipe:
        while True:
            frame = _receive(pipe)
            token = frame["step"]
            if "method" in frame:
                # UI and lifecycle calls run without a host operation port.
                method = frame["method"]
                if method not in METHODS:
                    raise ProtocolError("method")
                version = getattr(fixture, "API", {}).get(method)
                if type(version) is not int or version != 1 or not callable(getattr(fixture, method, None)):
                    _send(pipe, {"step": token, "unsupported": method})
                    continue
                report = getattr(fixture, method)(Path("checkpoint"), frame["event"])
                _send(pipe, {"step": token, "done": report}, VIEW_BYTES)
                continue

            def call(request):
                _send(pipe, {"step": token, "call": request})
                return _receive(pipe)

            # Only a trusted parent can choose the session contract. A plain
            # simulator step can never implicitly acquire a live port.
            if frame.get("contract") == "session/1":
                if not callable(getattr(fixture, "native_step", None)):
                    _send(pipe, {"step": token, "unsupported": "session/1"})
                    continue
                report = fixture.native_step(Path("checkpoint"), call)
            else:
                report = fixture.step(Path("checkpoint"), call)
            _send(pipe, {"step": token, "done": report})


def _command(code, state, isolate, *, read_only=False):
    if not isolate:
        if read_only:
            raise ProtocolError("read-only state requires isolation")
        return [sys.executable, "-ISB", str(code / "channel.py")]
    if sys.platform != "linux" or not Path("/usr/bin/bwrap").is_file():
        raise ProtocolError("Linux isolation unavailable")
    multiarch = "usr/lib/x86_64-linux-gnu"
    lib64 = multiarch if Path("/" + multiarch, "ld-linux-x86-64.so.2").is_file() else "usr/lib"
    return [
        "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns",
        "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--clearenv",
        "--ro-bind", "/usr/bin/python3", "/usr/bin/python3",
        "--ro-bind", "/usr/lib", "/usr/lib", "--symlink", "usr/lib", "/lib",
        "--symlink", lib64, "/lib64", "--ro-bind", str(code), "/kit",
        "--ro-bind" if read_only else "--bind", str(state), "/state",
        "--remount-ro", "/", "--chdir", "/state",
        "/usr/bin/python3", "-ISB", "/kit/channel.py",
    ]


def _step(pipe, dispatch, effects, *, native=False):
    token = secrets.token_hex(16)
    deadline = time.monotonic() + SECONDS
    pipe.settimeout(SECONDS)
    _send(pipe, {"step": token, "contract": "session/1"} if native else {"step": token})
    for index in range(MAX_CALLS + 1):
        message = _receive(pipe, deadline)
        if message.get("step") != token:
            raise ProtocolError("stale step")
        if native and message == {"step": token, "unsupported": "session/1"}:
            raise ProtocolError("unsupported session/1")
        if set(message) == {"step", "done"} and type(message["done"]) is dict:
            return message["done"]
        if (index >= MAX_CALLS or set(message) != {"step", "call"}
                or type(message["call"]) is not dict):
            raise ProtocolError("invalid call")
        request = message["call"]
        if request.get("op") in EFFECTS:
            if effects:
                raise ProtocolError("second effect")
            effects.append(request)
        _send(pipe, dispatch(request))
    raise ProtocolError("step limit")


class Worker:
    """One child per installation. The parent chooses the grant before spawn."""

    def __init__(self, host, root, generation, fixture, isolate, *, state_dir=None, read_only=False):
        with fixture.open("rb") as source:
            program = source.read(65537)
        grant = host.active(generation)
        if not grant or len(program) > 65536 or sha256(program).hexdigest() != grant["digest"]:
            raise ProtocolError("unapproved fixture")
        self.generation = generation
        self.read_only = read_only
        state = root.resolve() / generation if state_dir is None else state_dir
        state.mkdir(mode=0o700, exist_ok=True)
        if state.is_symlink() or not state.is_dir():
            raise ProtocolError("state directory")
        self.kit = tempfile.TemporaryDirectory(dir=root)
        self.pipe, child = socket.socketpair()
        with child:
            try:
                code = Path(self.kit.name).resolve()
                (code / "fixture.py").write_bytes(program)
                (code / "channel.py").write_bytes(Path(__file__).read_bytes())
                self.process = subprocess.Popen(
                    _command(code, state, isolate, read_only=read_only), cwd=state, env={}, close_fds=True,
                    stdin=child, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
            except BaseException:
                self.pipe.close()
                self.kit.cleanup()
                raise

    def step(self, host, effects, *, native=False):
        try:
            if self.read_only or not host.active(self.generation):
                raise ProtocolError("inactive installation")
            return _step(self.pipe, host.connect(self.generation), effects, native=native)
        except BaseException:
            self.close()
            raise

    def invoke(self, host, method, event):
        """One pure protocol round trip. A callback frame is never dispatched."""
        try:
            if (method not in METHODS or (method == "groups") != self.read_only
                    or not host.active(self.generation)):
                raise ProtocolError("inactive or invalid method")
            token = secrets.token_hex(16)
            deadline = time.monotonic() + SECONDS
            self.pipe.settimeout(SECONDS)
            _send(self.pipe, {"step": token, "method": method, "event": event})
            frame = _receive(self.pipe, deadline, VIEW_BYTES)
            if frame == {"step": token, "unsupported": method}:
                raise UnsupportedMethod(f"unsupported {method}/1")
            if (set(frame) != {"step", "done"} or frame["step"] != token
                    or type(frame["done"]) is not dict or not host.active(self.generation)):
                raise ProtocolError("invalid or expired response")
            return frame["done"]
        except BaseException:
            self.close()
            raise

    def close(self):
        self.pipe.close()
        try:
            self.process.wait(timeout=1)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=3)
        self.kit.cleanup()


if __name__ == "__main__":
    try:
        _serve()
    except EOFError:
        pass
