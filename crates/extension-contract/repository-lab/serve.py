"""Interactive loopback fixture for a desktop review, with disposable trust anchors."""

from contextlib import contextmanager, suppress
import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import signal
import stat
import sys
import time

from fixtures import Expired, Live, Saved
from loopback import Mirror
from rehearsal import target_path

_DIR_FLAGS = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY
_CONNECTION = "connection.json"


def _private_file(info: os.stat_result) -> bool:
    return (
        stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
        and stat.S_IMODE(info.st_mode) == 0o600 and info.st_nlink == 1
    )


def _same(parent: int, name: str, fd: int) -> bool:
    return os.path.samestat(
        os.fstat(fd), os.stat(name, dir_fd=parent, follow_symlinks=False)
    )


@contextmanager
def _private_directory(parent: int, name: str, *, exclusive: bool):
    try:
        os.mkdir(name, 0o700, dir_fd=parent)
        created = True
    except FileExistsError:
        if exclusive:
            raise
        created = False
    directory = os.open(name, _DIR_FLAGS, dir_fd=parent)
    try:
        info = os.fstat(directory)
        if info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise PermissionError("Expected a private owner directory")
        yield directory, created
    finally:
        # Leave pre-existing directories and any unknown contents alone.
        with suppress(OSError):
            if created and _same(parent, name, directory):
                os.rmdir(name, dir_fd=parent)
        os.close(directory)


def _clear_session(session: int) -> None:
    # Never race a current review or follow a replaced state file.
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK
    writer = "writer.lock"
    info = os.stat(writer, dir_fd=session, follow_symlinks=False)
    if not _private_file(info) or info.st_size:
        return
    lock = os.open(writer, flags, dir_fd=session)
    try:
        if not os.path.samestat(info, os.fstat(lock)):
            return
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if not _same(session, writer, lock):
            return
        with suppress(FileNotFoundError):
            state = os.stat("state.json", dir_fd=session, follow_symlinks=False)
            if _private_file(state) and state.st_size <= 768 << 10:
                os.unlink("state.json", dir_fd=session)
        os.unlink(writer, dir_fd=session)
    finally:
        os.close(lock)


@contextmanager
def _private_home(home: Path):
    if not home.is_absolute():
        raise ValueError("Expected an absolute home")
    root = os.open(home, _DIR_FLAGS)
    try:
        if os.fstat(root).st_uid != os.geteuid():
            raise PermissionError("Expected an owned home")
        yield root
    finally:
        os.close(root)


@contextmanager
def rendezvous(home: Path, connection: dict):
    """Keep the original file open so a replacement can never be mistaken for it."""
    session_name = "session-" + sha256(bytes.fromhex(connection["bootstrap"])).hexdigest()
    data = json.dumps(connection, separators=(",", ":")).encode()
    with (
        _private_home(home) as root,
        _private_directory(root, ".zerus-extension-lab", exclusive=False) as (lab, _),
        _private_directory(lab, session_name, exclusive=True) as (session, _),
    ):
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        fd = os.open(_CONNECTION, flags, 0o600, dir_fd=lab)
        try:
            if not _private_file(os.fstat(fd)) or os.write(fd, data) != len(data):
                raise OSError("Could not publish the connection")
            yield
        finally:
            with suppress(OSError):
                if _same(lab, _CONNECTION, fd):
                    os.unlink(_CONNECTION, dir_fd=lab)
            os.close(fd)
            with suppress(OSError):
                if _same(lab, session_name, session):
                    _clear_session(session)


def _expire(*_args):
    raise Expired


@contextmanager
def _fixture(home: Path, saved: bool, recovery: bool = False):
    if not saved and not recovery:
        yield Live()
        return
    with (
        _private_home(home) as root,
        _private_directory(root, ".zerus-extension-recovery" if recovery else ".zerus-extension-fixture", exclusive=False) as storage,
    ):
        fixture = Saved(*storage, base=42 if recovery else 40)
        left = fixture.expires - time.time()
        if left <= 0:
            raise Expired
        previous = signal.signal(signal.SIGALRM, _expire)
        try:
            signal.setitimer(signal.ITIMER_REAL, left)
            yield fixture
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
            signal.signal(signal.SIGALRM, previous)


def _interactive(home: Path, fixture: Live | Saved) -> None:
    active = fixture.current
    source = sha256(fixture.bootstrap + fixture.key.encode("ascii")).hexdigest()
    temporary = False

    def report(status: str):
        print(json.dumps({
            "status": status, "edition": active.edition, "revoked": active.revoked, "source": source,
        }), flush=True)

    with (
        Mirror(active.files) as mirror,
        rendezvous(home, mirror.connection(fixture.bootstrap, fixture.key)),
    ):
        report("ready")
        while raw := sys.stdin.buffer.readline(33):
            if len(raw) > 32:
                raise ValueError("Command too long")
            command = raw.rstrip(b"\r\n").decode("ascii", "replace")
            if command == "quit":
                break
            if command == "replay" and isinstance(fixture, Saved):
                temporary = True
                active = fixture.releases[0]
                mirror.files, mirror.cut = active.files, None
            elif command in ("cut", "tamper"):
                temporary = True
                path = target_path(active.files)
                if command == "cut":
                    mirror.files, mirror.cut = active.files, path
                else:
                    altered = b"!" + active.files[path][1:]
                    mirror.files, mirror.cut = {**active.files, path: altered}, None
            elif (
                isinstance(fixture, Saved) and temporary and command == "restore"
            ) or fixture.advance(command):
                temporary = False
                active = fixture.current
                mirror.files, mirror.cut = active.files, None
            else:
                report("error")
                continue
            report(command)
    report("quit")


def serve(home: Path, *, saved: bool = False, recovery: bool = False) -> None:
    with _fixture(home, saved, recovery) as fixture:
        _interactive(home, fixture)


def _stop(*_args):
    raise KeyboardInterrupt


if __name__ == "__main__":
    for signum in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(signum, _stop)
    try:
        if sys.argv[1:] not in ([], ["--saved"], ["--recovery"]):
            raise ValueError("Unexpected arguments")
        serve(Path(os.environ["HOME"]), saved="--saved" in sys.argv, recovery="--recovery" in sys.argv)
    except (KeyboardInterrupt, BrokenPipeError):
        pass
    except Expired:
        print(json.dumps({"status": "error", "reason": "expired"}), flush=True)
        raise SystemExit(1) from None
    except (KeyError, OSError, ValueError):
        print(json.dumps({"status": "error"}), flush=True)
        raise SystemExit(1) from None
