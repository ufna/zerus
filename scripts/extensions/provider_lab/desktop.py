"""One local desktop request. The only guest entry points are display methods."""

from contextlib import closing, contextmanager
import fcntl
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import tempfile
import time
import tokenize
import warnings

if __package__:
    from . import channel, views
    from .protocol import opaque
else:
    import channel
    import views
    from protocol import opaque


MAX_INPUT = 512 * 1024
MAX_STATE = channel.DESKTOP_FILE_LIMIT
MAX_ENTRIES = 128
HEADER = "# zerus-provider: "
SESSION_TEXT_BYTES = 1024
SESSION_TARGET_COUNTS = tuple(str(n) for n in range(1, channel.SESSION_TARGETS + 1))
PROBE = b'API = {"view": 1}\ndef view(path, event):\n    path.write_bytes(b"ok")\n    return {"ok": True}\n'
SCHEMA = """
BEGIN IMMEDIATE;
CREATE TABLE providers(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, generation TEXT UNIQUE NOT NULL,
    digest TEXT NOT NULL, enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    installation TEXT UNIQUE NOT NULL, program BLOB NOT NULL CHECK(length(program)<=65536)
);
CREATE TABLE checkpoint(
    installation TEXT NOT NULL, name TEXT NOT NULL CHECK(length(CAST(name AS BLOB))<=4096), body BLOB,
    PRIMARY KEY(installation, name)
);
PRAGMA user_version=1;
"""


class Failure(Exception):
    pass


def _check(condition, code="invalid"):
    if not condition:
        raise Failure(code)


def _object(text):
    # Neither the management envelope nor the manifest accepts numbers.
    try:
        data = json.loads(text, object_pairs_hook=channel._unique, parse_int=channel._reject_float,
                          parse_float=channel._reject_float, parse_constant=channel._reject_float)
    except (ValueError, RecursionError, channel.ProtocolError) as error:
        raise Failure("invalid") from error
    _check(type(data) is dict)
    return data


def _package(value):
    return isinstance(value, str) and len(value) <= 64 and re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+", value)


def _hex(value, size=32):
    return isinstance(value, str) and len(value) == size and re.fullmatch("[0-9a-f]+", value)


def _header(source):
    _check(isinstance(source, str))
    line = source.partition("\n")[0]
    _check(line.startswith(HEADER) and "\r" not in line.removesuffix("\r"))
    return _object(line[len(HEADER):])


def session_text_bytes(record):
    """Only a reviewed session program can opt in to a longer instruction."""
    record = record.copy()
    limit = 256
    if "maxTextBytes" in record:
        _check(record.pop("maxTextBytes") == str(SESSION_TEXT_BYTES))
        limit = SESSION_TEXT_BYTES
    _check(set(record) == {"api", "id", "name", "targets"}
           and record["api"] == "provider.session/1" and _package(record["id"])
           and record["targets"] in SESSION_TARGET_COUNTS)
    # The display registry admits exactly two labels and up to 64 bytes.
    # Apply the owner's additional package_identity rules before approval.
    labels = record["id"].split(".")
    _check(labels[0] not in ("studio", "zerus", "review") and
           all(re.fullmatch(r"[a-z][a-z0-9-]{0,39}", part) and not part.endswith("-") for part in labels))
    name = record["name"]
    _check(isinstance(name, str) and 1 <= len(name) <= 64 and name.strip() == name and name.isprintable())
    return limit


def _manifest(source):
    data = _header(source)
    _check(set(data) == {"api", "id", "name"} and data["api"] == "provider.view/1" and _package(data["id"]))
    name = data["name"]
    _check(isinstance(name, str) and 1 <= len(name) <= 64 and name.strip() == name and name.isprintable())
    return data["id"], name


def _validate(source, manifest=_manifest, *, session=False):
    _check(isinstance(source, str))
    program = source.encode()
    _check(len(program) <= (channel.SESSION_PROGRAM_BYTES if session else channel.PROGRAM_BYTES))
    package, name = manifest(source)
    try:
        # Importing the staged file must interpret these same UTF-8 bytes.
        encoding, _ = tokenize.detect_encoding(io.BytesIO(program).readline)
        _check(encoding == "utf-8")
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            compile(source, "<provider>", "exec", dont_inherit=True)
    except (SyntaxError, ValueError, OverflowError, RecursionError) as error:
        raise Failure("invalid") from error
    return package, name, program


def _private(info, kind):
    _check(kind(info.st_mode) and info.st_uid == os.geteuid() and not info.st_mode & 0o077
           and (kind != stat.S_ISREG or info.st_nlink == 1), "store")


@contextmanager
def _store(root, create, *, read_only=False):
    _check(root.is_absolute() and ".." not in root.parts, "store")
    _check(not (create and read_only), "store")
    if create:
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
    try:
        fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    except FileNotFoundError:
        yield None
        return
    try:
        _private(os.fstat(fd), stat.S_ISDIR)
        # One owner through the entire request, including command admission,
        # checkpoint commit and reply. An interrupted helper releases this lock.
        # A companion coordinates this lock with its own journal lease.
        # Return contention immediately so it can release both and wait.
        deadline = time.monotonic() + (0 if read_only else 2)
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                _check(time.monotonic() < deadline, "busy")
                time.sleep(0.025)
        path = root / "registry.db"
        with os.scandir(root) as files:
            new = next(files, None) is None
        if new:
            if not create:
                yield None
                return
            path.touch(mode=0o600, exist_ok=False)
        _private(path.lstat(), stat.S_ISREG)
        for suffix in ("-journal", "-wal", "-shm"):
            try:
                _private((root / (path.name + suffix)).lstat(), stat.S_ISREG)
            except FileNotFoundError:
                pass
        mode = "ro" if read_only else "rw"
        with closing(sqlite3.connect(path.as_uri() + "?mode=" + mode, uri=True, timeout=0 if read_only else 1)) as db:
            db.row_factory = sqlite3.Row
            db.execute("PRAGMA trusted_schema=OFF")
            db.execute("PRAGMA query_only=ON" if read_only else "PRAGMA secure_delete=ON")
            if new:
                with db:
                    db.executescript(SCHEMA)
                    views.create_tickets(db)
            _check(db.execute("PRAGMA user_version").fetchone()[0] == 1, "unsupported" if read_only else "store")
            # A missing ledger could hide an unresolved command. Never let
            # Views initialize a fresh ledger for an existing installation.
            db.execute("SELECT token FROM view_tickets LIMIT 0")
            yield db
    finally:
        os.close(fd)


def _snapshot(root):
    # The worker has settled. Never import links, special files or an
    # oversized checkpoint into the durable registry.
    files, left = {}, MAX_STATE
    directories = [root]
    while directories:
        with os.scandir(directories.pop()) as entries:
            for entry in entries:
                _check(len(files) < MAX_ENTRIES, "limit")
                path = Path(entry.path)
                name = str(path.relative_to(root))
                _check(len(name.encode()) <= 4096, "limit")
                info = entry.stat(follow_symlinks=False)
                if stat.S_ISDIR(info.st_mode):
                    directories.append(path)
                    files[name] = None
                else:
                    _check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "store")
                    _check(info.st_size <= left, "limit")
                    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
                    with os.fdopen(fd, "rb") as stream:
                        _check(os.path.samestat(info, os.fstat(fd)), "store")
                        data = stream.read(info.st_size + 1)
                    _check(len(data) == info.st_size, "store")
                    left -= len(data)
                    files[name] = data
    return files


def _restore(root, files):
    left = MAX_STATE
    _check(len(files) <= MAX_ENTRIES, "store")
    for name, body in sorted(files.items()):
        path = Path(name)
        _check(path.parts and not path.is_absolute() and ".." not in path.parts
               and str(path) == name and len(name.encode()) <= 4096, "store")
        if body is None:
            (root / path).mkdir(mode=0o700)
        else:
            _check(type(body) is bytes and len(body) <= left, "store")
            left -= len(body)
            with (root / path).open("xb") as target:
                target.write(body)


class _Program:
    """The worker can verify its one program. There is no operation port."""

    def __init__(self, digest, *, session_preview=False):
        self.token, self.digest = opaque(), digest
        self.session_preview = session_preview

    def active(self, token):
        if token == self.token:
            return {"digest": self.digest}

    def invoke(self, program, state, method, event):
        _check(method in channel.DESKTOP_METHODS)
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch).resolve()
            work = root / "state"
            work.mkdir(mode=0o700)
            _restore(work, state)
            source = root / "source.py"
            source.write_bytes(program)
            try:
                with closing(channel.Worker(self, root, self.token, source, isolate=True,
                                            desktop=True, state_dir=work, session=self.session_preview)) as child:
                    reply = child.invoke(self, method, event)
                # The guest can still change its files during Python teardown.
                _check(child.process.returncode == 0, "unavailable")
            except channel.UnsupportedMethod:
                raise
            except (channel.ProtocolError, OSError, EOFError) as error:
                raise Failure("unavailable") from error
            return reply, _snapshot(work)


def _probe():
    try:
        reply, state = _Program(sha256(PROBE).hexdigest()).invoke(PROBE, {}, "view", {})
        _check(reply == {"ok": True} and state == {"checkpoint": b"ok"}, "unavailable")
    except (Failure, OSError, channel.ProtocolError) as error:
        raise Failure("unavailable") from error
    return True


class Registry:
    """Installation identity persists through disable. Management generations rotate."""

    def __init__(self, db):
        self.db = db
        self.host = self
        self.records = {}
        for record in db.execute("SELECT * FROM providers ORDER BY id LIMIT 5"):
            try:
                source = record["program"]
                _check(len(self.records) < 4 and type(source) is bytes and len(source) <= 65536
                       and _hex(record["generation"]) and _hex(record["installation"])
                       and record["enabled"] in (0, 1) and sha256(source).hexdigest() == record["digest"]
                       and _manifest(source.decode()) == (record["id"], record["name"]), "store")
            except (Failure, UnicodeError) as error:
                raise Failure("store") from error
            self.records[record["id"]] = record
        if self.records:
            self.views = views.Views(self, "desktop", self.records)
            # The exclusive directory lock outlives every publication by the
            # previous helper. A reservation still marked unpublished proves
            # its disposable checkpoint never became the installed one.
            if self.row("SELECT 1 FROM view_tickets WHERE status='unpublished' LIMIT 1"):
                with db:
                    db.execute("UPDATE view_tickets SET status='refused' WHERE status='unpublished'")
                    self.views._prune()

    def row(self, sql, *args):
        return self.db.execute(sql, args).fetchone()

    def current(self, package, project):
        return self.records[package]["installation"]

    def active(self, token):
        return any(r["enabled"] and r["installation"] == token for r in self.records.values())

    def decision(self, key, status, digest=None):
        # Views calls this hook in the admission transaction. Distinguish a
        # private scratch copy from a guest that really reported "unknown".
        if status == "unknown":
            reserved = self.db.execute("UPDATE view_tickets SET status='unpublished' "
                                       "WHERE token=? AND status='unknown'", (key,))
            _check(reserved.rowcount == 1, "store")

    def invoke(self, token, method, event):
        _check(self.active(token), "stale")
        record = next(r for r in self.records.values() if r["installation"] == token)
        return self._run(record, method, event)

    def _run(self, record, method, event, *, preview=False):
        token = record["installation"]
        # Bound reads before materializing any BLOB, even for a damaged store.
        count, size = self.row("SELECT count(*),coalesce(sum(size),0) FROM "
                               "(SELECT length(body) AS size FROM checkpoint WHERE installation=? LIMIT ?)",
                               token, MAX_ENTRIES + 1)
        _check(count <= MAX_ENTRIES and size <= MAX_STATE, "store")
        files = dict(self.db.execute("SELECT name,body FROM checkpoint WHERE installation=? LIMIT ?",
                                     (token, MAX_ENTRIES)))
        try:
            reply, changed = _Program(record["digest"]).invoke(record["program"], files, method, event)
        except channel.UnsupportedMethod:
            if method == "view":
                raise
            reply = {"status": "refused" if method == "command" else "unknown"}
            changed = files
        if method == "view":
            views.validate(reply, surface=event["surface"])
        elif method == "outcome" and reply == {"status": "absent"}:
            reply = {"status": "refused"}
        else:
            views.validate_status(reply)
        if preview:
            return reply
        # Publish state and the exact receipt together, even for an action
        # that writes no files. Losing the response cannot separate them.
        with self.db:
            if changed != files:
                self._checkpoint(token, changed)
            if method in ("command", "outcome"):
                previous = "unpublished" if method == "command" else "unknown"
                # The receipt window is ordered by rowid. A delayed outcome
                # may be older than every stale offer when it finally settles.
                receipt = self.db.execute(
                    "UPDATE view_tickets SET status=?, rowid=(SELECT max(rowid)+1 FROM view_tickets) "
                    "WHERE activation=? AND token=? AND status=?",
                    (reply["status"], token, event["request"], previous))
                _check(receipt.rowcount == 1, "store")
                self.views._prune()
        return reply

    def _checkpoint(self, token, files):
        self.db.execute("DELETE FROM checkpoint WHERE installation=?", (token,))
        self.db.executemany("INSERT INTO checkpoint VALUES(?,?,?)",
                            ((token, name, value) for name, value in files.items()))

    def display(self, request):
        if request == {"op": "list"}:
            if not self.records:
                return {"providers": []}
        else:
            _check(isinstance(request, dict) and _package(request.get("provider")))
            record = self.records.get(request["provider"])
            _check(record and record["enabled"], "unavailable")
        return self.views.request(request)

    def add(self, package, name, program):
        _check(package not in self.records, "duplicate")
        _check(len(self.records) < 4, "limit")
        with self.db:
            self.db.execute("INSERT INTO providers VALUES(?,?,?,?,0,?,?)",
                            (package, name, opaque(), sha256(program).hexdigest(), opaque(), program))

    def change(self, request):
        op = request["op"]
        record = self.records.get(request["id"])
        _check(record and request["generation"] == record["generation"], "stale")
        token = record["installation"]
        if op == "enable":
            _check(not record["enabled"] and request["digest"] == record["digest"], "stale")
            # Only after the native trust decision. Test a page on a private
            # copy without issuing a command ticket or saving any guest data.
            try:
                self._run(record, "view", {"surface": "page", "selection": None}, preview=True)
            except channel.ProtocolError as error:
                raise Failure("invalid") from error
        with self.db:
            if op == "remove":
                self.db.execute("DELETE FROM view_tickets WHERE activation=?", (token,))
                self.db.execute("DELETE FROM checkpoint WHERE installation=?", (token,))
                self.db.execute("DELETE FROM providers WHERE installation=?", (token,))
                return
            if op == "disable":
                _check(record["enabled"], "stale")
                # Retire unspent offers. Keep admitted commands and their
                # outcomes, including an unknown that still fences new writes.
                self.db.execute("UPDATE view_tickets SET status='stale' "
                                "WHERE activation=? AND status IS NULL", (token,))
                self.views._prune()
            self.db.execute("UPDATE providers SET enabled=?,generation=? WHERE installation=?",
                            (op == "enable", opaque(), token))

    def catalog(self):
        rows = self.db.execute("SELECT id,name,generation,digest,enabled FROM providers ORDER BY id LIMIT 4")
        return {"providers": [dict(row, enabled=bool(row["enabled"])) for row in rows]}


def _check_display(request):
    _check(set(request) == {"op", "request"} and type(request["request"]) is dict)
    body = request["request"]
    _check(len(json.dumps(body, ensure_ascii=False).encode()) <= channel.display_limit(body))


def dispatch(root, request):
    _check(sys.version_info >= (3, 9), "unavailable")
    op = request.get("op")
    if request == {"op": "probe"}:
        return _probe()
    if op in ("enable", "disable", "remove"):
        fields = {"op", "id", "generation"}
        if op == "enable":
            fields.add("digest")
            _check(_hex(request.get("digest"), 64))
        _check(set(request) == fields and _package(request["id"]) and _hex(request["generation"]))
    elif op == "display":
        _check_display(request)
    elif op == "add":
        _check(set(request) == {"op", "source"})
        program = _validate(request["source"])
    else:
        _check(request == {"op": "list"})
    with _store(root, op == "add") as db:
        if db is None:
            if op == "list" or request.get("request") == {"op": "list"}:
                return {"providers": []}
            raise Failure("unavailable" if op == "display" else "stale")
        registry = Registry(db)
        if op == "display":
            return registry.display(request["request"])
        if op == "add":
            registry.add(*program)
        elif op != "list":
            registry.change(request)
        return registry.catalog()


def main(handler=dispatch, *, session_installs=False):
    os.umask(0o077)
    try:
        # A JSON string can encode a single source byte as a six-byte
        # escape. Allow this overhead only for the session installer.
        limit = channel.SESSION_PROGRAM_BYTES * 6 + 128 if session_installs else MAX_INPUT
        data = sys.stdin.buffer.read(limit + 1)
        _check(len(data) <= limit and len(sys.argv) == 2)
        request = _object(data.decode())
        _check(len(data) <= MAX_INPUT or
               (set(request) == {"op", "source"} and request["op"] == "add"
                and _header(request["source"]).get("api") == "provider.session/1"))
        reply = {"ok": handler(Path(sys.argv[1]), request)}
    except BlockingIOError:
        reply = {"error": "busy"}
    except Failure as error:
        reply = {"error": str(error)}
    except (ValueError, RecursionError):
        reply = {"error": "invalid"}
    except (OSError, sqlite3.Error):
        reply = {"error": "store"}
    except Exception:
        reply = {"error": "unavailable"}
    sys.stdout.buffer.write(json.dumps(reply, ensure_ascii=False, separators=(",", ":")).encode())


if __name__ == "__main__":
    main()
