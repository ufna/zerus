"""Offline provider lifecycle. Only the operator can change an approved program.

A scope is the original Lab grant. Its handles, limits and journal survive an
update. An activation is a *single* binding of a program and a state directory
to that scope. Even rollback creates a new activation and migrates forward
from the most recent checkpoint. The newer release implements both directions.
No worker gets a portable grant token. A portable worker may finish private
writes after supervisor death. Its directory lock prevents a competing copy,
but does not terminate the worker or confine trusted code.
"""

from contextlib import closing, contextmanager
import fcntl
from hashlib import sha256
import os
from pathlib import Path
import shutil
import stat
import tempfile

if __package__:
    from .channel import PROGRAM_BYTES, SESSION_PROGRAM_BYTES, ProtocolError, Worker
    from .lab import opaque
else:
    from channel import PROGRAM_BYTES, SESSION_PROGRAM_BYTES, ProtocolError, Worker
    from lab import opaque


SCHEMA = """
CREATE TABLE IF NOT EXISTS provider_heads (
  package TEXT, project TEXT, scope TEXT NOT NULL UNIQUE, activation TEXT NOT NULL UNIQUE,
  version INTEGER NOT NULL, digest TEXT NOT NULL, program BLOB NOT NULL,
  undo_version INTEGER, undo_digest TEXT, undo_program BLOB,
  PRIMARY KEY(package, project)
);
"""


def _program(path, digest, schema, *, session=False):
    if type(schema) is not int or not 1 <= schema < 2**31:
        raise ProtocolError("invalid state schema")
    limit = SESSION_PROGRAM_BYTES if session else PROGRAM_BYTES
    with Path(path).open("rb") as source:
        code = source.read(limit + 1)
    if not code or len(code) > limit or sha256(code).hexdigest() != digest:
        raise ProtocolError("unapproved fixture")
    return code


def _checkpoint(source, destination=None):
    """Bound the disposable copy, including private SQLite sidecars."""
    pending = [source]
    entries, size = 0, 0
    while pending:
        for path in pending.pop().iterdir():
            entries += 1
            info = path.lstat()
            directory = stat.S_ISDIR(info.st_mode)
            if directory:
                pending.append(path)
            elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                size += info.st_size
            else:
                raise ProtocolError("unsupported state entry")
            if entries > 128 or size > 16 * 1024 * 1024:
                raise ProtocolError("state copy limit")
            if destination is not None:
                target = destination / path.relative_to(source)
                if directory:
                    target.mkdir(mode=0o700)
                else:
                    shutil.copyfile(path, target)


@contextmanager
def _freeze(state):
    """A surviving worker may still hold this directory after its parent exits."""
    fd = os.open(state, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ProtocolError("checkpoint busy") from error
        yield
    finally:
        os.close(fd)


class _Binding:
    """Only valid while the supervisor owns this scope's exclusive lease."""

    def __init__(self, owner, row):
        self.owner = owner
        self.row = row
        self.open = True

    def active(self, token):
        if self.open and token == self.row["activation"] and self.owner.active(token):
            return self.row
        return None

    def connect(self, token):
        call = self.owner.host.connect(self.row["scope"])

        def dispatch(request):
            if not self.active(token):
                raise ProtocolError("inactive installation")
            return call(request)

        return dispatch


class _Migration:
    """No operation channel, including for a still-current source activation."""

    def __init__(self, source, token, digest):
        self.source = source
        self.token = token
        self.digest = digest

    def active(self, token):
        if token == self.token and self.source.active(self.source.row["activation"]):
            return {"digest": self.digest}
        return None

    def connect(self, token):
        raise ProtocolError("migration has no operations")


class Lifecycle:
    """One trusted supervisor per connection, sharing a private root across restarts."""

    def __init__(self, lab, root, isolate=False):
        self.host = lab
        self.root = Path(root).resolve()
        self.root.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.isolate = isolate
        self.host.db.executescript(SCHEMA)

    def current(self, package, project):
        # A disabled installation stays addressable for revocation and removal.
        row = self.host.row("SELECT activation FROM provider_heads WHERE package=? AND project=?",
                            package, project)
        return row[0] if row else None

    def scope(self, token):
        """For trusted result ingress only, never provided to a worker."""
        row = self.host.row("SELECT scope FROM provider_heads WHERE activation=?", token)
        if not row:
            raise ProtocolError("stale activation")
        return row[0]

    def active(self, token):
        row = self.host.row("SELECT scope FROM provider_heads WHERE activation=?", token)
        return bool(row and self.host.active(row[0]))

    @contextmanager
    def _lease(self, token, *, retiring=False):
        # Serialize steps, checkpoint copies and activation changes per scope.
        # Look up the token again after waiting. Other scopes retain their own locks.
        scope = self.scope(token)
        with (self.root / (scope + ".lock")).open("ab") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            row = self.host.row("SELECT * FROM provider_heads WHERE activation=? AND scope=?",
                                token, scope)
            if not row or (not retiring and not self.host.active(scope)):
                raise ProtocolError("inactive installation")
            binding = _Binding(self, row)
            try:
                yield binding
            finally:
                binding.open = False

    @contextmanager
    def _stage(self):
        token = opaque()
        state = self.root / token
        state.mkdir(mode=0o700)
        try:
            yield token
        finally:
            # Publication may have committed even if the caller lost the reply.
            if not self.host.row("SELECT 1 FROM provider_heads WHERE activation=?", token):
                shutil.rmtree(state, ignore_errors=True)

    def install(self, review, path, schema=1):
        program = _program(path, review.digest, schema)
        with self._stage() as token:
            def activate(scope):
                if self.current(review.package, review.project):
                    raise ProtocolError("remove the disabled installation first")
                self.host.db.execute(
                    "INSERT INTO provider_heads VALUES(?,?,?,?,?,?,?,NULL,NULL,NULL)",
                    (review.package, review.project, scope, token, schema, review.digest, program))
                self.host._stop("installing")

            self.host.trust(review, on_grant=activate)
            self.host._stop("installed")
            return token

    def _state(self, token):
        path = self.root / token
        if path.is_symlink() or not path.is_dir():
            raise ProtocolError("missing private state")
        return path

    def _worker(self, port, token, program):
        # Worker rechecks the digest and stages its own immutable input.
        with tempfile.NamedTemporaryFile(dir=self.root) as file:
            file.write(program)
            file.flush()
            return Worker(port, self.root, token, Path(file.name), self.isolate,
                          state_dir=self._state(token))

    def step(self, token, effects):
        with self._lease(token) as port:
            with closing(self._worker(port, token, port.row["program"])) as worker:
                return worker.step(port, effects)

    def invoke(self, token, method, event):
        if method not in ("view", "command", "outcome"):
            raise ProtocolError("invalid method")
        with self._lease(token) as port:
            with closing(self._worker(port, token, port.row["program"])) as worker:
                return worker.invoke(port, method, event)

    def upgrade(self, token, path, digest, schema):
        program = _program(path, digest, schema)
        with self._lease(token) as port:
            return self._replace(port, schema, digest, program, undo=False)

    def rollback(self, token):
        with self._lease(token) as port:
            old = port.row
            if old["undo_program"] is None:
                raise ProtocolError("no rollback")
            return self._replace(port, old["undo_version"], old["undo_digest"],
                                 old["undo_program"], undo=True)

    def _replace(self, source, schema, digest, program, *, undo):
        old = source.row
        if sha256(program).hexdigest() != digest:
            raise ProtocolError("damaged fixture")
        current = self._state(old["activation"])
        with _freeze(current), self._stage() as token:
            staged = self._state(token)
            _checkpoint(current, staged)
            if schema != old["version"]:
                # The prior release could not anticipate the newer schema.
                port = _Migration(source, token, old["digest"] if undo else digest)
                migrator = old["program"] if undo else program
                with closing(self._worker(port, token, migrator)) as worker:
                    result = worker.invoke(port, "migrate", {"from": old["version"], "to": schema})
                if type(result.get("schema")) is not int or result != {"schema": schema}:
                    raise ProtocolError("migration refused")
                _checkpoint(self._state(token))

            previous = ((None, None, None) if undo else
                        (old["version"], old["digest"], old["program"]))
            with self.host.db:
                self.host.db.execute("BEGIN IMMEDIATE")
                if not source.active(old["activation"]):
                    raise ProtocolError("inactive installation")
                if (self.host.row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='view_tickets'")
                        and self.host.row("SELECT 1 FROM view_tickets WHERE activation=? "
                                          "AND status='unknown'", old["activation"])):
                    raise ProtocolError("resolve outstanding view command before switching versions")
                self.host.db.execute(
                    "UPDATE provider_heads SET activation=?,version=?,digest=?,program=?,"
                    "undo_version=?,undo_digest=?,undo_program=? WHERE activation=?",
                    (token, schema, digest, program, *previous, old["activation"]))
                self.host._stop("activating")
            shutil.rmtree(current, ignore_errors=True)
            self.host._stop("activated")
            return token

    def disable(self, token):
        # Fence admissions before waiting for a worker or its checkpoint.
        # The guard runs under the same write transaction as revocation.
        scope = self.scope(token)

        def guard():
            if self.scope(token) != scope:
                raise ProtocolError("stale activation")

        return self.host.revoke(scope, guard=guard)

    def remove(self, token):
        if self.disable(token) != "revoked":
            return "pending"
        with self._lease(token, retiring=True), _freeze(self._state(token)):
            with self.host.db:
                self.host.db.execute("DELETE FROM provider_heads WHERE activation=?", (token,))
            # Disposable fixtures only. Lab retains receipts and the revoked scope.
            shutil.rmtree(self.root / token, ignore_errors=True)
            return "removed"
