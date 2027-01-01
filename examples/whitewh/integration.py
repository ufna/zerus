"""WhiteWh operator work areas and an exact, local fast-forward queue. No network."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import runner
    import landing_check
    from candidate import combined
    from runner import workspace, source
    from source_archive import (ReviewError, _sha, _require, canonical, git, identity_of, repository,
                                session_host, validate_ticket)
    from review_git import _base, check_update_hooks
finally:
    sys.path.pop(0)


def approval(scope):
    return dict(scope=scope, scopeSha256=_sha(canonical(scope)))


def tracked(repo, branch):
    return _base(repo, branch).decode("ascii")


def _parent(root, repo):
    st = root.lstat()
    common, _ = repository(repo)
    _require(stat.S_ISDIR(st.st_mode) and not st.st_mode & 0o077 and st.st_uid == os.getuid()
             and root.resolve(strict=True) == root and str(root).isprintable()
             and root != repo and repo not in root.parents and common.parent not in (root, *root.parents)
             and not any(workspace._exists(p / ".git") for p in (root, *root.parents)),
             "need_private_work_root")
    return identity_of(root, st)


def area(repo, base, root, key, *, create=None):
    """Prepare a fresh member or task checkout before selecting it as a target."""
    _require(re.fullmatch(r"[a-z][a-z0-9-]{0,47}", key), "invalid_key")
    admin = workspace._checkout(repo)
    check_update_hooks(repo)
    parent = _parent(root, repo)
    path, ref = root / key, "refs/heads/whitewh/" + key
    head = tracked(repo, base)
    source_id, entries = source.manifest(repo, head, require_head=False)
    workspace._paths(entries)
    _require(not os.path.lexists(path) and not git(repo, "for-each-ref", "--count=1", "--", ref),
             "occupied_area")
    proposed = approval(dict(source=source_id, admin=admin, base=base, branch=ref, parent=parent, path=str(path)))
    if create is None:
        return proposed
    _require(proposed["scopeSha256"] == create and _parent(root, repo) == parent
             and tracked(repo, base) == head, "different_proposal")
    # Keep this pre-admission record even if Git or the operator dies. An
    # incomplete checkout requires inspection, never a repeated worktree add.
    marker = root / (".whitewh-" + key)
    with os.fdopen(os.open(marker, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as file:
        file.write(canonical(proposed))
        file.flush()
        os.fsync(file.fileno())
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    try:
        path.mkdir(mode=0o700)
        git(repo, "worktree", "add", "--no-checkout", "-b", ref[len("refs/heads/"):], "--", str(path), head)
        workspace._checkout(path)
        # Worktree add does not populate the index, run filters or check out blobs.
        git(path, "read-tree", head)
        source.checkout(repo, entries, path)
        for name, mode, _, _ in entries:
            (path / name).chmod(mode)
        _require(tracked(path, base) == tracked(path, ref) == head and
                 git(path, "symbolic-ref", "HEAD").strip() == ref.encode() and
                 repository(path)[1] == source_id["repository"] and _parent(root, repo) == parent,
                 "changed_checkout")
    except (OSError, ValueError, ReviewError) as error:
        raise ReviewError("inspect_area_no_retry") from error
    return dict(status="created", **proposed)


def _release_runs(db, key, task):
    # Six publication stages, at most one explicit deferral and a sentinel.
    # Count a result only when its matching continuation actually passed.
    rows = db.execute("SELECT id,kind,slot,state,result FROM stage_run WHERE task=? AND ordinal=? "
                      "AND kind!='start' ORDER BY rowid LIMIT 8", key).fetchall()
    resumed, runs = None, []
    for i, (name, kind, slot, state, result) in enumerate(rows):
        original = f"{kind}-{key[0]}-{key[1]}"
        if state == "parked":
            _require(resumed is None and kind in ("work", "review") and result == "6"
                     and name == original and i + 1 < len(rows)
                     and rows[i + 1] == (name + "-resume", kind, slot, "passed", "1"),
                     "need_release_checks")
            resumed = kind
            continue
        _require(name == original + ("-resume" if resumed == kind else ""), "need_release_checks")
        runs.append((kind, state, result))
    _require(task.get("continuation") == resumed, "need_release_checks")
    return runs


def _cleared(host, ticket):
    """The ordinary release is already accepted. A publication still needs its Land receipt."""
    verified = runner.verified(host, ticket)
    _require(verified["full"] is True and verified["selected"] == 0, "need_full_committed_run")
    active = host.db.execute("SELECT program FROM installation").fetchone()
    _require(source.reviewed_program(host, active["program"]), "unreviewed_program")
    checkpoint = host.state_dir / "checkpoint"
    _require(checkpoint.resolve(strict=True) == checkpoint and
             checkpoint.with_name("checkpoint.initialized").is_file(), "missing_gate")
    with closing(sqlite3.connect(checkpoint.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        team = source.checked_team(db, active["program"])
        key = (verified["task"], verified["attempt"])
        task = db.execute("SELECT data FROM task WHERE number=?", key[:1]).fetchone()
        current = json.loads(task[0]) if task else {}
        attempt = db.execute("SELECT state FROM attempt WHERE task=? AND ordinal=?", key).fetchone()
        stage = db.execute("SELECT kind,state,result,evidence FROM stage_run "
                           "WHERE task=? AND ordinal=? AND ticket=?", (*key, ticket)).fetchone()
        _require((current.get("n"), current.get("ordinal")) == key
                 and stage == ("build", "passed", "1", verified["evidenceSha256"]),
                 "need_accepted_attempt")
        source.check_commit(source.commit_requirement(host, current), verified)
        runs = _release_runs(db, key, current)
        pipeline = source.pipeline_stages(team, current)
        if "land" in pipeline:
            gate = team["gate"]
            _require(pipeline == ["review", "test", "build", "lead", "land"] and
                     current["state"] == "gate" and current["index"] == 5 and attempt == ("running",)
                     and gate and gate["kind"] == "land" and (gate["task"], gate["ordinal"]) == key
                     and gate["id"] == current["run"] and not team["paused"] and not team["error"],
                     "need_landing_gate")
            validate_ticket(gate["ticket"])
            run = db.execute("SELECT id,task,ordinal,kind,state FROM stage_run WHERE ticket=?",
                             (gate["ticket"],)).fetchone()
            _require(run == (gate["id"], *key, "land", "gate")
                     and runs == [(kind, "passed", "1") for kind in ("work", *pipeline[:-1])]
                     + [("land", "gate", None)], "need_release_checks")
            return dict(verified, landing=gate["ticket"])
        _require(current["state"] == "accepted" and attempt == ("accepted",), "need_accepted_attempt")
        _require([kind for kind, _, _ in runs] in (["work", "review", "build", "lead"],
                                                   ["work", "review", "test", "build", "lead"])
                 and all((state, result) == ("passed", "1") for _, state, result in runs),
                 "need_release_checks")
    return verified


def _direct(repo, scope):
    ref = scope["branch"]
    _require(tracked(repo, ref) == scope["old"], "changed_branch")
    # During a rebase or bisect a detached HEAD can still own the branch.
    # Refuse even a different target until all worktree operations settle.
    common, _ = repository(repo)
    roots = [common]
    linked = common / "worktrees"
    if workspace._exists(linked):
        _require(stat.S_ISDIR(linked.lstat().st_mode), "invalid_git_directory")
        for path in linked.iterdir():
            _require(len(roots) < 1024 and stat.S_ISDIR(path.lstat().st_mode), "invalid_git_directory")
            roots.append(path)
    for path in roots:
        for name in ("rebase-apply", "rebase-merge", "BISECT_START", "MERGE_HEAD",
                     "CHERRY_PICK_HEAD", "REVERT_HEAD", "sequencer"):
            try:
                (path / name).lstat()
            except FileNotFoundError:
                continue
            raise ReviewError("worktree_operation_in_progress")
    # Git does not lock the set of linked checkouts. The repository
    # operator must also reserve exclusive checkout use for the commit.
    rows = git(repo, "worktree", "list", "--porcelain", "-z", limit=1 << 20).split(b"\0")
    _require(b"branch " + ref.encode() not in rows, "branch_checked_out")
    return True


def _target(host, repo, ticket, ref, merge_from, land_check):
    """Recheck the live gate, checkout, target and exact commit identities."""
    validate_ticket(ticket)
    admin = workspace._checkout(repo)
    check_update_hooks(repo)
    proof = _cleared(host, ticket)
    head = proof["head"]
    old = tracked(repo, ref)
    _require(repository(repo)[1] == proof["repository"] and old != head, "wrong_repository_or_tip")
    parents = git(repo, "rev-list", "--parents", "--max-count=1", head).split()
    _require(git(repo, "rev-parse", "--verify", head + "^{tree}").strip() == proof["tree"].encode(),
             "changed_tree")
    scope = dict(build=proof, branch=ref, old=old, head=head, admin=admin)
    if merge_from is None:
        _require(parents == [head.encode(), old.encode()], "need_rebased_candidate")
    else:
        # Never infer the second parent from a candidate supplied at landing.
        _require(isinstance(merge_from, str) and len(merge_from) == len(head)
                 and re.fullmatch("[0-9a-f]+", merge_from)
                 and parents == [head.encode(), old.encode(), merge_from.encode()], "wrong_merge_parents")
        scope["mergeFrom"] = merge_from
    _direct(repo, scope)
    if land_check is not None:
        scope["landCheck"] = landing_check.review(host.root, repo, scope, land_check)
    return scope


def _proposal(host, repo, ticket, ref, merge_from=None, land_check=None):
    """Only a measured direct child or an explicitly named, verified merge."""
    scope = _target(host, repo, ticket, ref, merge_from, land_check)
    if merge_from is not None:
        # Reconstruct the permitted changes even for an externally made merge.
        expected, details = combined(repo, scope["old"], merge_from)
        _, actual = source.manifest(repo, scope["head"], require_head=False)
        _require(expected == sorted(actual) and details["tree"] == scope["build"]["tree"], "unverified_merge_tree")
        scope["merge"] = details
    return approval(scope)


def plan(host, repo, ticket, ref, *, merge_from=None, land_check=None):
    with host._lock(seconds=1):
        return _proposal(host, repo, ticket, ref, merge_from, land_check)


def find(db, ticket, *, advancing=False, custody=None):
    validate_ticket(ticket)
    if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='whitewh_land' AND type='table'").fetchone():
        return dict(status="absent")
    result = db.execute("SELECT seq,body,digest,state FROM whitewh_land WHERE ticket=?", (ticket,)).fetchone()
    if not result:
        return dict(status="absent")
    number, raw, digest, state = result
    scope = json.loads(raw)
    _require(canonical(scope) == raw and scope["build"]["ticket"] == ticket and _sha(raw) == digest
             and state in ("queued", "cancelled", "unknown", "confirmed", "checking", "held"), "broken_queue")
    # Keep the optional issuer binding in the durable body. Readers can
    # inspect or cancel the same proposal, but only its original issuer can
    # advance it. Older writers fail their exact proposal comparison.
    binding = scope.pop("issuerSha256", None)
    if binding is not None:
        _require(runner._hex(binding), "broken_queue")
    if advancing and state == "queued":
        _require(binding == (_sha(custody) if custody is not None else None), "different_issuer")
    return landing_check.verify(db, dict(status=state, position=number, **approval(scope)))


def _put(db, ticket, scope, state, custody=None):
    db.execute("""CREATE TABLE IF NOT EXISTS whitewh_land(
        seq INTEGER PRIMARY KEY, ticket TEXT UNIQUE NOT NULL, body BLOB NOT NULL,
        digest TEXT NOT NULL, state TEXT NOT NULL, recorded REAL NOT NULL)""")
    db.execute("CREATE INDEX IF NOT EXISTS landing_state ON whitewh_land(state,seq)")
    if custody is not None:
        _require(type(custody) is bytes and len(custody) == 32, "invalid_issuer")
        scope = dict(scope, issuerSha256=_sha(custody))
    data = canonical(scope)
    db.execute("INSERT INTO whitewh_land(ticket,body,digest,state,recorded) VALUES(?,?,?,?,?)",
               (ticket, data, _sha(data), state, time.time()))
    return find(db, ticket)


def enqueue(host, repo, ticket, ref, expected, *, merge_from=None, land_check=None, custody=None):
    with host._lock(seconds=1), host.db as db:
        db.execute("BEGIN IMMEDIATE")
        row = find(db, ticket)
        if row["status"] != "absent":
            _require(expected == row["scopeSha256"] and row["scope"].get("branch") == ref
                     and row["scope"].get("mergeFrom") == merge_from, "different_proposal")
            return row
        proposed = _proposal(host, repo, ticket, ref, merge_from, land_check)
        _require(proposed["scopeSha256"] == expected, "different_proposal")
        scope = proposed["scope"]
        if land_check is None:
            return _put(db, ticket, scope, "queued", custody)

    def recheck():
        _require(_proposal(host, repo, ticket, ref, merge_from, land_check) == proposed, "changed_proposal")
        _require(runner.verified(host, ticket) ==
                 {k: v for k, v in scope["build"].items() if k != "landing"}, "changed_proposal")

    with landing_check.prepare(host.root, repo, scope, land_check) as execute:
        # Stage and probe before spending the ticket. Reserve exactly one
        # execution durably, then recheck authority at dispatch. Never hold
        # the operator lock while a project command runs.
        with host._lock(seconds=1), host.db as db:
            db.execute("BEGIN IMMEDIATE")
            _require(find(db, ticket)["status"] == "absent", "already_reserved")
            recheck()
            admitted = _put(db, ticket, scope, "checking", custody)
        with host._lock(seconds=1), host.db as db:
            db.execute("BEGIN IMMEDIATE")
            _require(find(db, ticket) == admitted, "changed_land_admission")
            recheck()
            deadline = host._until
        event = execute(deadline)
        with host._lock(seconds=1), host.db as db:
            db.execute("BEGIN IMMEDIATE")
            _require(find(db, ticket) == admitted, "changed_land_admission")
            recheck()
            landing_check.record(db, admitted, event)
            return find(db, ticket)


def decline(host, ticket):
    """Return a stale candidate before a destination could be approved."""
    with host._lock(seconds=1), host.db as db:
        db.execute("BEGIN IMMEDIATE")
        row = find(db, ticket)
        if row["status"] == "cancelled":
            return row
        _require(row["status"] == "absent", "already_reserved")
        proof = _cleared(host, ticket)
        _require("landing" in proof, "no_landing_gate")
        return _put(db, ticket, dict(build=proof), "cancelled")


def cancel(host, ticket, expected):
    with host._lock(seconds=1), host.db as db:
        db.execute("BEGIN IMMEDIATE")
        source.require_installation(host)
        row = find(db, ticket)
        _require(row["status"] in ("queued", "cancelled", "held", "checking")
                 and row["scopeSha256"] == expected, "not_queued")
        db.execute("UPDATE whitewh_land SET state='cancelled' WHERE ticket=?", (ticket,))
        return find(db, ticket)


def _publish(repo, scope, verify):
    # The Git process holds the ref lock during verification. The enclosing
    # writer transaction serializes this decision with disable and rotation.
    body = (f"start\nupdate {scope['branch']} {scope['head']} {scope['old']}\nprepare\n").encode()
    git(repo, "update-ref", "--no-deref", "--stdin", data=body, verify_prepared=verify)


def advance(host, repo, ticket, *, land_check=None, custody=None):
    with host._lock(seconds=1):
        db = host.db
        with db:
            db.execute("BEGIN IMMEDIATE")
            row = find(db, ticket, advancing=True, custody=custody)
            if row["status"] != "queued":
                return row
            first = db.execute("SELECT ticket FROM whitewh_land WHERE state='queued' ORDER BY seq LIMIT 1").fetchone()
            _require(first[0] == ticket, "wait_for_earlier_ticket")
            scope = row["scope"]
            # Verify all four trees before recording an uncertain write. The
            # prepared Git transaction has a short deadline. Its checks bind
            # this verification to the same repository, build, commit, tree
            # and ordered parents without enumerating their files again.
            args = host, repo, ticket, scope["branch"], scope.get("mergeFrom"), land_check
            _require(_proposal(*args) == approval(scope), "changed_proposal")
            pins = {k: v for k, v in scope.items() if k != "merge"}

            def recheck():
                _require(_target(*args) == pins, "changed_proposal")
                # Check the deadline again while Git has the update prepared.
                _require(runner.verified(host, ticket) ==
                         {k: v for k, v in scope["build"].items() if k != "landing"}, "changed_proposal")
                return True

            recheck()
            db.execute("UPDATE whitewh_land SET state='unknown' WHERE ticket=?", (ticket,))
        # A lost commit acknowledgement is permanently read-only. Never replay.
        with db:
            db.execute("BEGIN IMMEDIATE")
            _require(find(db, ticket)["status"] == "unknown", "broken_queue")
            recheck()
            _publish(repo, scope, recheck)
            db.execute("UPDATE whitewh_land SET state='confirmed' WHERE ticket=?", (ticket,))
        return find(db, ticket)


def status(root, ticket, repo=None):
    session_host._private(root)
    path = root / "operator.db"
    session_host._private(path)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=2)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        row = find(db, ticket)
    if repo is not None and row["status"] in ("confirmed", "unknown"):
        workspace._checkout(repo)
        _require(repository(repo)[1] == row["scope"]["build"]["repository"], "wrong_repository")
        row["observed"] = tracked(repo, row["scope"]["branch"])
    return row


def deliver(host, ticket):
    """Report one recorded decision. Neither retrying nor recovering this step invokes Git."""
    with host._lock(seconds=1):
        source.require_installation(host)
        row = find(host.db, ticket)
        outcome = row["status"]
        _require(outcome in ("confirmed", "cancelled"), "no_landing_outcome")
        proof = row["scope"]["build"]
        _require("landing" in proof and host.generation == proof["generation"], "no_landing_gate")
        validate_ticket(proof["landing"])
        # A confirmed update and a cancellation are mutually exclusive in the queue.
        # Keep the same request on a lost reply. Only a proven absent guest transaction
        # (Host.notify's terminal refusal) permits a second notification.
        evidence = row["scopeSha256"]
        if "checkEvidenceSha256" in row:
            evidence = runner._digest([evidence, row["checkEvidenceSha256"]])
        value = f"land {proof['landing']} {outcome} {evidence}"
        prefix = canonical(["whitewh.land/1", host.generation, ticket])
    for sequence in range(4):
        request = _sha(prefix + bytes([sequence]))[:32]
        reply = host.notify(request, value)
        if reply["status"] != "refused":
            break
    return dict(status=reply["status"], decision=outcome, scopeSha256=row["scopeSha256"])


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("area", "create", "plan", "queue", "advance", "cancel", "status", "decline", "deliver"):
        cmd = commands.add_parser(name, allow_abbrev=False)
        if name not in ("cancel", "decline", "deliver"):
            cmd.add_argument("--repo", type=Path, required=name != "status")
        if name in ("area", "create"):
            cmd.add_argument("--root", type=Path, required=True)
            cmd.add_argument("--key", required=True)
        else:
            cmd.add_argument("--operator", type=Path, required=True)
            cmd.add_argument("--ticket", required=True)
        if name in ("area", "create", "plan", "queue"):
            cmd.add_argument("--branch", required=True)
        if name in ("plan", "queue"):
            cmd.add_argument("--merge-from", help="Exact reviewed feature commit for a two-parent candidate")
        if name in ("plan", "queue", "advance"):
            cmd.add_argument("--land-check", type=Path, help="Private exit-code policy for the Land gate")
        if name in ("create", "queue", "cancel"):
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args()
    try:
        if args.action in ("area", "create"):
            reply = area(args.repo, args.branch, args.root, args.key, create=getattr(args, "scope", None))
        elif args.action == "status":
            reply = status(args.operator, args.ticket, args.repo)
        else:
            _require(args.operator == args.operator.resolve(strict=True), "noncanonical_operator")
            session_host._private(args.operator)
            session_host._private(args.operator / "operator.db")
            with closing(session_host.Host(args.operator, cli="/usr/bin/false")) as host:
                if args.action == "plan":
                    reply = plan(host, args.repo, args.ticket, args.branch, merge_from=args.merge_from,
                                 land_check=args.land_check)
                elif args.action == "queue":
                    reply = enqueue(host, args.repo, args.ticket, args.branch, args.scope, merge_from=args.merge_from,
                                    land_check=args.land_check)
                elif args.action == "cancel":
                    reply = cancel(host, args.ticket, args.scope)
                elif args.action == "decline":
                    reply = decline(host, args.ticket)
                elif args.action == "deliver":
                    reply = deliver(host, args.ticket)
                else:
                    reply = advance(host, args.repo, args.ticket, land_check=args.land_check)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError):
        print('{"error":"inspect_before_continuing"}', file=sys.stderr)
        return 2
    print(json.dumps(reply, sort_keys=True))
    return int(reply.get("status") in ("unknown", "absent", "cancelled", "stale", "refused", "held", "checking")
               and args.action not in ("cancel", "decline"))


if __name__ == "__main__":
    raise SystemExit(main())
