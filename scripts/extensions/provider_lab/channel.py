"""Private, bounded channel for the two trusted lab fixtures. No live operations."""

from hashlib import sha256
import importlib.util
import json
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
MAX_CALLS = 4
SECONDS = 5


class ProtocolError(Exception):
    pass


def _unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ProtocolError("duplicate key")
    return result


def _reject_float(_):
    raise ProtocolError("integer values only")


def _send(pipe, payload):
    raw = json.dumps(payload, allow_nan=False, ensure_ascii=False).encode()
    if len(raw) > MAX_BYTES:
        raise ProtocolError("frame size")
    pipe.sendall(len(raw).to_bytes(4, "big") + raw)


def _receive(pipe, deadline=None):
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
    if not 0 < n <= MAX_BYTES:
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
    # Only the child loads the staged module. No package metadata on this wire.
    spec = importlib.util.spec_from_file_location("fixture", Path(__file__).with_name("fixture.py"))
    fixture = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fixture)
    with socket.socket(fileno=0) as pipe:
        while True:
            token = _receive(pipe)["step"]

            def call(request):
                _send(pipe, {"step": token, "call": request})
                return _receive(pipe)

            report = fixture.step(Path("checkpoint"), call)
            _send(pipe, {"step": token, "done": report})


def _command(code, state, isolate):
    if not isolate:
        return [sys.executable, "-ISB", str(code / "channel.py")]
    if sys.platform != "linux" or not Path("/usr/bin/bwrap").is_file():
        raise ProtocolError("Linux isolation unavailable")
    return [
        "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns",
        "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--clearenv",
        "--ro-bind", "/usr/bin/python3", "/usr/bin/python3",
        "--ro-bind", "/usr/lib", "/usr/lib", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib", "/lib64", "--ro-bind", str(code), "/kit",
        "--bind", str(state), "/state", "--remount-ro", "/", "--chdir", "/state",
        "/usr/bin/python3", "-ISB", "/kit/channel.py",
    ]


def _step(pipe, dispatch, effects):
    token = secrets.token_hex(16)
    deadline = time.monotonic() + SECONDS
    pipe.settimeout(SECONDS)
    _send(pipe, {"step": token})
    for index in range(MAX_CALLS + 1):
        message = _receive(pipe, deadline)
        if message.get("step") != token:
            raise ProtocolError("stale step")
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

    def __init__(self, host, root, generation, fixture, isolate):
        with fixture.open("rb") as source:
            program = source.read(65537)
        grant = host.active(generation)
        if not grant or len(program) > 65536 or sha256(program).hexdigest() != grant["digest"]:
            raise ProtocolError("unapproved fixture")
        self.generation = generation
        state = root.resolve() / generation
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
                    _command(code, state, isolate), cwd=state, env={}, close_fds=True,
                    stdin=child, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
            except BaseException:
                self.pipe.close()
                self.kit.cleanup()
                raise

    def step(self, host, effects):
        try:
            if not host.active(self.generation):
                raise ProtocolError("inactive installation")
            return _step(self.pipe, host.connect(self.generation), effects)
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
