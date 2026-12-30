"""Trusted provider-side repository approval for the disposable build fixture.

No wire endpoint: only the trusted operator may approve the exact proposal.
Uses the existing session Host's installation, storage and serialization.
"""
import json
import stat
import uuid

from provider_build import BASE, _read, _require, git
from review_git import _base, repository


_SCHEMA = """CREATE TABLE IF NOT EXISTS repository_approvals(
 token TEXT PRIMARY KEY, lease TEXT UNIQUE, activation TEXT, scope BLOB,
 status TEXT NOT NULL CHECK(status IN ('approved','unknown','confirmed','revoked')))
"""


def _encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii")


def _active(host):
    host._current()
    active = host.active(host.generation)
    _require(active is not None, "inactive_repository_authority")
    # A staged switch already fences repository effects, even while sessions drain.
    if host._has("release_state"):
        _require(not host.db.execute(
            "SELECT 1 FROM release_state WHERE candidate_id IS NOT NULL LIMIT 1"
        ).fetchone(), "repository_switch_pending")
    return active


def _proposal(host, job, request, receipt):
    active = _active(host)
    job.verify(request, receipt)
    _require(_active(host) == active, "changed_repository_authority")
    review = json.loads(job._packet)
    return dict(operation="create-isolated-result-ref/1", activation=host.generation,
                program=active["digest"], repository=review["repo"], base=review["base"],
                head=review["commit"], review=review, work=receipt,
                resultRef="refs/provider-results/" + receipt["lease"])


def proposal(host, job, request, receipt):
    """Read exact scope for a separate trusted approval; grants no authority."""
    with host._lock():
        return json.loads(_encode(_proposal(host, job, request, receipt)))


def approve(host, job, request, receipt, reviewed):
    """Trusted caller has explicitly approved this exact proposal, not just a build."""
    with host._lock():
        expected = _proposal(host, job, request, receipt)
        _require(_encode(reviewed) == _encode(expected), "unapproved_repository_scope")
        token = uuid.uuid4().hex
        with host.db:
            host.db.execute("BEGIN IMMEDIATE")
            _active(host)
            host.db.execute(_SCHEMA)
            # One approval per live work lease, including failed/unknown attempts.
            host.db.execute("INSERT INTO repository_approvals VALUES(?,?,?,?,'approved')",
                            (token, receipt["lease"], host.generation, _encode(expected)))
        return token


def status(host, token):
    """Read recorded evidence only, without requiring or reopening a work context.

    This is history, not current repository verification or permission to write.
    An unknown outcome stays unknown regardless of any ref's presence or absence.
    """
    _require(isinstance(token, str) and 0 < len(token) <= 128, "invalid_repository_token")
    if not host._has("repository_approvals"):
        return dict(status="missing")
    row = host.db.execute("SELECT status,activation,scope FROM repository_approvals WHERE token=?",
                          (token,)).fetchone()
    if row is None:
        return dict(status="missing")
    return dict(status=row["status"], activation=row["activation"], scope=json.loads(row["scope"]))


def revoke(host, token):
    """Revoke unused approval and return its recorded status and evidence."""
    with host._lock(), host.db:
        prior = status(host, token)
        if prior["status"] == "approved":
            host.db.execute("UPDATE repository_approvals SET status='revoked' "
                            "WHERE token=? AND status='approved'", (token,))
        return status(host, token)


def publish(host, token, job, request, receipt):
    """Verify original work then conditionally create one nonbranch local ref.

    An interrupted write is never retried, even when the ref looks absent.
    A successful duplicate only reads and verifies the original result.
    """
    with host._lock():
        expected = _proposal(host, job, request, receipt)
        _require(host._has("repository_approvals"), "missing_repository_authority")
        row = host.db.execute("SELECT * FROM repository_approvals WHERE token=?", (token,)).fetchone()
        _require(row is not None and row["activation"] == host.generation
                 and row["scope"] == _encode(expected), "wrong_repository_authority")
        _require(row["status"] in ("approved", "confirmed"), "repository_attempt_fenced")
        ref, head = expected["resultRef"], expected["head"]
        if row["status"] == "confirmed":
            _require(_observed(job, ref) == head, "changed_published_result")
            return dict(status="confirmed", ref=ref, head=head)
        with host.db:
            host.db.execute("BEGIN IMMEDIATE")
            _active(host)
            host.db.execute("UPDATE repository_approvals SET status='unknown' WHERE token=?", (token,))
        # Host.revoke first writes 'closing' before acquiring the operator lock.
        # Keep SQLite's writer lease across final checks and Git, so revocation
        # either fences this attempt or waits for this admitted write to settle.
        with host.db:
            host.db.execute("BEGIN IMMEDIATE")
            _require(_encode(_proposal(host, job, request, receipt)) == row["scope"],
                     "changed_repository_scope")
            transaction = (f"start\nverify {BASE} {expected['base']}\n"
                           f"verify refs/heads/candidate {head}\nverify HEAD {head}\n"
                           f"create {ref} {head}\nprepare\n").encode("ascii")
            def prepared():
                _direct_refs(job, expected)
                # Artifact verification and reference inspection take time. Check
                # the existing activation's wall and monotonic expiry last.
                _active(host)
                return True
            git(job.checkout, "update-ref", "--no-deref", "--stdin", data=transaction,
                verify_prepared=prepared)
            _require(_observed(job, ref) == head, "unknown_repository_publication")
            host.db.execute("UPDATE repository_approvals SET status='confirmed' WHERE token=?", (token,))
        return dict(status="confirmed", ref=ref, head=head)


def _observed(job, ref):
    raw = git(job.checkout, "for-each-ref", "--count=2",
              "--format=%(refname)%00%(objectname)%00%(symref)", "--", ref)
    fields = raw.split(b"\0")
    if len(fields) == 3 and fields[0] == ref.encode() and fields[2] == b"\n":
        return fields[1].decode("ascii")
    return None


def _direct_refs(job, expected):
    """Called only while Git holds every prepared reference lock."""
    common, identity = repository(job.checkout)
    _require(identity == expected["repository"], "changed_repository")
    _require(_read(job._admin / "HEAD", 128) == (expected["head"] + "\n").encode("ascii"),
             "symbolic_repository_head")
    _require(_base(job.checkout, BASE).decode("ascii") == expected["base"]
             and _base(job.checkout, "refs/heads/candidate").decode("ascii") == expected["head"],
             "changed_repository_refs")
    # for-each-ref omits dangling symbolic refs. Inspect the loose name too,
    # including parent symlinks, before asserting the destination is absent.
    path = common
    parts = expected["resultRef"].split("/")
    for index, part in enumerate(parts):
        path = path / part
        try:
            info = path.lstat()
        except FileNotFoundError:
            break
        _require(index < len(parts) - 1 and stat.S_ISDIR(info.st_mode),
                 "existing_repository_result")
    _require(not git(job.checkout, "for-each-ref", "--count=1", "--format=%(refname)",
                     "--", expected["resultRef"]), "existing_repository_result")
