"""Review model and effort restrictions for one draft stage on a private source operator."""

from contextlib import closing
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import attention
    import control
    import decisions
    import whitewh
    from attention import digest
    from control import encode, require
    from source_archive import checked_team
finally:
    sys.path.pop(0)


FORMAT = "whitewh.models/1"
STAGES = ("work", "review", "test", "lead")


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("plan", "apply", "outcome"):
        command = actions.add_parser(action, allow_abbrev=False)
        command.add_argument("--operator", required=True)
        if action != "outcome":
            command.add_argument("--task", required=True, type=int)
            command.add_argument("--stage", required=True, choices=STAGES)
            command.add_argument("--choice", required=True, action="append", metavar="MODEL[@EFFORT]|server=ID")
        if action != "plan":
            command.add_argument("--scope", required=True)
    return parser.parse_args(argv)


def _matches(choices, pairs):
    require(1 <= len(choices) <= 20 and len(set(choices)) == len(choices), "invalid_choices")
    matches = []
    for choice in choices:
        # A direct API may use '@' as part of the literal ID. Never parse an
        # effort out of it or let it select an ordinary account with the same ID.
        direct = choice.startswith("server=")
        if direct:
            model, sep, level = choice[7:], "", ""
            require(re.fullmatch(r"[a-zA-Z0-9._:/@+-]{1,120}", model)
                    and not model.startswith("-") and all(part not in ("", ".", "..")
                                                          for part in model.split("/")), "invalid_choice")
        else:
            model, sep, level = choice.partition("@")
            require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,119}", model) and
                    (not sep or control.session_host._launch_effort("codex", level)), "invalid_choice")
        slots = []
        for n, (_, target) in enumerate(pairs, 1):
            slot, = target["slots"]
            # A bare model accepts any effort on a fresh, explicitly pinned
            # launch. A reused conversation is never a candidate.
            if ("existing" not in slot and slot.get("model") == model and (not sep or slot.get("effort") == level)
                    and (not direct or "server" in slot and control.session_host._server_slot(slot))):
                slots.append(n)
        matches.append(dict(choice=choice, slots=slots))
    union = sorted({n for match in matches for n in match["slots"]})
    require(union, "no_matching_slots")
    return matches, union


def _installation(host):
    host._current()
    row = attention.one(host.db, "SELECT program,digest,targets FROM installation")
    require(control.digest(row["program"]) == row["digest"] and control.recognized(row["program"]),
            "unknown_program")
    saved = attention.one(host.db, "SELECT * FROM whitewh_control")
    require(saved["generation"] == host.generation and
            saved["binding"] == control.binding(host, saved["cli"], saved["cli_sha"], saved["scope_sha"]),
            "changed_installation")
    return row, saved


def _proposal(host, task, stage, choices):
    require(type(task) is int and 1 <= task <= 64 and stage in STAGES, "invalid_task")
    control.operator(host)
    row, saved = _installation(host)
    version, pairs = json.loads(row["targets"], object_pairs_hook=control.unique)
    keys = [key for key, _ in pairs]
    require(version in control.session_host.SESSION_ENVELOPES and 3 <= len(keys) <= 16 and len(keys) == len(set(keys))
            and keys == list(host.targets) and all(len(entry["slots"]) == 1 for _, entry in pairs),
            "different_roster")
    matches, slots = _matches(choices, pairs)
    path, identity, before = decisions._checkpoint(host)
    with attention.snapshot(path) as db:
        team = checked_team(db, row["program"])
        require(len(team["roles"]) == len(keys) and (team["targets"] == keys or
                team["targets"] == [] and not team["effects"] and not team["sessions"]), "different_roster")
        record = db.execute("SELECT data FROM task WHERE number=?", (task,)).fetchone()
        require(record, "missing_task")
        item = json.loads(record[0], object_pairs_hook=control.unique)
    require((path, identity, before) == decisions._checkpoint(host), "changed_checkpoint")
    revision, phase = team["revision"], item["phase"]
    require(type(revision) is int and 1 <= revision < 2**53 and item["n"] == task
            and type(phase) is int and 1 <= phase <= len(team["phases"]) <= 8
            and not team["phases"][phase - 1]["released"] and not team["phases"][phase - 1].get("free")
            and whitewh.unstarted(item), "draft_required")
    require(stage not in item.get("model_routes", {}), "already_restricted")
    require(stage == "work" or stage in team["catalog"][item["pipeline"]], "missing_stage")
    current = whitewh.executor(item, stage, len(keys))
    role = (item.get("work_role") if stage == "work" else
            item.get("stage_roles", ["", "", ""])[whitewh.CHECKS.index(stage)] or None)
    require(type(current) is int and 1 <= current <= len(keys)
            and (role is None or re.fullmatch("[a-z][a-z0-9-]{0,15}", role)), "invalid_routing")
    scope = dict(format=FORMAT, generation=host.generation, operatorSha256=decisions._identity(host.root),
                 programSha256=row["digest"], sessionScopeSha256=saved["scope_sha"], bindingSha256=saved["binding"],
                 targetsSha256=control.digest(row["targets"]), teamSha256=digest(team), taskSha256=digest(item),
                 checkpointIdentitySha256=identity, checkpointSha256=before,
                 task=task, stage=stage, phase=phase, revision=revision, currentSlot=current, currentRole=role,
                 choices=choices, matches=matches, slots=slots, replaceable=False)
    require(len(encode(scope)) <= 8192, "oversize_proposal")
    return scope


def _payload(scope):
    slots = ",".join(map(str, scope["slots"]))
    return f"models {scope['task']} {scope['stage']} {scope['revision']} {slots} {digest(scope)}"


def _receipt(host, sha):
    row = host._has("notifications") and host.db.execute(
        "SELECT * FROM notifications WHERE request=?", (sha[:32],)).fetchone()
    saved = host._has("whitewh_models") and host.db.execute(
        "SELECT CASE WHEN length(proposal)<=8192 THEN proposal END FROM whitewh_models WHERE scope_sha=?",
        (sha,)).fetchone()
    if not row and not saved:
        return "absent", None
    require(row and saved and saved[0], "different_notification")
    scope = json.loads(saved[0], object_pairs_hook=control.unique)
    require(scope["format"] == FORMAT and digest(scope) == sha and row["activation"] == scope["generation"]
            and row["digest"] == control.digest(_payload(scope).encode())
            and row["status"] in ("applied", "refused", "stale", "unknown"), "different_notification")
    return row["status"], scope


class _Host(control.session_host.Host):
    """Keep admission and the minimal recovery input in the same SDK transaction."""

    def _decision(self, action, outcome, **fields):
        if action == "notify" and outcome == "unknown":
            scope = self.proposal
            require(self.applying and self.db.in_transaction and fields["request"] == digest(scope)[:32]
                    and fields["digest"] == control.digest(_payload(scope).encode()), "different_notification")
            # The operator lease may have changed hands since the first read.
            require(_proposal(self, scope["task"], scope["stage"], scope["choices"]) == scope,
                    "different_proposal")
            self.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_models(
                                scope_sha TEXT PRIMARY KEY, proposal BLOB NOT NULL)""")
            self.db.execute("INSERT INTO whitewh_models VALUES(?,?)", (digest(scope), encode(scope)))
        return super()._decision(action, outcome, **fields)

    def _worker(self, *, read_only=False):
        # A replaced checkpoint cannot establish absence after a lost reply.
        sha = digest(self.proposal)
        status, scope = _receipt(self, sha)
        row, saved = _installation(self)
        require(status == "unknown" and scope == self.proposal and self.generation == scope["generation"]
                and decisions._identity(self.root) == scope["operatorSha256"]
                and saved["binding"] == scope["bindingSha256"] and row["digest"] == scope["programSha256"],
                "changed_installation")
        guest, = self.db.execute("SELECT guest FROM notifications WHERE request=?", (sha[:32],)).fetchone()
        decisions._check_recovery(self, guest, scope["checkpointIdentitySha256"], scope["checkpointSha256"])
        return super()._worker(read_only=read_only)


def execute(args):
    require(sys.platform == "linux", "linux_required")
    root = control.canonical(args.operator)
    control.private(root.parent)
    control.operator_database(root)
    if args.action != "plan":
        require(re.fullmatch("[a-f0-9]{64}", args.scope), "invalid_scope")
    with closing(_Host(root, cli="/usr/bin/false")) as host:
        with host._lock(seconds=1):
            host.applying = args.action == "apply"
            if args.action == "outcome":
                status, scope = _receipt(host, args.scope)
                if status != "unknown":
                    return dict(status=status)
            else:
                scope = _proposal(host, args.task, args.stage, args.choice)
                if args.action == "plan":
                    return dict(scope=scope, scopeSha256=digest(scope))
                require(args.scope == digest(scope), "different_proposal")
            host.proposal = scope
        try:
            return host.notify(args.scope[:32], _payload(scope))
        except control.Refused:
            raise
        except Exception:
            return {"status": "unknown"}


def main(argv=None):
    try:
        result = execute(parse(argv))
        print(encode(result).decode("ascii"))
        return int(result.get("status") == "unknown")
    except Exception as error:
        code = str(error) if isinstance(error, control.Refused) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
