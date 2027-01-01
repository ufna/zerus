"""Trusted local source-archive check for WhiteWh's external build gate.

Run separately from the installed provider. Only the operator's notify API
can deliver a verdict. No session actions, source hooks or project code run.
"""

import argparse
from contextlib import closing, ExitStack
import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import stat
import sys
import tarfile
import tempfile

if __package__:
    from .configure import recognized, checkpoint_team, desktop_package
    from .whitewh import FREE_BUILD, pipeline_stages
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from configure import recognized, checkpoint_team, desktop_package
    from whitewh import FREE_BUILD, pipeline_stages
    sys.path.pop(0)

CHECKOUT = Path(__file__).resolve().parents[2]
PROGRAM = Path(__file__).resolve().with_name("whitewh.py")
sys.path[:0] = [str(CHECKOUT), str(CHECKOUT / "examples/provider-build")]
try:
    from provider_build import ReviewError, _pin, _read, _require, _sha, git
    from review_git import identity_of, repository
    from scripts.extensions.provider_lab import channel, session_host, session_update
finally:
    del sys.path[:2]


RECIPE = "whitewh.source-tar/1"
SETTLE_SECONDS = 100


class ToolHost(session_host.Host):
    """Wait for a parallel owner call before recording a measured result."""

    def _lock(self, seconds=SETTLE_SECONDS):
        # Host.notify takes the default lease. Admission still passes an
        # explicit short timeout. Only lock acquisition waits, never replay.
        return super()._lock(seconds=seconds)


MAX_BLOB = 16 << 20
MAX_TOTAL = 256 << 20
MAX_ARCHIVE = 320 << 20
MAX_FILES = 16384
SCHEMA = """CREATE TABLE IF NOT EXISTS whitewh_archives(
 ticket TEXT PRIMARY KEY, request TEXT UNIQUE NOT NULL, scope BLOB NOT NULL,
 scope_digest TEXT NOT NULL, receipt BLOB, payload TEXT)"""


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def validate_ticket(ticket):
    _require(isinstance(ticket, str) and re.fullmatch("[0-9a-f]{32}", ticket), "invalid_ticket")


def manifest(repo, head, *, require_head=True, paths=None):
    """Describe committed files only. No checkout filters or archive attributes."""
    _require(re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", head), "invalid_head")
    _, identity = repository(repo)
    selected = git(repo, "rev-parse", "--verify", "HEAD").strip()
    _require((not require_head or selected == head.encode()) and git(repo, "cat-file", "-t", head) == b"commit\n",
             "changed_head")
    tree = git(repo, "rev-parse", "--verify", head + "^{tree}").strip()
    _require(re.fullmatch(b"[0-9a-f]+", tree) and len(tree) == len(head), "invalid_tree")
    if paths is None:
        listing = git(repo, "ls-tree", "-rlz", "--full-tree", tree.decode(), limit=8 << 20)
    else:
        # A reviewed affected build can name source roots in a much larger tree.
        # Ask Git only about those roots, including when obtaining object sizes.
        _require(type(paths) is list and 1 <= len(paths) <= 32 and all(
            type(p) is str and 0 < len(p) <= 240 and p.isprintable()
            and all(part.lower() not in ("", ".", "..", ".git") for part in p.removesuffix("/").split("/"))
            for p in paths), "invalid_source_paths")
        listing = git(repo, "--literal-pathspecs", "ls-tree", "-rlz", "--full-tree", tree.decode(),
                      "--", *paths, limit=8 << 20)
    entries, seen, size = [], set(), 0
    for line in listing.split(b"\0"):
        if not line:
            continue
        meta, _, raw = line.partition(b"\t")
        fields = meta.split()
        _require(len(fields) == 4 and fields[0] in (b"100644", b"100755") and fields[1] == b"blob"
                 and len(fields[2]) == len(head) and re.fullmatch(b"[0-9a-f]+", fields[2])
                 and fields[3].isdigit(), "unsupported_entry")
        name = raw.decode("utf-8")
        parts = name.split("/")
        _require(name.isprintable() and len(raw) <= 1024 and len(parts) <= 32 and "\\" not in name
                 and all(part.lower() not in ("", ".", "..", ".git") for part in parts)
                 and name not in seen, "unsafe_path")
        seen.add(name)
        length = int(fields[3])
        size += length
        _require(length <= MAX_BLOB and size <= MAX_TOTAL and len(seen) <= MAX_FILES, "source_limit")
        entries.append((name, int(fields[0][-3:], 8), fields[2], length))
    _require(entries, "empty_source")
    source = dict(repository=identity, checkout=identity_of(repo, repo.stat()), head=head,
                  tree=tree.decode(), files=len(entries), sourceBytes=size, listingSha256=_sha(listing))
    if paths is not None:
        covered = {name for p in paths for name in seen if (name.startswith(p) if p.endswith("/") else name == p)}
        _require(seen == covered and all(any(name.startswith(p) for name in seen) if p.endswith("/")
                                        else p in seen for p in paths), "incomplete_source_selection")
        source["paths"] = paths
    return source, entries


def verify_blob(data, oid, length):
    algorithm = "sha1" if len(oid) == 40 else "sha256"
    digest = hashlib.new(algorithm)
    digest.update(b"blob %d\0" % length)
    digest.update(data)
    _require(len(data) == length and digest.hexdigest().encode() == oid, "changed_blob")


def checkout(repo, entries, destination):
    """Materialize an independent tree. Never register or move a source worktree."""
    start = 0
    while start < len(entries):
        end, size = start, 0
        while end < len(entries) and end - start < 512 and size < (4 << 20):
            size += entries[end][3]
            end += 1
        batch = entries[start:end]
        response = git(repo, "cat-file", "--batch", data=b"".join(row[2] + b"\n" for row in batch),
                       limit=size + len(batch) * 128, timeout=20)
        pos = 0
        for name, mode, oid, length in batch:
            header = oid + b" blob %d\n" % length
            _require(response.startswith(header, pos), "wrong_blob")
            pos += len(header)
            data = response[pos:pos + length]
            pos += length
            verify_blob(data, oid, length)
            _require(response[pos:pos + 1] == b"\n", "truncated_blob")
            pos += 1
            path = destination / name
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as stream:
                stream.write(data)
        _require(pos == len(response), "unexpected_blob")
        start = end


class ArchiveSink:
    """Hash the writer's intended bytes, including headers and trailing blocks."""

    def __init__(self, stream):
        self.stream = stream
        self.digest = hashlib.sha256()

    def tell(self):
        return self.stream.tell()

    def write(self, data):
        _require(self.tell() + len(data) <= MAX_ARCHIVE, "archive_limit")
        self.digest.update(data)
        return self.stream.write(data)


def archive(entries, folder, artifact):
    with artifact.open("xb") as stream:
        sink = ArchiveSink(stream)
        with tarfile.open(fileobj=sink, mode="w:", format=tarfile.PAX_FORMAT) as output:
            for name, mode, oid, length in entries:
                data = _read(folder / name, MAX_BLOB)
                verify_blob(data, oid, length)
                info = tarfile.TarInfo(name)
                info.mode, info.size = mode, length
                output.addfile(info, io.BytesIO(data))
        stream.flush()
        return sink.digest.hexdigest(), os.fstat(stream.fileno())


def artifact_digest(path, pin):
    digest = hashlib.sha256()
    with open(path, "rb", opener=lambda name, flags: os.open(
            name, flags | os.O_NOFOLLOW | os.O_NONBLOCK)) as stream:
        info = os.fstat(stream.fileno())
        _require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and os.path.samestat(info, pin)
                 and info.st_ctime_ns == pin.st_ctime_ns and 0 < info.st_size <= MAX_ARCHIVE,
                 "changed_artifact")
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
        _require(stream.tell() == info.st_size and path.lstat().st_ctime_ns == pin.st_ctime_ns
                 and os.path.samestat(path.lstat(), pin), "changed_artifact")
    return digest.hexdigest()


def verify(entries, folder, artifact, pin, digest):
    """Read back ordered paths, modes, lengths and every archived byte."""
    _require(artifact_digest(artifact, pin) == digest, "changed_artifact")
    with tarfile.open(artifact, mode="r:") as result:
        for name, mode, oid, length in entries:
            item = result.next()
            _require(item is not None and item.type == tarfile.REGTYPE and item.name == name
                     and item.mode == mode and item.size == length, "unexpected_member")
            with result.extractfile(item) as stream:
                data = stream.read(length + 1)
            verify_blob(data, oid, length)
            _require(_read(folder / name, MAX_BLOB) == data, "changed_checkout")
        _require(result.next() is None, "extra_member")
    _require(artifact_digest(artifact, pin) == digest, "changed_artifact")


def gate(host, ticket, *, measured=False):
    """Inspect this exact known provider under the host lease. Never call step."""
    return _inspect(host, ticket, measured=measured, allow_landing=False)


def exportable(host, ticket):
    """Keep the original Build ticket available to the operator during Land."""
    _inspect(host, ticket, measured=True, allow_landing=True)


DEFAULT_PACKAGE = "whitewh.teams"


def package_for(host):
    """Only an attached desktop journal can select a named installation."""
    record = getattr(host, "record", None)
    return record["id"] if record is not None else DEFAULT_PACKAGE


def reviewed_program(host, program):
    package = package_for(host)
    installed = getattr(host, "record", None) is not None
    if package == DEFAULT_PACKAGE:
        return recognized(program, installed=installed)
    prefix = DEFAULT_PACKAGE + "-"
    return package.startswith(prefix) and recognized(program, desktop_key=package[len(prefix):], installed=installed)


def require_installation(host):
    """Bind actions and late receipts to the original package, even after the gate closes."""
    if sys.platform == "darwin":
        _require(getattr(host, "record", None) is not None, "wrong_installation")
    install = host.control(limit=1)
    _require(install and install[0]["action"] == "install" and
             install[0]["package"] == package_for(host), "wrong_installation")
    return install[0]


def checked_team(db, program, *, minimum=1):
    try:
        return checkpoint_team(db, program, minimum=minimum)
    except (ValueError, KeyError, TypeError, IndexError):
        raise ReviewError("unsupported_checkpoint") from None


def commit_requirement(host, task):
    """Keep the Work receipt, downstream checks and build on the same Git objects."""
    commit = task.get("commit")
    if not host._has("whitewh_commits"):
        _require(not commit, "missing_commit_journal")
        return None
    policy = json.loads(host.db.execute("SELECT policy FROM whitewh_branches").fetchone()[0])
    _require(policy.get("pinReviews") and policy["generation"] == host.generation, "changed_branch_policy")
    area = policy["slots"].get(str(task["owner"]))
    if not area:
        _require(not commit, "unexpected_commit")
        return None
    row = host.db.execute("""SELECT c.work,c.base,c.head FROM whitewh_commits c
                             JOIN effects e ON c.work=e.id AND e.generation=?
                             WHERE c.slot=? AND c.task=? AND c.attempt=? AND c.applied=1
                             AND e.state='confirmed' AND e.result=1""",
                          (host.generation, task["owner"], task["n"], task["ordinal"])).fetchone()
    _require(row and row[2] and row[1] == policy["head"]
             and commit == dict(work=row[0], base=row[1], head=row[2]), "unverified_commit")
    return dict(commit, repository=area["pin"]["repository"])


def check_commit(commit, source, *, edits=False, base=None):
    if commit:
        _require(not edits and (base is None or base == commit["base"])
                 and all(source[k] == commit[k] for k in ("head", "repository")), "different_review_commit")


def _inspect(host, ticket, *, measured, allow_landing, stage="build", expected_attempt=None):
    _require(stage == "build" or (stage == "command" and not allow_landing), "wrong_stage")
    if expected_attempt is None:
        validate_ticket(ticket)
    else:
        _require(ticket is None and stage == "command", "wrong_stage")
    host._current()
    active = host.active(host.generation)
    _require(active and not session_update.pending(host) and not host.unsettled(), "inactive_operator")
    install = require_installation(host)
    program = host.db.execute("SELECT program FROM installation").fetchone()[0]
    _require(active["digest"] == _sha(program) and reviewed_program(host, program), "unreviewed_program")
    checkpoint = host.state_dir / "checkpoint"
    _require(checkpoint.is_file() and not checkpoint.is_symlink() and
             checkpoint.with_name("checkpoint.initialized").is_file(), "missing_gate")
    with closing(sqlite3.connect(checkpoint.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        team = checked_team(db, program)
        current = team["gate"]
        if expected_attempt is not None:
            _require(current and current["kind"] == stage and
                     (current["task"], current["ordinal"]) == expected_attempt, "stale_gate")
            ticket = current["ticket"]
            validate_ticket(ticket)
        _require(current and ((current["kind"] == stage and current["ticket"] == ticket)
                              or (allow_landing and current["kind"] == "land")), "stale_gate")
        n, ordinal = current["task"], current["ordinal"]
        key = f"{stage}-{n}-{ordinal}"
        run = db.execute("SELECT id,task,ordinal,kind,state FROM stage_run WHERE ticket=?", (ticket,)).fetchone()
        task = json.loads(db.execute("SELECT data FROM task WHERE number=?", (n,)).fetchone()[0])
        waiting = current["kind"] == stage
        _require(run == (key, n, ordinal, stage, "gate" if waiting else "passed")
                 and current["id"] == f"{current['kind']}-{n}-{ordinal}"
                 and task["state"] == "gate" and task["ordinal"] == ordinal and task["run"] == current["id"],
                 "changed_gate")
        landing = "land" in pipeline_stages(team, task)
        if stage == "command":
            steps = pipeline_stages(team, task)
            _require(1 <= task["index"] <= len(steps) <= 5 and steps[task["index"] - 1] == stage
                     and len(set(steps)) == len(steps) and set(steps) <= {"review", "test", "lead", "verify", "command"}
                     and not team["paused"] and not team["error"], "changed_gate")
        _require(not landing or measured, "need_full_committed_run")
        phase_build = task["pipeline"] == FREE_BUILD
        _require(not phase_build or measured, "need_fresh_phase_build")
    result = dict(installation=install["generation"], project=install["project"],
                  generation=host.generation, program=active["digest"], ticket=ticket,
                  task=n, attempt=ordinal, taskSha256=_sha(canonical(task)))
    if install["package"] != DEFAULT_PACKAGE:
        result["package"] = install["package"]
    if stage == "command":
        result["stages"] = steps
    if commit := commit_requirement(host, task):
        result["reviewCommit"] = commit
    if landing:
        result["requiresLanding"] = True
    if phase_build:
        result["requiresFreshBuild"] = True
    return result


def proposal(host, repo, head, ticket):
    """Preview a specific source check without running the scheduler or reserving work."""
    source, entries = manifest(repo, head)
    with host._lock(seconds=1):
        scope = dict(gate(host, ticket), source=source, recipe=RECIPE)
        check_commit(scope.get("reviewCommit"), source)
    return dict(scope=scope, scopeSha256=_sha(canonical(scope))), entries


def _row(db, ticket):
    validate_ticket(ticket)
    if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='whitewh_archives'").fetchone():
        return None
    return db.execute("SELECT * FROM whitewh_archives WHERE ticket=?", (ticket,)).fetchone()


def read_result(db, ticket):
    """Historical evidence only. A missing notification never permits another send."""
    row = _row(db, ticket)
    if not row:
        return dict(status="missing")
    scope = json.loads(row["scope"])
    _require(_sha(row["scope"]) == row["scope_digest"] and scope["ticket"] == ticket,
             "changed_scope")
    installation = db.execute("SELECT generation,project FROM control ORDER BY seq LIMIT 1").fetchone()
    _require(installation and tuple(installation) == (scope["installation"], scope["project"]),
             "wrong_installation")
    request = row["request"]
    validate_ticket(request)
    result = dict(status="unconfirmed", request=request, scope=scope, scopeSha256=row["scope_digest"])
    if row["receipt"] is None:
        _require(row["payload"] is None, "changed_receipt")
        return result
    receipt = json.loads(row["receipt"])
    evidence = _sha(row["receipt"])
    _require(receipt["scope"] == scope and receipt["request"] == request
             and row["payload"] == f"{ticket} pass {evidence}", "changed_receipt")
    result.update(receipt=receipt, evidenceSha256=evidence)
    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='notifications'").fetchone():
        note = db.execute("SELECT * FROM notifications WHERE request=?", (request,)).fetchone()
        if note:
            _require(note["activation"] == scope["generation"] and note["digest"] == _sha(row["payload"].encode()),
                     "changed_notification")
            result["status"] = note["status"]
    return result


def status(root, ticket):
    """No executable loading, activation change or repository access."""
    session_host._private(root)
    path = root / "operator.db"
    session_host._private(path)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=2)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        return read_result(db, ticket)


def recover(host, ticket):
    """Look up only a notification the operator already durably admitted."""
    with host._lock(seconds=SETTLE_SECONDS):
        require_installation(host)
        result = read_result(host.db, ticket)
        if result["status"] != "unknown":
            return result
        _require(result["scope"]["generation"] == host.generation, "stale_generation")
        row = _row(host.db, ticket)
    # Host.notify uses outcome for a prior request. It cannot deliver it again.
    host.notify(row["request"], row["payload"])
    return status(host.root, ticket)


def run(host, repo, head, ticket, expected):
    proposed, entries = proposal(host, repo, head, ticket)
    _require(proposed["scopeSha256"] == expected, "different_proposal")
    scope = proposed["scope"]
    request = secrets.token_hex(16)
    with host._lock(seconds=1), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        _require(dict(gate(host, ticket), source=scope["source"], recipe=RECIPE) == scope, "changed_gate")
        host.db.execute(SCHEMA)
        _require(_row(host.db, ticket) is None, "already_reserved")
        if host.db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='whitewh_runs'").fetchone():
            _require(not host.db.execute("SELECT 1 FROM whitewh_runs WHERE ticket=?", (ticket,)).fetchone(),
                     "already_reserved")
        host.db.execute("INSERT INTO whitewh_archives VALUES(?,?,?,?,NULL,NULL)",
                        (ticket, request, canonical(scope), expected))
    # No lease on the operator during the expensive checkout and build.
    with tempfile.TemporaryDirectory(prefix="whitewh-source-") as scratch, ExitStack() as stack:
        folder = Path(scratch) / "checkout"
        folder.mkdir()
        artifact = Path(scratch) / "source.tar"
        checkout(repo, entries, folder)
        digest, written = archive(entries, folder, artifact)
        pin = _pin(stack, artifact)
        _require(os.path.samestat(pin, written) and pin.st_ctime_ns == written.st_ctime_ns, "changed_artifact")
        verify(entries, folder, artifact, pin, digest)
        source, _ = manifest(repo, head)
        _require(source == scope["source"], "changed_source")
        receipt = canonical(dict(scope=scope, request=request, artifactSha256=digest, artifactBytes=pin.st_size))
        payload = f"{ticket} pass {_sha(receipt)}"
        with host._lock(seconds=SETTLE_SECONDS), host.db:
            host.db.execute("BEGIN IMMEDIATE")
            _require(dict(gate(host, ticket), source=source, recipe=RECIPE) == scope, "changed_gate")
            saved = host.db.execute("""UPDATE whitewh_archives SET receipt=?,payload=?
                WHERE ticket=? AND request=? AND scope=? AND scope_digest=? AND receipt IS NULL""",
                (receipt, payload, ticket, request, canonical(scope), expected))
            _require(saved.rowcount == 1, "changed_reservation")
        _require(artifact_digest(artifact, pin) == digest, "changed_artifact")
        _require(git(repo, "rev-parse", "--verify", "HEAD").strip() == head.encode(), "changed_head")
        # Host fences expired, disabled and switched activations. WhiteWh
        # consumes only the exact pending gate ticket in its own transaction.
        host.notify(request, payload)
    return status(host.root, ticket)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "run", "status", "recover"):
        cmd = commands.add_parser(name)
        cmd.add_argument("--operator", type=Path, required=True)
        cmd.add_argument("--ticket", required=True)
        if name in ("plan", "run"):
            cmd.add_argument("--repo", type=Path, required=True)
            cmd.add_argument("--head", required=True)
        if name == "run":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        root = args.operator.absolute()
        _require(root.resolve(strict=True) == root, "noncanonical_operator")
        if args.action == "status":
            result = status(root, args.ticket)
        else:
            # No CLI operation is needed for either notify or outcome.
            with closing(ToolHost(root, cli="/usr/bin/false")) as host:
                if args.action == "recover":
                    result = recover(host, args.ticket)
                else:
                    repo = args.repo.resolve(strict=True)
                    if args.action == "plan":
                        result, _ = proposal(host, repo, args.head, args.ticket)
                    else:
                        result = run(host, repo, args.head, args.ticket, args.scope)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, sqlite3.Error, tarfile.TarError, ValueError, RuntimeError,
            TypeError, KeyError, EOFError, channel.ProtocolError):
        print('{"error":"operator_or_source_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return 0 if args.action == "plan" or result["status"] == "applied" else 1


if __name__ == "__main__":
    raise SystemExit(main())
