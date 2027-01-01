"""Retire one missing Work reply without sending a replacement instruction."""

from contextlib import closing
import json
from pathlib import Path
import re
import sys
import subprocess
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import attention
    import control
    from control import digest, encode, require
finally:
    sys.path.pop(0)


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("review", "apply", "outcome"):
        command = actions.add_parser(action, allow_abbrev=False)
        command.add_argument("--operator", required=True)
        command.add_argument("--effect", required=True)
        if action != "review":
            command.add_argument("--scope", required=True)
    return parser.parse_args(argv)


def proposal(db, root, effect):
    """Keep the original review reproducible after the guest advances to a later attempt."""
    match = re.fullmatch(r"work-([1-9][0-9]?)-([1-9]|10)(?:-resume)?", effect)
    require(match and int(match[1]) <= 64, "work_effect_required")
    row = db.execute("SELECT * FROM effects WHERE id=?", (effect,)).fetchone()
    require(row and row["op"] == "send" and row["delivery"] == "submitted"
            and row["wire"] and digest(row["wire"]) == row["wire_digest"], "submitted_work_required")
    install = attention.one(db, "SELECT generation,targets,digest,expires FROM installation")
    saved = attention.one(db, "SELECT scope_sha,generation FROM whitewh_control")
    require(saved["generation"] == row["generation"] == install["generation"]
            and install["digest"] == row["program_digest"], "changed_installation")
    version, targets = json.loads(install["targets"])
    keys = [key for key, _ in targets]
    require(version in control.session_host.SESSION_ENVELOPES and len(set(keys)) == len(keys), "invalid_roster")
    slot = keys.index(row["target"]) + 1
    target = targets[slot - 1][1]
    origin = json.loads(row["origin"])
    body = json.loads(row["body"])
    expected = dict(id=effect, op="send", session=row["handle"], text=body["text"])
    if "resultTextBytes" in body:
        expected["resultTextBytes"] = control.session_host.RESULT_TEXT_BYTES
    require(origin["machine_id"] == target["machine"] and origin["name"] == row["name"]
            and body == expected,
            "changed_request")
    scope = dict(action="abandon-result", operator=str(root), generation=row["generation"],
                 programSha256=row["program_digest"], sessionScopeSha256=saved["scope_sha"],
                 expires=install["expires"], effect=effect, task=int(match[1]), attempt=int(match[2]),
                 slot=slot, machine=origin["machine_id"], session=row["name"], run=origin["run_id"],
                 launch=origin["launch_id"], request=row["request"], text=body["text"],
                 bodySha256=digest(row["body"]), wireSha256=row["wire_digest"])
    if row["state"] == "confirmed":
        status = "confirmed" if row["result"] is not None else "pending"
    else:
        require(row["state"] == "refused" and row["problem"] == "result_abandoned"
                and row["result"] is None, "submitted_work_required")
        status = "abandoned"
    return scope, digest(encode(scope)), status


def check_assignment(host, scope):
    # A UI page can be several steps behind. Match the durable guest reservation.
    with attention.snapshot(host.state_dir / "checkpoint") as db:
        row = db.execute("""SELECT slot,task,ordinal,kind,request,data FROM stage_run
                            JOIN task ON task.number=stage_run.task WHERE stage_run.id=?""",
                         (scope["effect"],)).fetchone()
        require(row and row["kind"] == "work" and row["slot"] == scope["slot"]
                and row["task"] == scope["task"] and row["ordinal"] == scope["attempt"]
                and digest(row["request"].encode()) == scope["bodySha256"], "wrong_reservation")
        task = json.loads(row["data"])
        require(task["state"] == "running" and task["run"] == scope["effect"]
                and task["ordinal"] == scope["attempt"] and task["owner"] == scope["slot"],
                "changed_assignment")


def bound_origin(host, row):
    """Only an authenticated earlier result can promote a provisional Start."""
    start = host.db.execute("""SELECT origin,request FROM effects WHERE op='start' AND state='confirmed'
                               AND handle=? AND target=? AND slot=? AND seq<? AND problem IS NULL""",
                            (row["handle"], row["target"], row["slot"], row["seq"])).fetchone()
    if not start or not start["origin"] or start["origin"] != row["origin"]:
        return
    target = host.targets[row["target"]]
    slot = target["slots"][row["slot"]]
    origin = json.loads(start["origin"], object_pairs_hook=control.unique)
    if (control.session_host._native_origin(origin, slot["agent"])
            and origin["machine_id"] == target["machine"]
            and (origin == slot["existing"] if "existing" in slot else origin["launch_id"] == start["request"])):
        return origin


def broken_run(origin, snap):
    """Require the supervisor's abnormal exit for this exact tracked process."""
    code, signal, reason = snap.get("exit_code"), snap.get("termination_signal"), snap.get("completion_reason")
    at = snap.get("exited_at")
    failed = (reason == "unconfirmed_exit" and type(code) is int and 0 < code < 128 and signal is None)
    crashed = (reason == "signal" and type(signal) is int and signal in (4, 6, 7, 8, 11) and code is None)
    if not (all(origin.get(k) and origin[k] == snap.get(k)
                for k in ("name", "launch_id", "session_id", "run_id", "conversation_id"))
            and snap.get("agent") == origin["name"].split("/", 1)[0] and snap.get("tracked") is True
            and snap.get("state", "stopped") == "stopped" and not snap.get("archive_id")
            and snap.get("runtime_state") == "stopped" and snap.get("process_state") == "exited"
            and snap.get("completion_source") == "supervisor" and (failed or crashed)
            and "exit_code" in snap and "termination_signal" in snap
            and type(at) in (float, int) and 0 < at < float("inf")):
        return False
    # Native inspect always marks the process projection incomplete. An exited
    # session cannot sample a live process tree. Recorded jobs and diagnostics
    # can veto recovery, never prove that an arbitrary action is safe to repeat.
    jobs = snap.get("processes")
    work = snap.get("process_work")
    return (snap.get("activity") in ("busy", "idle", "ended", "unknown")
            and snap.get("phase") not in ("approval", "input")
            and snap.get("pending_questions") == [] and snap.get("pending_questions_complete") is True
            and snap.get("pending_questions_error") is None
            and type(snap.get("subagent_active_count")) is int and snap["subagent_active_count"] == 0
            and isinstance(work, dict) and "count" in work
            and (work["count"] is None or type(work["count"]) is int and work["count"] == 0)
            and isinstance(jobs, dict) and type(jobs.get("complete")) is bool and jobs.get("notes") == []
            and type(jobs.get("sampled_at")) in (float, int) and at <= jobs["sampled_at"] < float("inf")
            and all(type(jobs.get(k)) is int and jobs[k] == 0
                    for k in ("live_count", "active_count", "unknown_count"))
            and isinstance(jobs.get("items"), list) and len(jobs["items"]) <= 128
            and all(isinstance(item, dict) and item.get("status") in ("completed", "failed", "stopped", "timed_out")
                    for item in jobs["items"]))


def settle_notification(host):
    """Only ask for the outcome of an already admitted observation."""
    if not host._has("notifications"):
        return
    row = host.db.execute("""SELECT n.request,e.notice FROM notifications n JOIN whitewh_exits e
                             ON e.token=n.request AND e.generation=n.activation
                             WHERE n.status='unknown' AND n.activation=? LIMIT 1""", (host.generation,)).fetchone()
    if row:
        host.notify(*row)


def supervise(host):
    """One bounded read per tick. The guest still decides whether to reassign."""
    with host._lock(seconds=1):
        if host.unsettled() or not host.active(host.generation):
            return
        checkpoint = host.state_dir / "checkpoint"
        if not checkpoint.is_file():
            return
        with attention.snapshot(checkpoint) as db:
            if db.execute("PRAGMA user_version").fetchone()[0] < 1200:
                return
            team = json.loads(attention.one(db, "SELECT data FROM team")[0])
            # A different phase may be waiting for its own decision.
            # The guest checks the exact read-only assignment again.
            if team["paused"] or team["error"]:
                return
            records = db.execute("""SELECT data FROM task JOIN stage_run ON number=task
                                    WHERE kind='work' AND state='delivered' AND ordinal=1
                                    ORDER BY number LIMIT 16""")
            pending = [t["run"] for t in (json.loads(r[0]) for r in records)
                       if t.get("read_only") and t.get("standby") and t["state"] == "running"]
        if not pending or host._has("whitewh_commits") or host._has("whitewh_branches"):
            return
        with host.db:
            host.db.execute("CREATE TABLE IF NOT EXISTS whitewh_exit_cursor (id INTEGER PRIMARY KEY, n INTEGER)")
            i = host.db.execute("SELECT COALESCE((SELECT n FROM whitewh_exit_cursor WHERE id=1),0)").fetchone()[0]
            host.db.execute("INSERT OR REPLACE INTO whitewh_exit_cursor VALUES (1,?)", ((i + 1) % len(pending),))
        effect = pending[i % len(pending)]
        row = host.db.execute("SELECT * FROM effects WHERE id=?", (effect,)).fetchone()
        if not row or row["state"] != "confirmed" or row["result"] is not None:
            return
        scope, fingerprint, status = proposal(host.db, host.root, effect)
        if status != "pending":
            return
        check_assignment(host, scope)
        origin = bound_origin(host, row)
        if not origin:
            return
        if host._has("whitewh_exits") and host.db.execute(
                "SELECT 1 FROM whitewh_exits WHERE generation=? AND effect=? AND reserved IS NOT NULL",
                (host.generation, effect)).fetchone():
            return
    deadline = host._read_deadline
    try:
        host._read_deadline = time.monotonic() + 5
        snap = host._call(scope["machine"], ["inspect", scope["session"], "--after", str(2**63 - 1)])
    except (OSError, RuntimeError, subprocess.SubprocessError):
        return
    finally:
        host._read_deadline = deadline
    if not broken_run(origin, snap):
        return
    # Persist a stable attestation before closing the original result. A
    # racing result wins at the owner. Never authorize a second notification.
    token = digest(("exit:" + fingerprint).encode())[:32]
    notice = "exit " + effect + " " + scope["bodySha256"]
    with host._lock(seconds=1), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        host._require()
        host.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_exits(
            generation TEXT, effect TEXT, token TEXT UNIQUE, notice TEXT, reserved INTEGER,
            PRIMARY KEY(generation,effect))""")
        host.db.execute("INSERT OR IGNORE INTO whitewh_exits VALUES(?,?,?,?,NULL)",
                        (host.generation, effect, token, notice))
    reply = host.notify(token, notice)
    if reply == {"status": "applied"}:
        # A committed reservation survives a lost close response. Even an
        # interruption before the call leaves only an outcome lookup to pump.
        with host._lock(seconds=1), host.db:
            host.db.execute("BEGIN IMMEDIATE")
            host._require()
            at = int(time.time())
            changed = host.db.execute("""UPDATE whitewh_exits SET reserved=?
                WHERE token=? AND generation=? AND effect=? AND reserved IS NULL
                AND (SELECT count(*) FROM whitewh_exits WHERE reserved>?)<3""",
                (at, token, host.generation, effect, at - 3600))
            if changed.rowcount != 1:
                return
        host.abandon_result(effect, scope["request"], scope["bodySha256"], scope["generation"])


def execute(args):
    require(sys.platform == "linux", "linux_required")
    root = control.canonical(args.operator)
    control.private(root.parent)
    database = control.operator_database(root)
    if args.action == "outcome":
        with attention.snapshot(database, operator=True) as db:
            _, sha, status = proposal(db, root, args.effect)
            require(sha == args.scope, "different_proposal")
            return dict(status=status)
    with control.coordinator(database), closing(control.OperatorHost(root, cli="/usr/bin/false")) as host:
        with host._lock(seconds=1):
            saved = control.operator(host)
            program, sha = host.db.execute("SELECT program,digest FROM installation").fetchone()
            require(control.recognized(program) and digest(program) == sha, "unknown_program")
            scope, fingerprint, status = proposal(host.db, root, args.effect)
            if args.action == "apply":
                require(args.scope == fingerprint, "different_proposal")
                if status != "pending":
                    return dict(status=status)
            require(status == "pending", "already_settled")
            check_assignment(host, scope)
            if args.action == "review":
                return dict(scope=scope, scopeSha256=fingerprint)
            require(control.executable(saved["cli"]) == saved["cli_sha"], "changed_cli")
            host.cli = saved["cli"]
        return host.abandon_result(args.effect, scope["request"], scope["bodySha256"], scope["generation"])


def main(argv=None):
    try:
        print(encode(execute(parse(argv))).decode("ascii"))
        return 0
    except Exception as error:
        code = str(error) if isinstance(error, control.Refused) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
