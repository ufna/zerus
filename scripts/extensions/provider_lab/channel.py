"""Private, bounded channel for trusted modules. Only a host can attach a port."""

from hashlib import sha256
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import sys
import tempfile
import time

if __name__ != "__main__":
    if __package__:
        from .protocol import EFFECTS
    else:
        from protocol import EFFECTS

MAX_BYTES = 4096
# Only an opted-in snapshot can report up to 64 acquired source slots.
SNAPSHOT_BYTES = 16384
DOCUMENT_BYTES = 65536
# Page commands and session sends/receipts can carry a document. Quotes, backslashes
# and the three permitted line/spacing controls need two bytes in JSON.
COMMAND_BYTES = MAX_BYTES + 2 * DOCUMENT_BYTES
VIEW_BYTES = 65536
PROGRAM_BYTES = 64 * 1024
SESSION_PROGRAM_BYTES = 512 * 1024
SESSION_TARGETS = 16
DESKTOP_METHODS = ("view", "command", "outcome")
DISPLAY_METHODS = DESKTOP_METHODS + ("groups",)
METHODS = DISPLAY_METHODS + ("migrate", "notify")
MAX_CALLS = 4
SECONDS = 5
DESKTOP_FILE_LIMIT = 16 * 1024 * 1024
DESKTOP_MEMORY_LIMIT = 256 * 1024 * 1024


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


def safe_text(value, *, document=False):
    return (isinstance(value, str) and (document or not re.search(r"[\t\n\r]", value))
            and not re.search(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\ud800-\udfff\u061c\u200b-\u200f"
                              r"\u2028-\u202e\u2060-\u206f\ufeff]", value))


def valid_document(value, limit=DOCUMENT_BYTES):
    return (isinstance(value, str) and 0 < len(value) <= limit and safe_text(value, document=True)
            and len(value.encode("utf-8")) <= limit)


def _text_limit(value):
    if valid_document(value):
        return MAX_BYTES + len(json.dumps(value, ensure_ascii=False).encode()) - 2
    return MAX_BYTES


def _session_limit(frame):
    if set(frame) == {"step", "call"}:
        effect = frame["call"]
        if type(effect) is dict and effect.get("op") == "receipt":
            effect = effect.get("request")
        if type(effect) is dict and effect.get("op") == "send":
            return _text_limit(effect.get("document"))
    return MAX_BYTES


def _result_limit(reply):
    if reply.get("status") == "confirmed" and "result" in reply:
        return _text_limit(reply.get("resultDocument"))
    return MAX_BYTES


def _document_limit(event):
    # Keep the original bound for everything outside the document string.
    # The fresh view ticket checks the exact action and its smaller limit.
    if (type(event) is dict and event.get("surface") == "page" and event.get("selection") is None
            and "value" not in event):
        return _text_limit(event.get("document"))
    return MAX_BYTES


def display_limit(request):
    if (type(request) is dict and request.get("op") == "command"
            and set(request) == {"op", "provider", "surface", "selection", "token", "id", "document"}):
        return _document_limit(request)
    return MAX_BYTES


def _worker_limit(frame):
    if set(frame) == {"step", "method", "event"} and frame["method"] == "command":
        return _document_limit(frame["event"])
    return MAX_BYTES


def _frame(payload, limit=MAX_BYTES):
    raw = json.dumps(payload, allow_nan=False, ensure_ascii=False).encode()
    if len(raw) > limit:
        raise ProtocolError("frame size")
    return len(raw).to_bytes(4, "big") + raw


def _send(pipe, payload, limit=MAX_BYTES):
    pipe.sendall(_frame(payload, limit))


def _receive(pipe, deadline=None, limit=MAX_BYTES, *, command_limit=None):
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
    if not 0 < n <= (COMMAND_BYTES if command_limit else limit):
        raise ProtocolError("frame size")
    try:
        msg = json.loads(exact(n).decode(), object_pairs_hook=_unique,
                         parse_float=_reject_float, parse_constant=_reject_float)
    except (ValueError, RecursionError) as error:
        raise ProtocolError("invalid JSON") from error
    if type(msg) is not dict:
        raise ProtocolError("invalid envelope")
    if n > limit and n > command_limit(msg):
        raise ProtocolError("frame size")
    return msg


def _desktop_limits(*, read_only=False):
    """Bound accidental hangs and resource use before importing a trusted guest."""
    import errno
    import resource
    import signal

    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_CPU, (2, 2))
    resource.setrlimit(resource.RLIMIT_FSIZE, (DESKTOP_FILE_LIMIT, DESKTOP_FILE_LIMIT))
    if sys.platform == "linux":
        resource.setrlimit(resource.RLIMIT_AS, (DESKTOP_MEMORY_LIMIT, DESKTOP_MEMORY_LIMIT))
        resource.setrlimit(resource.RLIMIT_NPROC, (0, 0))
    # Each desktop launch handles one request. A sleeping guest should still
    # exit if its parent disappears before the normal channel deadline.
    signals = (signal.SIGALRM, signal.SIGXCPU)
    for sig in signals:
        signal.signal(sig, signal.SIG_DFL)
    signal.pthread_sigmask(signal.SIG_UNBLOCK, signals)
    signal.alarm(SECONDS + 1)

    # Refuse to import a module if the staged kit is unexpectedly writable.
    try:
        fd = os.open(__file__, os.O_WRONLY)
    except OSError as error:
        if error.errno not in (errno.EROFS, errno.EPERM, errno.EACCES):
            raise
    else:
        os.close(fd)
        raise ProtocolError("writable desktop kit")

    if read_only:
        # A group projection must not run even its imports if the state
        # write grant was accidentally left on. Never open an existing file.
        probe = ".read-only-" + secrets.token_hex(16)
        try:
            fd = os.open(probe, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except OSError as error:
            if error.errno not in (errno.EROFS, errno.EPERM, errno.EACCES):
                raise
        else:
            os.close(fd)
            os.unlink(probe)
            raise ProtocolError("writable group state")


def _serve(*, desktop=False, limited=False, session_preview=False, read_only=False):
    if desktop or limited:
        _desktop_limits(read_only=read_only)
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
            frame = _receive(pipe, command_limit=_worker_limit)
            token = frame["step"]
            if desktop and frame.get("method") not in DESKTOP_METHODS:
                raise ProtocolError("desktop method")
            if read_only and frame.get("method") != "groups":
                raise ProtocolError("group method")
            if "method" in frame:
                # UI and lifecycle calls run without a host operation port.
                method = frame["method"]
                if method not in METHODS:
                    raise ProtocolError("method")
                if session_preview and not callable(getattr(fixture, "native_step", None)):
                    _send(pipe, {"step": token, "unsupported": method})
                    continue
                version = getattr(fixture, "API", {}).get(method)
                if type(version) is not int or version != 1 or not callable(getattr(fixture, method, None)):
                    _send(pipe, {"step": token, "unsupported": method})
                    continue
                event = frame["event"]
                if method in ("view", "command"):
                    supported = ("graph.edit", "input.choices", "input.edit")
                    if event.get("surface") == "page" and event.get("selection") is None:
                        supported += ("input.document",)
                    features = [name + "/1" for name in supported
                                if type(fixture.API.get(name)) is int and fixture.API[name] == 1]
                    if "document" in event and (method != "command" or "input.document/1" not in features
                                                or "value" in event or not valid_document(event["document"])):
                        raise ProtocolError("unsolicited document")
                    if features:
                        event = dict(event, features=features.copy())
                elif method == "groups":
                    version = fixture.API.get("notices")
                    notices = event == {"notices": "1"} and type(version) is int and version == 1
                    event = {"features": ["notices/1"]} if notices else {}
                report = getattr(fixture, method)(Path("checkpoint"), event)
                if (method == "view" and isinstance(report, dict)
                        and isinstance(report.get("actions"), (list, tuple))):
                    for field in ("choices", "edit", "document"):
                        if f"input.{field}/1" not in features and any(
                                isinstance(item, dict) and field in item for item in report["actions"]):
                            raise ProtocolError("unsolicited input feature")
                if method == "groups" and not notices and isinstance(report, dict) and "notices" in report:
                    raise ProtocolError("unsolicited notices")
                _send(pipe, {"step": token, "done": report}, VIEW_BYTES)
                continue

            def call(request):
                snapshot = False
                if frame.get("contract") == "session/1" and isinstance(request, dict):
                    effect = request.get("request") if request.get("op") == "receipt" else request
                    if isinstance(effect, dict) and effect.get("op") == "interrupt":
                        feature = getattr(fixture, "API", {}).get("session.interrupt")
                        if type(feature) is not int or feature != 1:
                            return {"status": "refused", "reason": "permission"}
                if (frame.get("contract") == "session/1" and isinstance(request, dict)
                        and request.get("op") in ("events", "snapshot")):
                    feature = getattr(fixture, "API", {}).get("session.events")
                    if type(feature) is not int or feature != 1:
                        return {"status": "refused", "reason": "permission"}
                    snapshot = request["op"] == "snapshot"
                if (frame.get("contract") == "session/1" and isinstance(request, dict)
                        and set(request) == {"op", "request"} and request["op"] == "receipt"
                        and isinstance(request["request"], dict) and request["request"].get("op") == "send"):
                    feature = getattr(fixture, "API", {}).get("session.activity")
                    if type(feature) is int and feature == 1:
                        request = dict(request, activity=1)
                message = {"step": token, "call": request}
                native = frame.get("contract") == "session/1"
                _send(pipe, message, _session_limit(message) if native else MAX_BYTES)
                return _receive(pipe, limit=SNAPSHOT_BYTES if snapshot else MAX_BYTES,
                                command_limit=_result_limit if native and not snapshot else None)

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


def _command(code, state, isolate, *, read_only=False, desktop=False, limited=False):
    if desktop and (not isolate or read_only):
        raise ProtocolError("desktop requires isolated private state")
    if not isolate:
        if limited:
            raise ProtocolError("limited worker requires isolation")
        if read_only:
            raise ProtocolError("read-only state requires isolation")
        return [sys.executable, "-ISB", str(code / "channel.py")]
    if (desktop or limited) and sys.platform == "darwin":
        if __package__:
            from . import mac_worker
        else:
            import mac_worker
        command = mac_worker.command(code, state, read_only=read_only)
        if not command:
            raise ProtocolError("macOS isolation unavailable")
        return command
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
        message = _receive(pipe, deadline, command_limit=_session_limit if native else None)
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
        large = native and request == {"op": "snapshot"}
        reply = dispatch(request)
        _send(pipe, reply, SNAPSHOT_BYTES if large else _result_limit(reply) if native else MAX_BYTES)
    raise ProtocolError("step limit")


class Worker:
    """One child per installation. The parent chooses the grant before spawn."""

    def __init__(self, host, root, generation, fixture, isolate, *, state_dir=None,
                 read_only=False, desktop=False, session=False):
        # The trusted caller chooses the contract. A package cannot raise
        # its own limit by declaring a method or supplying a header.
        limit = SESSION_PROGRAM_BYTES if session else PROGRAM_BYTES
        with fixture.open("rb") as source:
            program = source.read(limit + 1)
        grant = host.active(generation)
        if not grant or not 0 < len(program) <= limit or sha256(program).hexdigest() != grant["digest"]:
            raise ProtocolError("unapproved fixture")
        self.generation = generation
        self.read_only = read_only
        self.desktop = desktop
        state = root.resolve() / generation if state_dir is None else state_dir
        state.mkdir(mode=0o700, exist_ok=True)
        if state.is_symlink() or not state.is_dir():
            raise ProtocolError("state directory")
        self.kit = tempfile.TemporaryDirectory(dir=root)
        self.pipe, child = socket.socketpair()
        with child:
            try:
                code = Path(self.kit.name).resolve()
                limited = not desktop and getattr(host, "desktop_limits", False) is True
                if desktop or limited:
                    state = state.resolve(strict=True)
                    if code == state or state in code.parents or code in state.parents:
                        raise ProtocolError("desktop state overlaps kit")
                (code / "fixture.py").write_bytes(program)
                (code / "channel.py").write_bytes(Path(__file__).read_bytes())
                command = _command(code, state, isolate, read_only=read_only, desktop=desktop,
                                   limited=limited)
                if desktop:
                    command.append("--session-preview" if getattr(host, "session_preview", False) else "--desktop")
                elif limited:
                    command.append("--limited")
                    if read_only and sys.platform == "darwin":
                        command.append("--read-only")
                self.process = subprocess.Popen(
                    command, cwd=state, env={}, close_fds=True,
                    stdin=child, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
            except BaseException:
                self.pipe.close()
                self.kit.cleanup()
                raise

    def step(self, host, effects, *, native=False):
        try:
            if self.desktop or self.read_only or not host.active(self.generation):
                raise ProtocolError("inactive installation")
            return _step(self.pipe, host.connect(self.generation), effects, native=native)
        except BaseException:
            self.close()
            raise

    def invoke(self, host, method, event):
        """One pure protocol round trip. A callback frame is never dispatched."""
        try:
            methods = DESKTOP_METHODS if self.desktop else METHODS
            if (method not in methods or (method == "groups") != self.read_only
                    or not host.active(self.generation)):
                raise ProtocolError("inactive or invalid method")
            token = secrets.token_hex(16)
            deadline = time.monotonic() + SECONDS
            self.pipe.settimeout(SECONDS)
            frame = {"step": token, "method": method, "event": event}
            _send(self.pipe, frame, _worker_limit(frame))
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
    if sys.argv[1:] not in ([], ["--desktop"], ["--limited"], ["--limited", "--read-only"], ["--session-preview"]):
        raise SystemExit(2)
    try:
        preview = sys.argv[1:] == ["--session-preview"]
        _serve(desktop=preview or sys.argv[1:] == ["--desktop"],
               limited="--limited" in sys.argv[1:], session_preview=preview,
               read_only="--read-only" in sys.argv[1:])
    except EOFError:
        pass
