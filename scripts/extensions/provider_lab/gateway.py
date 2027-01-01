"""Opt-in desktop display bridge. No native effects, CLI execution or live agent access."""

import argparse
from contextlib import contextmanager, closing
import fcntl
import os
from pathlib import Path
import socket
import sqlite3
import stat
import sys
import time

if __package__:
    from . import channel, lab, lifecycle, views
else:
    import channel
    import lab
    import lifecycle
    import views


STORE = ".zerus-provider-v1"


def _owned(info, kind):
    if (not kind(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o077
            or (stat.S_ISREG(info.st_mode) and info.st_nlink != 1)):
        raise ValueError("use a private directory with owned storage")
    return f"{info.st_dev}:{info.st_ino}"


@contextmanager
def _storage(path):
    # Never open a database or follow a state link in the socket directory
    # itself. A reserved directory is reusable only with its original files.
    if not path.is_absolute() or path.name == STORE:
        raise ValueError("use an absolute socket path in a private directory")
    parent = _owned(path.parent.lstat(), stat.S_ISDIR)
    root = path.parent / STORE
    database, state = root / "preview.db", root / "state"
    try:
        root.mkdir(mode=0o700)
    except FileExistsError:
        new = False
    else:
        new = True
        database.touch(mode=0o600, exist_ok=False)
        state.mkdir(mode=0o700)
    folder = _owned(root.lstat(), stat.S_ISDIR)
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK
    if new:
        flags |= os.O_CREAT | os.O_EXCL
    else:
        _owned((root / "owner.lock").lstat(), stat.S_ISREG)
    fd = os.open(root / "owner.lock", flags, 0o600)
    with os.fdopen(fd, "r+b") as lock:
        _owned(os.fstat(fd), stat.S_ISREG)
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        store = _owned(database.lstat(), stat.S_ISREG)
        directory = _owned(state.lstat(), stat.S_ISDIR)
        marker = f"Zerus provider preview 1 {parent} {folder} {store} {directory}".encode()
        if new:
            lock.write(marker)
            lock.flush()
            os.fsync(fd)
        elif lock.read(len(marker) + 1) != marker:
            raise ValueError("unrecognized preview storage")
        for suffix in ("-journal", "-wal", "-shm"):
            try:
                _owned(Path(str(database) + suffix).lstat(), stat.S_ISREG)
            except FileNotFoundError:
                pass
        with closing(sqlite3.connect(database.as_uri() + "?mode=rw", uri=True)) as db:
            if new:
                db.execute("""CREATE TABLE gateway_endpoint(
                    slot INTEGER PRIMARY KEY, name TEXT NOT NULL, identity TEXT NOT NULL)""")
            yield db


def _identity(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    if stat.S_ISSOCK(info.st_mode) and info.st_uid == os.geteuid() and info.st_nlink == 1:
        return f"{info.st_dev}:{info.st_ino}:{info.st_ctime_ns}"


def _recover(parent, previous):
    if not previous:
        return
    name, expected = previous
    if not name or Path(name).name != name or not expected:
        raise ValueError("invalid endpoint record")
    old = parent / name
    if _identity(old) != expected:
        return
    # A refused connection alone is insufficient. Verify the exact recorded
    # socket on both sides of the probe under the exclusive gateway lock.
    with socket.socket(socket.AF_UNIX) as probe:
        probe.settimeout(1)
        try:
            probe.connect(str(old))
        except ConnectionRefusedError:
            if _identity(old) == expected:
                old.unlink()
            return
        raise ValueError("preview socket still serving")


@contextmanager
def serve_at(path):
    with _storage(path) as db:
        # If an existing database was truncated, never silently reinitialize it.
        _recover(path.parent, db.execute(
            "SELECT name,identity FROM gateway_endpoint WHERE slot=1").fetchone())
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(path))
            identity = _identity(path)
            if not identity:
                raise ValueError("unverified preview socket")
            try:
                with db:
                    db.execute("INSERT OR REPLACE INTO gateway_endpoint VALUES(1,?,?)",
                               (path.name, identity))
                server.listen(4)
                yield server
            finally:
                if _identity(path) == identity:
                    path.unlink()
                with db:
                    db.execute("DELETE FROM gateway_endpoint WHERE slot=1")


def respond(connection, service):
    with connection:
        connection.settimeout(channel.SECONDS)
        try:
            req = channel._receive(connection, time.monotonic() + channel.SECONDS,
                                   command_limit=channel.display_limit)
            report = service.request(req)
            channel._send(connection, report, channel.VIEW_BYTES)
        except Exception as error:
            # Close without a response. A lost command reply is always uncertain.
            print("request failed", type(error).__name__, file=sys.stderr)


def connect(path, request):
    # Match the desktop. A member command checks the roster twice in
    # addition to rendering and running the offered command.
    member = (isinstance(request, dict) and request.get("op") == "command"
              and str(request.get("selection")).startswith(views.MEMBER_PREFIX))
    timeout = (4 if member else 2) * channel.SECONDS + 2
    # Refuse oversized frames before using a slot in the listener backlog.
    frame = channel._frame(request, channel.display_limit(request))
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(timeout)
        client.connect(str(path))
        client.sendall(frame)
        return channel._receive(client, time.monotonic() + timeout, channel.VIEW_BYTES)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", type=Path, required=True)
    parser.add_argument("--provider", action="append", nargs=3, metavar=("ID", "FILE", "SHA256"),
                        required=True, help="trusted Python file with the exact operator-reviewed digest")
    parser.add_argument("--trusted-portable", action="store_true",
                        help="run trusted local code with all your OS rights, without Linux isolation")
    args = parser.parse_args()
    root = args.socket.parent / STORE
    os.umask(0o077)
    with serve_at(args.socket) as server:
        with closing(lab.Lab(root / "preview.db")) as host:
            sdk = lifecycle.Lifecycle(host, root / "state", isolate=not args.trusted_portable)
            service = views.Views(sdk, "preview", [name for name, _, _ in args.provider])
            for name, file, digest in args.provider:
                current = sdk.current(name, "preview")
                if current is None:
                    review = lab.Review(name, digest, "preview", (("west", "a"), ("east", "b")),
                                        (), 1, 1)
                    sdk.install(review, Path(file))
                elif not host.row("SELECT 1 FROM provider_heads WHERE activation=? AND digest=?",
                                  current, digest) or not sdk.active(current):
                    raise ValueError("preview installation changed")
            print("ready", flush=True)
            while True:
                connection, _ = server.accept()
                respond(connection, service)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
