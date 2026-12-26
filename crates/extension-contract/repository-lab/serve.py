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

from editions import Publisher, tool_path
from loopback import Mirror
from rehearsal import target_path
from repository import Repository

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
        yield directory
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
def rendezvous(home: Path, connection: dict):
    """Keep the original file open so a replacement can never be mistaken for it."""
    if not home.is_absolute():
        raise ValueError("Expected an absolute home")
    session_name = "session-" + sha256(bytes.fromhex(connection["bootstrap"])).hexdigest()
    data = json.dumps(connection, separators=(",", ":")).encode()
    root = os.open(home, _DIR_FLAGS)
    try:
        if os.fstat(root).st_uid != os.geteuid():
            raise PermissionError("Expected an owned home")
        with (
            _private_directory(root, ".zerus-extension-lab", exclusive=False) as lab,
            _private_directory(lab, session_name, exclusive=True) as session,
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
    finally:
        os.close(root)


def serve(home: Path) -> None:
    repo = Repository()
    author = Publisher()
    tool = tool_path()
    edition = 40
    revoked = False
    payload = author.issue(tool, edition)
    files = repo.publish(payload)

    def report(status: str):
        print(json.dumps({"status": status, "edition": edition, "revoked": revoked}), flush=True)

    with Mirror(files) as mirror, rendezvous(home, mirror.connection(repo.bootstrap, author.key)):
        report("ready")
        while raw := sys.stdin.buffer.readline(33):
            if len(raw) > 32:
                raise ValueError("Command too long")
            command = raw.rstrip(b"\r\n")
            if command == b"quit":
                break
            if command in (b"update", b"revoke", b"restore"):
                if command == b"update":
                    if edition == 40:
                        repo.rotate_root()
                    edition += 1
                    payload = author.issue(tool, edition)
                else:
                    revoked = command == b"revoke"
                files = repo.publish(payload, revoke=revoked)
                mirror.files, mirror.cut = files, None
            elif command in (b"cut", b"tamper"):
                path = target_path(files)
                if command == b"cut":
                    mirror.files, mirror.cut = files, path
                else:
                    mirror.files, mirror.cut = {**files, path: b"!" + payload[1:]}, None
            else:
                report("error")
                continue
            report(command.decode("ascii"))
    report("quit")


def _stop(*_args):
    raise KeyboardInterrupt


if __name__ == "__main__":
    for signum in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(signum, _stop)
    try:
        serve(Path(os.environ["HOME"]))
    except (KeyboardInterrupt, BrokenPipeError):
        pass
    except (KeyError, OSError, ValueError):
        print(json.dumps({"status": "error"}), flush=True)
        raise SystemExit(1) from None
