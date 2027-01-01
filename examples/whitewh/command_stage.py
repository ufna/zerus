"""Review one read-only exit-code check for a WhiteWh Command stage."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import secrets
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import landing_check
    import source_archive as source
    import workspace
    from source_archive import ReviewError, _require, _sha, canonical, session_host, validate_ticket
finally:
    sys.path.pop(0)


SCHEMA = """CREATE TABLE IF NOT EXISTS whitewh_commands(
 ticket TEXT PRIMARY KEY, request TEXT UNIQUE NOT NULL, scope BLOB NOT NULL,
 scope_digest TEXT NOT NULL, receipt BLOB, payload TEXT)"""


def _gate(host, ticket):
    return source._inspect(host, ticket, measured=False, allow_landing=False, stage="command")


def plan(host, ticket, repo, head, policy, *, expected_attempt=None):
    with host._lock(seconds=1):
        gate = source._inspect(host, ticket, measured=False, allow_landing=False, stage="command",
                               expected_attempt=expected_attempt)
    admin = workspace._checkout(repo)
    proof, entries = source.manifest(repo, head)
    source.check_commit(gate.get("reviewCommit"), proof)
    check = landing_check.review_script(host.root, repo, proof, policy)
    workspace._paths(entries)
    proof["snapshotSha256"] = workspace._archive(repo, entries, {})["artifactSha256"]
    scope = dict(gate, source=proof, admin=admin, check=check, operatorSha256=_sha(Path(__file__).read_bytes()))
    return dict(scope=scope, scopeSha256=_sha(canonical(scope)))


def _message(scope, request, step):
    decision = landing_check.decision(scope["check"], step)
    receipt = canonical(dict(scopeSha256=_sha(canonical(scope)), request=request, decision=decision, step=step))
    return receipt, f"command {scope['ticket']} {decision} {_sha(receipt)}"


def _result(db, ticket):
    validate_ticket(ticket)
    if not db.execute("SELECT 1 FROM sqlite_schema WHERE name='whitewh_commands'").fetchone():
        return dict(status="missing")
    row = db.execute("SELECT * FROM whitewh_commands WHERE ticket=?", (ticket,)).fetchone()
    if not row:
        return dict(status="missing")
    scope = json.loads(row["scope"])
    request = row["request"]
    validate_ticket(request)
    installation = db.execute("SELECT generation,project FROM control ORDER BY seq LIMIT 1").fetchone()
    _require(installation and tuple(installation) == (scope["installation"], scope["project"])
             and _sha(canonical(scope)) == row["scope_digest"] and scope["ticket"] == ticket, "changed_scope")
    result = dict(status="unconfirmed", request=request, scope=scope, scopeSha256=row["scope_digest"])
    if row["receipt"] is None:
        _require(row["payload"] is None, "changed_receipt")
        return result
    receipt = json.loads(row["receipt"])
    _require(_message(scope, request, receipt["step"]) == (row["receipt"], row["payload"]), "changed_receipt")
    result.update(receipt=receipt, evidenceSha256=_sha(row["receipt"]), status="measured")
    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='notifications'").fetchone():
        note = db.execute("SELECT * FROM notifications WHERE request=?", (request,)).fetchone()
        if note:
            _require(note["activation"] == scope["generation"] and note["digest"] == _sha(row["payload"].encode()),
                     "changed_notification")
            result["status"] = note["status"]
    return result


def status(root, ticket):
    session_host._private(root)
    path = root / "operator.db"
    session_host._private(path)
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=2)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        return _result(db, ticket)


def recover(host, ticket):
    """Only the saved result may be delivered. A reserved script never runs again."""
    with host._lock(seconds=source.SETTLE_SECONDS):
        source.require_installation(host)
        result = _result(host.db, ticket)
        if result["status"] not in ("unknown", "measured"):
            return result
        scope, request = result["scope"], result["request"]
        _require(scope["generation"] == host.generation, "stale_generation")
        if result["status"] == "measured":
            gate = _gate(host, ticket)
            _require(all(scope[k] == v for k, v in gate.items()), "changed_gate")
        _, payload = _message(scope, request, result["receipt"]["step"])
    # An existing unknown host admission uses outcome only, even after a crash.
    host.notify(request, payload)
    return status(host.root, ticket)


def run(host, ticket, repo, head, policy, expected):
    proposed = plan(host, ticket, repo, head, policy)
    _require(proposed["scopeSha256"] == expected, "different_proposal")
    scope, request = proposed["scope"], secrets.token_hex(16)
    proof, check = scope["source"], scope["check"]
    # Build and pin the snapshot before admission. Only a narrowly reviewed
    # check can follow this commit, with no operator lease held during execution.
    with landing_check.prepare_script(host.root, repo, proof, policy, check) as execute:
        with host._lock(seconds=1), host.db:
            _require(workspace._checkout(repo) == scope["admin"]
                     and workspace.identity_of(repo, repo.stat()) == proof["checkout"]
                     and source.git(repo, "rev-parse", "--verify", "HEAD").strip() == head.encode(),
                     "changed_head")
            host.db.execute("BEGIN IMMEDIATE")
            gate = _gate(host, ticket)
            _require(all(scope[k] == v for k, v in gate.items()), "changed_gate")
            host.db.execute(SCHEMA)
            _require(_result(host.db, ticket)["status"] == "missing", "already_reserved")
            host.db.execute("INSERT INTO whitewh_commands VALUES(?,?,?,?,NULL,NULL)",
                            (ticket, request, canonical(scope), expected))
        event = execute(min(host._until, time.monotonic() + check["seconds"]))
    receipt, payload = _message(scope, request, event)
    with host._lock(seconds=source.SETTLE_SECONDS), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        _require(_gate(host, ticket) == gate, "changed_gate")
        changed = host.db.execute("""UPDATE whitewh_commands SET receipt=?,payload=?
            WHERE ticket=? AND request=? AND scope=? AND scope_digest=? AND receipt IS NULL""",
            (receipt, payload, ticket, request, canonical(scope), expected))
        _require(changed.rowcount == 1, "changed_reservation")
    return recover(host, ticket)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("plan", "run", "status", "recover"):
        command = actions.add_parser(action)
        command.add_argument("--operator", type=Path, required=True)
        if action == "plan":
            command.add_argument("--task", type=int, required=True)
            command.add_argument("--attempt", type=int, required=True)
        else:
            command.add_argument("--ticket", required=True)
        if action in ("plan", "run"):
            command.add_argument("--repo", type=Path, required=True)
            command.add_argument("--head", required=True)
            command.add_argument("--policy", type=Path, required=True)
        if action == "run":
            command.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        root = args.operator.absolute()
        _require(root.resolve(strict=True) == root, "noncanonical_operator")
        if args.action == "status":
            result = status(root, args.ticket)
        else:
            with closing(source.ToolHost(root, cli="/usr/bin/false")) as host:
                if args.action == "recover":
                    result = recover(host, args.ticket)
                else:
                    inputs = (args.repo.resolve(strict=True), args.head, args.policy)
                    if args.action == "run":
                        result = run(host, args.ticket, *inputs, args.scope)
                    else:
                        result = plan(host, None, *inputs, expected_attempt=(args.task, args.attempt))
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, sqlite3.Error, ValueError, RuntimeError, TypeError, KeyError, EOFError, source.channel.ProtocolError):
        print('{"error":"command_check_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return 0 if args.action == "plan" or result["status"] == "applied" else 1


if __name__ == "__main__":
    raise SystemExit(main())
