"""Publish a short-lived, read-only attention file for an approved local team."""

from contextlib import contextmanager, suppress
import ctypes
import fcntl
import os
from pathlib import Path
import stat
import threading
import time
import uuid

if __package__:
    from . import attention
else:
    import attention


INTERVAL = 30
LIMIT = 12
DIRECTORY = os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW
require = attention.require


def _utc(seconds):
    return time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(seconds))


def _text(report, captured, deadline):
    team, = report["teams"]
    total = attention.number(report["total"], 200, 0)
    remaining = attention.number(team["remaining"], attention.control.MAX_OPERATIONS, 0)
    rows = report["rows"]
    require(len(rows) == min(LIMIT, total))
    lines = ["WhiteWh Teams / Needs attention", "Checked " + _utc(captured),
             "Stale after " + _utc(min(deadline, captured + 2 * INTERVAL)),
             "Open the link again for a new reading. Confirm current details in Zerus.",
             "", f"Items: {total}   Shown: {len(rows)}   Operations left: {remaining}"]
    # Never copy names, notes, user text, identifiers, paths or review digests.
    for row in rows:
        kind = row["kind"]
        action = attention.ACTIONS[kind]
        fields = [f"{k} {attention.number(row[k], 1440, 0)}" for k in (
            "phase", "task", "attempt", "author", "slot", "request", "minutes", "phases", "tasks"
        ) if k in row]
        lines.extend(("", " / ".join([kind.replace("_", " ").capitalize(), *fields]), action))
    if not total:
        lines.append("No queued items in this reading. Check individual sessions for native prompts.")
    if total > len(rows):
        lines.append(f"\n{total - len(rows)} more. Open the full queue on the computer.")
    data = ("\n".join(lines) + "\n").encode("utf-8")
    require(len(data) <= 8192)
    return data


def _identity(info):
    require(info.st_uid == os.geteuid() and not info.st_mode & 0o077)
    return info.st_dev, info.st_ino


def _stamp(folder, name):
    info = os.stat(name, dir_fd=folder, follow_symlinks=False)
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    return _identity(info), info.st_size, info.st_mtime_ns, info.st_ctime_ns


@contextmanager
def _directory(path, parent=None):
    """Pin each component before opening the next one, including launcher ancestors."""
    fd = os.open(path.anchor if parent is None else path, DIRECTORY, dir_fd=parent)
    try:
        if parent is None:
            for name in path.parts[1:]:
                child = os.open(name, DIRECTORY, dir_fd=fd)
                os.close(fd)
                fd = child
        _identity(os.fstat(fd))
        yield fd
    finally:
        os.close(fd)


def _move(folder, source, destination):
    """Linux RENAME_NOREPLACE. Never fall back to replacing a competing save."""
    move = getattr(ctypes.CDLL(None, use_errno=True), "renameat2", None)
    require(move is not None)
    if move(folder, os.fsencode(source), folder, os.fsencode(destination), 1):
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def _check_file(folder, name, data, identity):
    before = _stamp(folder, name)
    require(before[0] == identity and before[1] == len(data))
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
    with os.fdopen(fd, "rb") as src:
        require(_identity(os.fstat(fd)) == identity and src.read(len(data) + 1) == data)
    require(_stamp(folder, name) == before)
    return before


def _retire(folder, previous):
    """Capture the actual candidate, then verify it under a private random name."""
    stamp, data = previous
    require(_stamp(folder, "status.txt") == stamp)
    saved = "saved-" + uuid.uuid4().hex + ".txt"
    _move(folder, "status.txt", saved)
    try:
        # A rename changes ctime. Check the original inode, mtime and exact bytes.
        require(_check_file(folder, saved, data, stamp[0])[:3] == stamp[:3])
    except (OSError, ValueError):
        # If another editor has since published, leave both versions intact.
        with suppress(OSError):
            _move(folder, saved, "status.txt")
        raise
    os.unlink(saved, dir_fd=folder)


def _publish(folder, previous, data):
    """Expose complete bytes only at a vacant name. Never unlink the public path."""
    tmp = "new-" + uuid.uuid4().hex + ".txt"
    fd = os.open(tmp, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600, dir_fd=folder)
    with os.fdopen(fd, "wb") as out:
        inode = _identity(os.fstat(fd))
        out.write(data)
    written = _check_file(folder, tmp, data, inode)
    try:
        if previous is not None:
            _retire(folder, previous)
        _move(folder, tmp, "status.txt")
    except (OSError, ValueError):
        with suppress(OSError, ValueError):
            if _check_file(folder, tmp, data, inode) == written:
                os.unlink(tmp, dir_fd=folder)
        raise
    updated = _check_file(folder, "status.txt", data, inode)
    require(updated[:3] == written[:3])
    return updated, data


class Status:
    """One foreground launcher worker. Construction for the review does no I/O."""

    def __init__(self, home: Path, generation: str, deadline: int, ready):
        require(home.is_absolute() and home.anchor == "/" and ".." not in home.parts and str(home).isprintable())
        require(str(uuid.UUID(generation)) == generation and type(deadline) is int)
        self.home = home
        self.generation = generation
        self.deadline = deadline
        self.ready = ready
        self.path = home / ("phone-" + uuid.uuid4().hex) / "status.txt"
        self.link = f"[WhiteWh status]({self.path.as_uri()})"
        self.stop = threading.Event()
        self.closed = threading.Event()
        self._once = threading.Lock()

    def run(self):
        require(self._once.acquire(blocking=False), "already_started")
        try:
            until = time.monotonic() + min(86400, self.deadline - time.time())
            if self.stop.is_set() or until <= time.monotonic():
                return
            with _directory(self.home) as home, _directory("operator", home) as operator:
                journal = _stamp(operator, "operator.db")[0]
                name = self.path.parent.name
                os.mkdir(name, 0o700, dir_fd=home)
                with _directory(name, home) as folder:
                    try:
                        self._watch(home, operator, journal, folder, until)
                    finally:
                        with suppress(OSError):
                            if os.path.samestat(os.stat(name, dir_fd=home, follow_symlinks=False), os.fstat(folder)):
                                os.rmdir(name, dir_fd=home)
        except (OSError, ValueError, TypeError, KeyError, OverflowError):
            raise ValueError("phone_status_unavailable") from None
        finally:
            self.closed.set()

    def _watch(self, home, operator, journal, folder, until):
        def verify():
            with _directory(self.home) as current:
                require(os.path.samestat(os.fstat(current), os.fstat(home)))
            for name, fd in (("operator", operator), (self.path.parent.name, folder)):
                info = os.stat(name, dir_fd=home, follow_symlinks=False)
                require(_identity(info) == _identity(os.fstat(fd)))
            require(_stamp(operator, "operator.db")[0] == journal)

        def remaining():
            return min(until - time.monotonic(), self.deadline - time.time())

        last, scope, announced = None, None, False
        freshness = time.monotonic() + 2 * INTERVAL
        try:
            while not self.stop.is_set() and remaining() > 0:
                verify()
                fresh = False
                # The same short shared directory lease protects the read and
                # publication from a concurrent owner transition. Never wait on it.
                try:
                    fcntl.flock(operator, fcntl.LOCK_SH | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    try:
                        now = int(time.time())
                        report = attention.report([("team", self.home / "operator")], limit=LIMIT)
                        team, = report["teams"]
                        if team.get("reason") != "busy":
                            require(team["status"] == "active" and team["generation"] == self.generation)
                            pin = team["scopeSha256"], team["programSha256"]
                            require(scope is None or pin == scope)
                            scope = pin
                            data = _text(report, now, self.deadline)
                            verify()
                            if self.stop.is_set() or remaining() <= 0:
                                return
                            last = _publish(folder, last, data)
                            fresh = True
                    finally:
                        fcntl.flock(operator, fcntl.LOCK_UN)
                if fresh:
                    freshness = time.monotonic() + 2 * INTERVAL
                    if not announced:
                        announced = True
                        self.ready()
                left = freshness - time.monotonic()
                require(left > 0)
                self.stop.wait(min(INTERVAL if fresh else 3, remaining(), left))
        finally:
            if last:
                with suppress(FileNotFoundError):
                    _retire(folder, last)
