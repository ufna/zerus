"""Compatible program changes for the trusted session/1 issuer.

The old generation drains existing reservations before retiring its inboxes.
Only a fresh, separately approved generation can originate subsequent effects.
"""
from contextlib import closing, suppress
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import tempfile
import time
import uuid

if __package__:
    from .channel import SESSION_PROGRAM_BYTES, ProtocolError, Worker
    from .checkpoint import _checkpoint, _freeze, _program
else:
    from channel import SESSION_PROGRAM_BYTES, ProtocolError, Worker
    from checkpoint import _checkpoint, _freeze, _program


_SCHEMA = """
CREATE TABLE IF NOT EXISTS release_state(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1), directory TEXT, version INTEGER NOT NULL,
 previous BLOB, previous_digest TEXT, previous_version INTEGER,
 candidate BLOB, candidate_digest TEXT, candidate_version INTEGER, candidate_id TEXT,
 rollback INTEGER, checkpoint_digest TEXT)
"""


def _check(condition, reason):
    if not condition:
        raise ProtocolError(reason)


def _exists(host):
    return host.db.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='release_state'"
    ).fetchone() is not None


def state_dir(host):
    if _exists(host):
        release = host.db.execute("SELECT directory FROM release_state").fetchone()
        if release and release[0]:
            path = host.root / ("data-" + str(uuid.UUID(release[0])))
            _check(path.is_dir() and not path.is_symlink(), "missing active checkpoint")
            return path
    return host.root / "data"


def pending(host):
    return _exists(host) and host.db.execute(
        "SELECT 1 FROM release_state WHERE candidate_id IS NOT NULL"
    ).fetchone() is not None


def clear(host):
    """Run inside Host.remove's transaction. Keep the current checkpoint."""
    if _exists(host):
        host.db.execute("""UPDATE release_state SET previous=NULL, previous_digest=NULL,
                           previous_version=NULL, candidate=NULL, candidate_digest=NULL,
                           candidate_version=NULL, candidate_id=NULL, rollback=NULL,
                           checkpoint_digest=NULL""")


class _Migration:
    """Worker.invoke accepts a single method response and has no dispatch loop."""

    def __init__(self, host, token, program):
        self.host = host
        self.token = token
        self.digest = sha256(program).hexdigest()

    def active(self, token):
        if token == self.token and self.host.active(self.host.generation):
            return {"digest": self.digest}
        return None


def _migrate(host, token, staged, program, source, target):
    with tempfile.TemporaryDirectory() as tmp:
        fixture = Path(tmp) / "migrate.py"
        fixture.write_bytes(program)
        port = _Migration(host, token, program)
        with closing(Worker(port, Path(tmp), token, fixture, True, state_dir=staged, session=True)) as worker:
            result = worker.invoke(port, "migrate", {"from": source, "to": target})
        _check(type(result.get("schema")) is int and result == {"schema": target}, "migration refused")


def _sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def _fingerprint(staged, *, flush=False):
    # Pin the complete copy during a possibly long wait for old receipts.
    # Flush children before naming the copy in SQLite.
    _checkpoint(staged)
    entries = []

    def visit(directory):
        for path in directory.iterdir():
            if path.is_dir():
                visit(path)
                digest = None
            else:
                with path.open("rb") as source:
                    digest = sha256(source.read()).hexdigest()
                    if flush:
                        os.fsync(source.fileno())
            entries.append((str(path.relative_to(staged)), digest))
        if flush:
            _sync_dir(directory)

    visit(staged)
    if flush:
        _sync_dir(staged.parent)
    return sha256(json.dumps(sorted(entries)).encode()).hexdigest()


def _can_rotate(host):
    # One owner can require the approved program for its entire lifetime.
    # Keep every grant open if that decision blocks an update or rollback.
    _check(not host.program_pinned(), "owner pinned the approved program")


def _compatible(host, old, program):
    _check(host.message_limits(program)[1] == host.message_limits(old)[1],
           "changing result text requires a fresh installation")
    _check(host.document_bytes(program) == host.document_bytes(old),
           "changing document access requires a fresh installation")
    _check(host.interrupt_enabled(program) == host.interrupt_enabled(old),
           "changing interrupt access requires a fresh installation")


def _stage(host, path, digest, schema, undo):
    # One exclusive lease for the source read, checkpoint copy and durable fence.
    # Receipt reconciliation changes the ledger only, never the private checkpoint.
    with host._lock():
        host._require()
        _can_rotate(host)
        _check(not pending(host), "finish the pending transition")
        _check(not host.unsettled(), "resolve outstanding input")
        host.db.execute(_SCHEMA)
        with host.db:
            host.db.execute("INSERT OR IGNORE INTO release_state(singleton,version) VALUES(1,1)")
        old = host.db.execute("SELECT * FROM installation").fetchone()
        release = host.db.execute("SELECT * FROM release_state").fetchone()
        _check(sha256(old["program"]).hexdigest() == old["digest"], "damaged program")
        if undo:
            _check(release["previous"] is not None, "no rollback")
            _check(digest == release["previous_digest"], "unapproved rollback")
            program, schema = release["previous"], release["previous_version"]
        else:
            if schema is None:
                schema = release["version"]
            program = _program(path, digest, schema, session=True)
        _check(0 < len(program) <= SESSION_PROGRAM_BYTES and digest != old["digest"]
               and sha256(program).hexdigest() == digest, "invalid replacement")
        _compatible(host, old["program"], program)
        token = str(uuid.uuid4())
        current, staged = state_dir(host), host.root / ("data-" + token)
        current.mkdir(mode=0o700, exist_ok=True)
        staged.mkdir(mode=0o700)
        try:
            with _freeze(current):
                _checkpoint(current, staged)
                if schema != release["version"]:
                    # The older release need not know any future schema.
                    migrator = old["program"] if undo else program
                    _migrate(host, token, staged, migrator, release["version"], schema)
                with _freeze(staged):
                    checkpoint = _fingerprint(staged, flush=True)
                with host.db:
                    host.db.execute("BEGIN IMMEDIATE")
                    host._require()
                    _check(not host.unsettled(), "resolve outstanding input")
                    host.db.execute("""UPDATE release_state SET candidate=?, candidate_digest=?,
                                       candidate_version=?, candidate_id=?, rollback=?, checkpoint_digest=?""",
                                    (program, digest, schema, token, int(undo), checkpoint))
                    host._decision("stage", "approved", request=token, digest=digest, version=schema)
        finally:
            # A commit can succeed even if its acknowledgement was lost.
            if not host.db.execute("SELECT 1 FROM release_state WHERE candidate_id=?", (token,)).fetchone():
                shutil.rmtree(staged)
    return resume(host)


def upgrade(host, path, digest, schema=None):
    """Approve this digest within the original scope. Preserve the schema by default."""
    return _stage(host, path, digest, schema, False)


def rollback(host, digest):
    """One reverse migration from the latest state under a fresh generation."""
    return _stage(host, None, digest, None, True)


def _candidate_path(host, release):
    try:
        token = str(uuid.UUID(str(release["candidate_id"])))
    except ValueError as exc:
        raise ProtocolError("invalid migration directory") from exc
    _check(token == release["candidate_id"] and token not in (host.generation, release["directory"]),
           "invalid migration directory")
    return host.root / ("data-" + token)


def cancel(host):
    """Discard a pending copy only while the original installation still owns its inboxes."""
    with host._lock():
        with host.db:
            host.db.execute("BEGIN IMMEDIATE")
            host._current()
            host._require()
            _check(pending(host), "no pending transition")
            release = host.db.execute("SELECT * FROM release_state").fetchone()
            host.db.execute("""UPDATE release_state SET candidate=NULL, candidate_digest=NULL,
                               candidate_version=NULL, candidate_id=NULL, rollback=NULL,
                               checkpoint_digest=NULL""")
            host._decision("cancel", "confirmed", request=release["candidate_id"],
                           digest=release["candidate_digest"], version=release["candidate_version"])
        # A damaged path can strand a private copy. Never follow a substituted link.
        with suppress(ProtocolError, OSError):
            staged = _candidate_path(host, release)
            if staged.is_symlink():
                staged.unlink()
            elif shutil.rmtree.avoids_symlink_attacks:
                shutil.rmtree(staged)
    return "active"


def _draining(host):
    return (host.db.execute("""SELECT 1 FROM effects WHERE op='start'
                               AND state NOT IN ('confirmed','refused') LIMIT 1""").fetchone()
            or host.db.execute("""SELECT 1 FROM effects WHERE op='interrupt'
                                  AND state IN ('reserved','unknown') LIMIT 1""").fetchone()
            or host.db.execute("""SELECT 1 FROM effects WHERE op='send' AND result IS NULL
                                  AND state!='refused' LIMIT 1""").fetchone())


def _deadline(host, old):
    _check(time.time() < old["expires"] and time.monotonic() < host._until, "expired transition")


def _verified(host):
    old = host.db.execute("SELECT * FROM installation").fetchone()
    release = host.db.execute("SELECT * FROM release_state").fetchone()
    staged = _candidate_path(host, release)
    _check(staged.is_dir() and not staged.is_symlink(), "missing migration")
    with _freeze(staged):
        _check(_fingerprint(staged) == release["checkpoint_digest"], "damaged migration")
    program = release["candidate"]
    _check(isinstance(program, bytes) and 0 < len(program) <= SESSION_PROGRAM_BYTES
           and sha256(program).hexdigest() == release["candidate_digest"]
           and release["candidate_digest"] != old["digest"]
           and type(release["candidate_version"]) is int and 1 <= release["candidate_version"] < 2**31,
           "damaged candidate")
    _compatible(host, old["program"], program)
    _deadline(host, old)
    return old, release


def _rotate(host):
    # Every old authorization must close before a successor can be enrolled.
    # A disconnect or crash here leaves a resumable, non-dispatching installation.
    _can_rotate(host)
    host._revoke_owners("updating")

    old_dir = state_dir(host)
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        host._current()
        _check(host._status() == "updating" and not host.unsettled(), "interrupted transition")
        old, release = _verified(host)
        token = release["candidate_id"]
        digest = release["candidate_digest"]
        # A zero budget still needs the correct program identity for views.
        # Keep those owners closed, without any inbox grant.
        for row in host.db.execute("SELECT machine,approval,grant_id FROM owners").fetchall():
            approval = json.loads(row["approval"])
            if old["budget"]:
                _check(row["grant_id"] and "slots" in approval, "no prior authorization")
                approval["previous"] = dict(grant=row["grant_id"], key=approval["key"])
            else:
                approval.pop("previous", None)
            approval.update(key=str(uuid.uuid4()), generation=token, sha256=digest, limit=old["budget"])
            host.db.execute("""UPDATE owners SET approval=?, grant_id=NULL, attempted=0, closed=?
                               WHERE machine=?""",
                            (json.dumps(approval).encode(), not old["budget"], row["machine"]))
        previous = ((None, None, None) if release["rollback"] else
                    (old["program"], old["digest"], release["version"]))
        host.db.execute("""UPDATE release_state SET directory=candidate_id, version=candidate_version,
                           previous=?, previous_digest=?, previous_version=?, candidate=NULL,
                           candidate_digest=NULL, candidate_version=NULL, candidate_id=NULL, rollback=NULL,
                           checkpoint_digest=NULL""",
                        previous)
        host.db.execute("UPDATE installation SET generation=?, digest=?, program=?, state=?",
                        (token, digest, release["candidate"], "enrolling" if old["budget"] else "active"))
        host._transition(token, old, release)
        _deadline(host, old)
    host.generation = token
    shutil.rmtree(old_dir, ignore_errors=True)


def resume(host):
    """Poll a previously reviewed transition. Never issue or replay a session effect."""
    with host._lock():
        host._current()
        if host._status() == "active":
            with host.db:
                host.db.execute("BEGIN IMMEDIATE")
                host._require()
                if not pending(host):
                    return "active"
                _can_rotate(host)
                if _draining(host):
                    return "pending"
                _check(not host.unsettled(), "resolve outstanding input")
                # Damage found before revoking any inbox leaves cancel() available.
                _verified(host)
                host.db.execute("UPDATE installation SET state='updating'")
        if host._status() == "updating":
            _rotate(host)
    if host._status() == "enrolling":
        host.enroll()
    host._require()
    return "active"
