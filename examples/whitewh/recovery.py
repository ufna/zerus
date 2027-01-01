"""Retire one missing Work reply without sending a replacement instruction."""

from contextlib import closing
import json
from pathlib import Path
import re
import sys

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
    require(origin["machine_id"] == target["machine"] and origin["name"] == row["name"]
            and body == dict(id=effect, op="send", session=row["handle"], text=body["text"]),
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
