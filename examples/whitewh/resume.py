"""Plan the remaining work from a paused WhiteWh team. No source or operator writes."""

import argparse
from copy import deepcopy
import hashlib
import math
import os
from pathlib import Path
import re
import stat
import sys
import tempfile

if __package__:
    from . import continuity as c, import_fork as source, whitewh
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import continuity as c
        import import_fork as source
        import whitewh
    finally:
        sys.path.pop(0)


FORMAT = "whitewh.resume/1"
LIMIT = 1 << 19
MEMBER = re.compile(r"[a-zA-Z0-9_-]{1,40}")
SHA = re.compile(r"[0-9a-f]{64}")
DELIVERED = {"assigned", "in_progress"}
SUBMITTED = {"submitted", "in_review", "in_test"}


def same(first, second):
    # JSON booleans, integers and floats must remain distinct.
    return c.encode(first) == c.encode(second)


def timestamp(value):
    return type(value) in (float, int) and math.isfinite(value) and value > 0


def working(db, table, team, pin):
    """The fork also delivers work outside the team record. Never copy message or job text."""
    # The current fork stores these even for its older team layouts. A
    # partial dump cannot establish that the delivery queues were drained.
    for name, columns, order in (
            ("working_jobs", "ended_at,started_at,member,key", "ended_at,started_at,rowid"),
            ("working_messages", "state,read_at,at,id,digest", "to_member,state,at,rowid"),
            ("working_pulses", "at,member,task,id", "at,rowid")):
        c.require(table(name), "missing_" + name)
        query = f"SELECT {columns} FROM {name} WHERE team=? ORDER BY {order} LIMIT ?"
        pin.update(c.encode(name))
        for i, row in enumerate(db.execute(query, (team, source.STEPS + 1))):
            c.require(i < source.STEPS and all(type(v) is not str or len(v) <= 256 for v in row),
                      "working_limit")
            if name == "working_jobs":
                c.require(timestamp(row[0]), "outstanding_job")
            if name == "working_messages":
                c.require(row[0] == "read" and timestamp(row[1]), "unread_message")
            pin.update(c.encode(row) + b"\n")


def check_work(task, issues, members):
    """Allow only known deliveries explicitly retired at a settled pause.

    The general cutover planner still refuses every outstanding assignment.
    Narrow its issue list only after checking the matching raw records.
    """
    state, owner = task["status"], task.get("assignee", "")
    attempts = task.get("attempts", [])
    pipeline = task.get("pipeline_run") or {}
    stages = pipeline.get("runs", [])
    active = state not in c.FINISHED
    if active:
        c.require(task.get("kind", "task") == "task" and not c.present(
            task, "check phase_build build_merge_ranges subteam kept_cancelled requires fresh_retry"),
            "unsupported_task_action")
        c.require(not owner or owner in members, "missing_assignee")
        issues.discard("assigned_member")
    # A closed task cannot hide a live attempt. Only the last attempt
    # may hold this team's current handoff.
    for attempt in attempts:
        if attempt["state"] == "delivered":
            c.require(state in DELIVERED and attempt is attempts[-1] and timestamp(attempt.get("delivered_at"))
                      and not attempt.get("report"), "inconsistent_delivery")
            issues.discard("delivered")
        if attempt["state"] == "reported":
            c.require(attempt.get("report") or attempt.get("check"), "missing_outcome")
            if active:
                c.require(state in SUBMITTED and attempt is attempts[-1], "inconsistent_report")
                issues.discard("unsettled_report")
    if state in c.OPEN:
        c.require(attempts and owner and attempts[-1].get("member") == owner
                  and attempts[-1]["state"] == ("delivered" if state in DELIVERED else "reported"),
                  "missing_assignment")
        issues.discard("outstanding_assignment")
    if state == "accepted":
        c.require(attempts and attempts[-1]["state"] == "reported", "missing_accepted_result")
    for stage in stages:
        c.require(not c.present(stage, "unconfirmed awaiting_run context stalled stalled_member")
                  and all(p.get("result") in ("done", "skipped", "refused") for p in stage.get("prepare", [])),
                  "unresolved_stage")
        if stage["state"] in ("waiting", "delivered"):
            c.require(state in SUBMITTED and stage is stages[-1] and stage["attempt"] == len(attempts)
                      and stage["kind"] in ("review", "test"), "unsupported_open_stage")
            if stage["state"] == "delivered":
                c.require(stage.get("member") in members and timestamp(stage.get("delivered_at")),
                          "inconsistent_stage")
            else:
                c.require(not stage.get("member") and stage.get("delivered_at") is None,
                          "inconsistent_stage")
            issues.discard("open_stage")
    for entry in (*attempts, *stages):
        for run in entry.get("runs", []):
            c.require(type(run.get("exit")) is int and not run.get("timed_out"), "unresolved_run")


def project(snapshot, head, tasks, phases, db, table, pin):
    """Called on each verified SQLite copy. Keep only links and outcome fingerprints."""
    data = snapshot["data"]
    c.require(data["status"] == "paused" and head.get("pause_settled") is True, "need_settled_pause")
    working(db, table, data["team"], pin)
    if c.present(head, "finish next"):
        snapshot["blockers"].add("team_already_closed")
    members = set()
    for member in head.get("members", []):
        key = member["id"]
        c.require(MEMBER.fullmatch(key) and key not in members, "invalid_roster")
        members.add(key)
        c.require(member.get("state") in ("paused", "active", "not_created", "removed")
                  and not c.present(member, "unread limit_resume relaunch_exited rights_relaunch")
                  and not (member.get("budget") or {}).get("job")
                  and (not member.get("session") or member["state"] != "active"
                       or member.get("team_paused") is True), "member_not_quiet")

    def record(entry):
        return dict(member=entry.get("member", ""), sha256=c.digest(entry))

    owners = []
    for item in data["tasks"]:
        no = item["id"]
        task = tasks[no]
        issues = snapshot["issues"][no]
        check_work(task, issues, members)
        if issues:
            raise c.Refused(f"task_{no}_" + sorted(issues)[0])
        if item["status"] not in c.FINISHED:
            phase = snapshot["phases"][item["phase"]]
            raw = phases.get(item["phase"], {})
            c.require(phase["state"] in ("approved", "draft") and not c.present(
                raw, "urgent pause acceptance_rework awaiting_since") and raw.get("acceptance", "lead") == "lead"
                and raw.get("kind", "plan") == "plan" and not (raw.get("checks") or {}).get("unresolved")
                and "unsupported_dependency" not in snapshot["manual"][no], "unsupported_phase_or_dependency")
        owners.append(dict(id=no, assignee=task.get("assignee", ""), origin=task.get("origin"),
                           outputs=task.get("output", []) if item["status"] not in c.FINISHED else [],
                           hasContext=c.present(task, "description criteria control reopen_note models needs"),
                           role=task.get("role", ""), attempts=[record(a) for a in task.get("attempts", [])],
                           stages=[record(s) for s in (task.get("pipeline_run") or {}).get("runs", [])]))
    snapshot["owners"] = owners
    snapshot["order"] = [p["n"] for p in sorted(snapshot["phases"].values(), key=lambda p: p["order"])]


def check_pins(history, pins):
    source.exact(pins, "team before after")
    c.require(pins["team"] == history["team"] and history["status"] == "paused")
    for key in ("before", "after"):
        pin = pins[key]
        source.exact(pin, "sha256 recordsSha256 layout status revision")
        c.require(SHA.fullmatch(pin["sha256"]) and SHA.fullmatch(pin["recordsSha256"])
                  and all(same(pin[k], history[k]) for k in ("layout", "status", "revision")))
    c.require(pins["after"]["sha256"] == history["source"]
              and pins["before"]["recordsSha256"] == pins["after"]["recordsSha256"])


def task_order(history, owners, order):
    """Reconstruct the only allowed graph. Nothing unfinished can be skipped."""
    tasks = {t["id"]: t for t in history["tasks"]}
    phases = {p["n"]: p for p in history["phases"]}
    if any(t["phase"] == 1 for t in tasks.values()):
        phases.setdefault(1, dict(n=1, title="", barrier=False, state="approved"))
    c.require(type(order) is list and all(type(no) is int for no in order)
              and len(order) == len(phases) and set(order) == phases.keys())
    c.require(type(owners) is list and len(owners) == len(tasks))
    for task, row in zip(tasks.values(), owners):
        source.exact(row, "id origin assignee role outputs hasContext attempts stages")
        c.require(source.number(row["id"]) == task["id"] and
                  (row["origin"] is None or source.number(row["origin"]) in tasks and row["origin"] != row["id"]))
        c.require(row["assignee"] == "" or MEMBER.fullmatch(row["assignee"]))
        c.require(row["role"] == "" or whitewh.plain(row["role"], 128))
        outputs = row["outputs"]
        c.require(type(row["hasContext"]) is bool and type(outputs) is list and len(outputs) <= 8
                  and len(set(outputs)) == len(outputs)
                  and (not outputs or whitewh.plain("paths " + ",".join(outputs))), "unsupported_outputs")
        for value in outputs:
            c.require("," not in value, "unsupported_outputs")
            whitewh.advisory_path(value)
        for key in ("attempts", "stages"):
            c.require(type(row[key]) is list and len(row[key]) == len(task[key]))
            for info in row[key]:
                source.exact(info, "member sha256")
                c.require((info["member"] == "" or MEMBER.fullmatch(info["member"])) and SHA.fullmatch(info["sha256"]))
        attempts, stages = task["attempts"], task["stages"]
        c.require(all(a["state"] not in ("delivering", "unconfirmed", "parked") and a["n"] == i
                      and (a["state"] != "delivered" or task["status"] in DELIVERED and i == len(attempts))
                      for i, a in enumerate(attempts, 1)), "uncertain_attempt")
        if task["status"] == "accepted":
            c.require(attempts and attempts[-1]["state"] == "reported", "missing_accepted_result")
        for i, stage in enumerate(stages, 1):
            c.require(1 <= stage["attempt"] <= len(attempts))
            if stage["state"] in ("waiting", "delivered"):
                c.require(i == len(stages) and task["status"] in SUBMITTED
                          and stage["kind"] in ("review", "test") and stage["attempt"] == len(attempts))
        if task["status"] in c.OPEN:
            c.require(row["assignee"] and row["attempts"] and row["attempts"][-1]["member"] == row["assignee"]
                      and task["attempts"][-1]["state"] == ("delivered" if task["status"] in DELIVERED else "reported"))
    by_id = {r["id"]: r for r in owners}
    pending, inputs = {}, set()
    for phase in order:
        left = {n: t for n, t in tasks.items() if t["phase"] == phase and t["status"] not in c.FINISHED}
        while left:
            # import_fork.validate has already rejected cycles and missing nodes.
            no = next(n for n, t in left.items() if not any(d["task"] in left for d in t["deps"]))
            task = left.pop(no)
            c.require(phases[phase]["state"] in ("draft", "approved"), "unsupported_phase")
            needs = []
            for dep in task["deps"]:
                target = dep["task"]
                if tasks[target]["status"] == "accepted":
                    inputs.add(target)
                else:
                    c.require(target in pending, "unsatisfied_dependency")
                    needs.append(pending[target]["number"])
            c.require(len(needs) <= 8, "dependency_limit")
            pending[no] = dict(number=len(pending) + 1, task=task, lineage=by_id[no], needs=sorted(needs))
    c.require(1 <= len(pending) <= whitewh.TASKS and len({r["task"]["phase"] for r in pending.values()})
              <= whitewh.PHASES, "destination_limit")
    return phases, pending, [tasks[n] for n in sorted(inputs)]


def authors(lineage):
    return {name for name in (lineage["assignee"], *(a["member"] for a in lineage["attempts"])) if name}


def decision(task):
    if task["status"] in SUBMITTED:
        return "verify"
    if task["status"] in DELIVERED or task["attempts"] or task["stages"]:
        return "continue"
    return "draft"


def template(history, pins, owners, order):
    check_pins(history, pins)
    _, pending, inputs = task_order(history, owners, order)
    names = sorted(set().union(*(authors(row["lineage"]) for row in pending.values())))
    c.require(len(names) <= 14, "worker_limit")
    slots = {name: n for n, name in enumerate(names, 2)}
    members = ["Lead", *[name if len(name) <= 24 else f"Worker {i}" for i, name in enumerate(names, 1)],
               "Reviewer"] if names else ["Lead", "Worker", "Reviewer"]
    rows = []
    soft = False
    for no, row in pending.items():
        task, old = row["task"], row["lineage"]
        soft |= any(d["kind"] == "soft" for d in task["deps"])
        info = dict(task=no, title=task["title"], status=task["status"], phase=task["phase"],
                    assignee=old["assignee"], origin=old["origin"], dependencies=task["deps"],
                    outputs=old["outputs"], hasContext=old["hasContext"],
                    previousAttempt=task["attempts"][-1]["id"] if task["attempts"] else None,
                    pipeline=task["pipeline"], required=decision(task))
        rows.append(dict(source=info, decision="", evidence="", text=task["title"] if decision(task) == "draft" else "",
                         details="", criteria="", pipeline="", minutes=15, owner=slots.get(old["assignee"], 2)))
    sheet = dict(format=FORMAT, pins=pins, historySha256=c.digest([pins, history, owners, order]), sourceFrozen=False,
                 name=history["name"], goal="", members=members, workers=slots,
                 strengthenSoftDependencies=False if soft else None,
                 verifiedInputs=[dict(task=t["id"], title=t["title"], previousAttempt=t["attempts"][-1]["id"],
                                      evidence="") for t in inputs], tasks=rows)
    return deepcopy(sheet)


def assemble(history, owners, order, choices, *, operations=whitewh.EFFECTS):
    """Turn a complete, source-bound decision sheet into a data-only Standard plan."""
    expected = template(history, choices["pins"], owners, order)
    source.exact(choices, " ".join(expected))
    c.require(choices["sourceFrozen"] is True, "confirm_source_frozen")
    for key in ("format", "historySha256", "workers"):
        c.require(same(choices[key], expected[key]), "changed_source")
    c.require(choices["strengthenSoftDependencies"] is
              (None if expected["strengthenSoftDependencies"] is None else True), "confirm_stronger_dependencies")
    inputs = source.items(choices["verifiedInputs"], source.TASKS)
    c.require(len(inputs) == len(expected["verifiedInputs"]), "missing_input")
    for row, required in zip(inputs, expected["verifiedInputs"]):
        c.require(same(dict(row, evidence=""), required) and whitewh.plain(row["evidence"], 160),
                  "verify_accepted_input")
    members = choices["members"]
    c.require(type(members) is list and len(members) >= len(expected["members"]), "missing_worker")
    phases, pending, _ = task_order(history, owners, order)
    rows = source.items(choices["tasks"], whitewh.TASKS)
    c.require(len(rows) == len(pending), "missing_task")
    groups = {}
    for item, default, row in zip(rows, expected["tasks"], pending.values()):
        source.exact(item, " ".join(default))
        c.require(same(item["source"], default["source"]), "changed_task")
        task, old = row["task"], row["lineage"]
        action = item["decision"]
        c.require(action == decision(task), "missing_decision")
        if old["assignee"]:
            c.require(item["owner"] == choices["workers"][old["assignee"]], "changed_owner")
        if old["hasContext"]:
            c.require(item["details"], "review_task_context")
        if action != "draft":
            c.require(whitewh.plain(item["evidence"], 160) and item["details"]
                      and item["text"] != task["title"], "describe_remaining_work")
        else:
            c.require(item["evidence"] == "", "unexpected_evidence")
        c.require(item["pipeline"] in ("docs", "code", "check", "desktop", "release"),
                  "select_independent_check")
        phase = phases[task["phase"]]
        group = groups.setdefault(phase["n"], dict(name=phase["title"] or f"Phase {phase['n']}",
                                                    barrier=not groups or phase["barrier"], tasks=[]))
        work = {k: item[k] for k in ("text", "criteria", "owner", "minutes", "pipeline")}
        if item["details"] != "":
            work["details"] = item["details"]
        group["tasks"].append(dict(work, deps=row["needs"]))
    plan = dict(format="whitewh.team/1", name=choices["name"], goal=choices["goal"],
                members=members, phases=list(groups.values()))
    estimate = whitewh.validate_plan(plan)
    c.require(estimate["operations"] <= operations, "over_budget")
    for item, row in zip(rows, pending.values()):
        prior = {choices["workers"][name] for name in authors(row["lineage"])}
        for kind in whitewh.CATALOG[item["pipeline"]]:
            if kind in whitewh.CHECKS:
                slot = whitewh.executor(dict(item, routes=[0, 0, 0]), kind, len(members))
                c.require(slot not in prior, "previous_author_as_checker")
    return plan


def validate(history, continuation, *, operations=whitewh.EFFECTS):
    """The source operator reconstructs the plan even for a hand-edited program."""
    source.exact(continuation, "owners order decisions plan")
    plan = assemble(history, continuation["owners"], continuation["order"], continuation["decisions"],
                    operations=operations)
    c.require(same(plan, continuation["plan"]), "changed_plan")


def capture(before, after, team):
    snapshot, pins = c.read_pair(before, after, team, project=project)
    if snapshot["blockers"]:
        raise c.Refused(sorted(snapshot["blockers"])[0])
    c.require(snapshot["data"]["tasks"], "empty_team")
    return snapshot["data"], pins, snapshot["owners"], snapshot["order"]


def prepare(captured, choices, *, findings=False, operations=whitewh.EFFECTS, prior_sha256=None):
    # configure also uses validate() to recognize an installation without
    # access to the backups. Import it only in the program generator.
    if __package__:
        from . import configure
    else:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        try:
            import configure
        finally:
            sys.path.pop(0)
    history, pins, owners, order = captured
    c.require(same(choices["pins"], pins), "changed_source")
    c.require(type(operations) is int and whitewh.EFFECTS <= operations <= whitewh.MAX_EFFECTS, "invalid_budget")
    plan = assemble(history, owners, order, choices, operations=operations)
    transfer = dict(history, continuation=dict(owners=owners, order=order, decisions=choices, plan=plan))
    program = configure.render(len(plan["members"]), transfer, findings=findings, operations=operations,
                               prior_sha256=prior_sha256)
    c.require(configure.recognized(program), "unrecognized_program")
    return dict(sha256=hashlib.sha256(program).hexdigest(), bytes=len(program),
                slots=len(plan["members"]), onePass=dict(whitewh.validate_plan(plan), limit=operations), history=transfer,
                **({"operationLimit": operations} if operations > whitewh.EFFECTS else {}),
                **({"resultTextBytes": 384} if findings else {})), program


def private(path):
    path = path.absolute()
    c.require(path == path.resolve(strict=True), "no_links")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW), "rb") as file:
        info = os.fstat(file.fileno())
        c.require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                  and info.st_mode & 0o077 == 0 and 0 < info.st_size <= LIMIT, "need_private_file")
        data = file.read(LIMIT + 1)
        check = path.lstat()
        c.require(len(data) == info.st_size and os.path.samestat(info, check)
                  and info.st_ctime_ns == check.st_ctime_ns, "changed_file")
        return data


def publish(path, program):
    """Expose the complete reviewed program atomically. Never replace an earlier publication."""
    folder = path.absolute().parent
    mode = folder.lstat()
    c.require(folder == folder.resolve(strict=True) and stat.S_ISDIR(mode.st_mode)
              and mode.st_uid == os.getuid() and not mode.st_mode & 0o077, "need_private_folder")
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        draft = Path(temp) / "prepared"
        with os.fdopen(os.open(draft, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
            file.write(program)
            file.flush()
            os.fsync(file.fileno())
        try:
            os.link(draft, path)
        except FileExistsError as error:
            raise c.Refused("destination_exists") from error
    directory = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("mode", choices=("template", "review", "write", "verify"))
    parser.add_argument("--before", required=True, type=Path)
    parser.add_argument("--after", required=True, type=Path)
    parser.add_argument("--team", required=True)
    parser.add_argument("--decisions", type=Path)
    parser.add_argument("--expect")
    parser.add_argument("--findings", action="store_true",
                        help="Review and permit short text on new result tickets")
    parser.add_argument("--operations", type=int, default=whitewh.EFFECTS,
                        help="Set the installation limit for starts and sends (128–1024). Defaults to 128.")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args(argv)
    try:
        final = args.mode in ("write", "verify")
        c.require((args.decisions is not None) == (args.mode != "template")
                  and (args.expect is not None) == (args.output is not None) == final, "invalid_arguments")
        captured = capture(args.before, args.after, args.team)
        if args.mode == "template":
            result = template(*captured)
            c.require(len(c.encode(result)) <= LIMIT, "template_too_large")
        else:
            choices = source.parse(private(args.decisions).decode("utf-8"))
            result, program = prepare(captured, choices, findings=args.findings, operations=args.operations,
                                      prior_sha256=args.expect if args.mode == "verify" else None)
            if final:
                c.require(args.expect == result["sha256"], "changed_review")
                if args.mode == "write":
                    publish(args.output, program)
                c.require(private(args.output) == program, "different_program")
                result = dict(sha256=args.expect, slots=result["slots"], bytes=len(program), verified=True)
        print(c.encode(result).decode("ascii"))
        return 0
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, OverflowError, AttributeError) as error:
        code = str(error) if isinstance(error, c.Refused) else "invalid_source_or_decision"
        print(c.encode(dict(error=code)).decode("ascii"), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
