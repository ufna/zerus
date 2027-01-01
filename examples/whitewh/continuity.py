"""Compare two closed WhiteWh backups and propose draft commands. No operator access."""

import argparse
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import sys

if __package__:
    from . import import_fork as source
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import import_fork as source
    finally:
        sys.path.pop(0)


FORMAT = "whitewh.continuity/1"
MAX_PAGE = 12
FINISHED = {"accepted", "rejected", "cancelled"}
OPEN = {"assigned", "in_progress", "submitted", "in_review", "in_test"}
ALERTS = ("stale_report", "handout_unconfirmed", "stage_unconfirmed", "stop_unconfirmed", "brief_unconfirmed",
          "unconfirmed", "attempt_resend_uncertain", "own_paste_uncertain", "working_unread_expired")
HANDOFF = "park hold waits prepare continuation merge untested_merge rework_since subteam"


class Refused(ValueError):
    pass


def require(ok, code="invalid_source"):
    if not ok:
        raise Refused(code)


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def digest(value):
    return hashlib.sha256(encode(value)).hexdigest()


def present(value, keys):
    return any(value.get(key) for key in keys.split())


def unresolved_notice(notice):
    return notice not in ("none", "sent", None)


def history(task, issues):
    """Audit the assignment history even for terminal tasks and archived records."""
    state = task["status"]
    if state in OPEN:
        issues.add("outstanding_assignment")
    if present(task, HANDOFF):
        issues.add("pending_handoff")
    if state not in FINISHED and task.get("assignee"):
        issues.add("assigned_member")
    attempts = task.get("attempts", [])
    if not attempts and state in OPEN | {"accepted", "rejected"}:
        issues.add("missing_attempt")
    if state in ("accepted", "rejected") and not any(
            a["state"] in ("reported", "rejected") and (a.get("report") or a.get("check")) for a in attempts):
        issues.add("missing_outcome")
    for i, attempt in enumerate(attempts, 1):
        if attempt["n"] != i:
            issues.add("missing_attempt")
        status = attempt["state"]
        if status in ("delivering", "delivered", "unconfirmed", "parked"):
            issues.add(status)
        if status == "reported" and (not (attempt.get("report") or attempt.get("check")) or state not in FINISHED):
            issues.add("unsettled_report")
        if (attempt.get("awaited_run") or
                any(s.get("result") not in ("done", "skipped", "refused") for s in attempt.get("prepare", []))):
            issues.add("pending_handoff")
        if unresolved_notice(attempt.get("notice")) or attempt.get("interim"):
            issues.add("unresolved_notice")
    run = task.get("pipeline_run") or {}
    if run.get("trimmed_returns"):
        issues.add("incomplete_stages")
    stages = run.get("runs", [])
    for stage in stages:
        if not 1 <= stage["attempt"] <= len(attempts):
            issues.add("missing_stage_attempt")
        if (stage["state"] in ("waiting", "delivered") or
                present(stage, "unconfirmed awaiting_run context stalled")):
            issues.add("open_stage")
    for entry in (*attempts, *stages):
        for question in entry.get("questions", []):
            if (not question.get("answer") and question.get("answered_at") is None
                    or unresolved_notice(question.get("notice"))):
                issues.add("open_question")


def audit(db, data, *, project=None):
    """Inspect fields deliberately omitted from the portable, redacted installation history."""
    team = data["team"]
    blockers, issues, manual = set(), defaultdict(set), defaultdict(set)
    remaining = source.MAX_READ
    pin = hashlib.sha256()

    def record(row, kind=dict):
        nonlocal remaining
        raw = row[-1]
        require(type(raw) is str)
        payload = raw.encode()
        remaining -= len(payload)
        require(len(payload) <= source.MAX_ROW and remaining >= 0, "audit_limit")
        pin.update(encode([*row[:-1], hashlib.sha256(payload).hexdigest()]) + b"\n")
        obj = source.parse(raw)
        require(type(obj) is kind)
        return obj

    def table(name):
        found = db.execute("SELECT type,sql FROM sqlite_schema WHERE name=?", (name,)).fetchone()
        if found:
            require(found[0] == "table" and re.match(r"CREATE\s+TABLE\b", found[1], re.I))
        return bool(found)

    # decode() already bounded these tables on this immutable copy. Include
    # row identities, order, revisions and unprojected content in the fence.
    def rows(name, columns, order, bound):
        if table(name):
            query = f"SELECT {columns},payload FROM {name} WHERE team=? ORDER BY {order} LIMIT ?"
            for i, row in enumerate(db.execute(query, (team, bound + 1))):
                require(i < bound, "audit_limit")
                yield row[0], record(row)

    def archived(name, columns, bound, live, projection):
        key = columns.split(",")[0]
        saved = dict(rows(name, columns, key, bound))

        def links(task):
            return [{"kind": "hard", **d} for d in source.items(task.get("deps", []), source.TASKS)]

        def verify(no, stub):
            # The fork retains display stubs in the plan and archive. Layouts
            # 2 and 3 can also attach separate attempt rows to the plan copy.
            # No stub can carry work which the full payload would overwrite.
            original = saved[no]
            if key == "task":
                # The fork originally omitted links and origin from stubs.
                supplied = links(stub)
                if (not stub.get("archived") or stub.get("id") != no
                        or stub.get("phase", 1) != original["phase"]
                        or any(stub.get(k) != original.get(k) for k in ("title", "status"))
                        or stub.get("assignee", "") != original.get("assignee", "")
                        or stub.get("attempts", []) != [] or stub.get("pipeline_run") is not None
                        or any(stub.get(k) is not None for k in HANDOFF.split() if k != "prepare")
                        or stub.get("prepare", []) != []
                        or (supplied and supplied != links(original))
                        or (stub.get("origin") is not None and stub["origin"] != original.get("origin"))):
                    issues[no].add("inconsistent_archive")
            elif (not stub.get("archived") or stub.get("n") != no
                  or stub.get("title", "") != original.get("title", "")
                  or stub.get("state") != original.get("state")
                  or present(stub, "pause awaiting_since")):
                blockers.add("inconsistent_archive")

        for no in saved.keys() & live.keys():
            verify(no, live[no])
        if saved and any(r[1] == projection for r in db.execute(f"PRAGMA table_info({name})")):
            query = (f"SELECT {key},CASE WHEN length(CAST({projection} AS BLOB))<=? THEN {projection} END "
                     f"FROM {name} WHERE team=? ORDER BY {key} LIMIT ?")
            for row in db.execute(query, (source.MAX_ROW, team, bound + 1)):
                verify(row[0], record(row))
        return saved

    keys = {row[1] for row in db.execute("PRAGMA table_info(teams)")}
    version = "head_rev" if "head_rev" in keys else "NULL"
    row = db.execute(f"SELECT revision,status,updated,{version},payload FROM teams WHERE id=?", (team,)).fetchone()
    head = record(row)
    if data["layout"] > 1 and (type(row[3]) is not int or not 0 <= row[3] <= data["revision"]):
        blockers.add("missing_head_revision")
    for name, minimum in (("team_tasks", 2), ("team_attempts", 2), ("team_lead_changes", 3)):
        if (data["layout"] < minimum and table(name)
                and db.execute(f"SELECT 1 FROM {name} WHERE team=? LIMIT 1", (team,)).fetchone()):
            blockers.add("mixed_layout")
    # The fork uses this projection only when its revision matches. Older
    # writers leave it stale and use the head instead.
    if {"members", "members_rev"} <= keys:
        projected = db.execute("SELECT members_rev,CASE WHEN length(CAST(members AS BLOB))<=? "
                               "THEN members END FROM teams WHERE id=? AND members_rev=revision",
                               (source.MAX_ROW, team)).fetchone()
        if projected and record(projected, list) != head.get("members", []):
            blockers.add("member_mismatch")
    if data["status"] not in ("paused", "stopped"):
        blockers.add("team_active")
    if data["status"] == "paused" and (head.get("pause_settled") is not True or
                                       (head.get("paused") or {}).get("reason") == "replan"):
        blockers.add("pause_unsettled")
    if (present(head, "pending_additions free_close_pending starved_delivery starved_retry merge_not_run "
                      "outbox_failures test_full_proposal draft children parent scratch_teams scratch_parent "
                      "lead_stall mode_proposal plan_mode_offer")
            or any(unresolved_notice(head.get(k)) for k in ("brief", "idle"))
            or any(unresolved_notice(item.get("notice")) for k in ("stops", "continues")
                   for item in head.get(k, []))):
        blockers.add("pending_team_action")
    for member in source.items(head.get("members", []), 200):
        if (present(member, "pending terminal_question urgent input_block permission jobs services "
                            "background_since restart_pending model_switch context_compact handoff replaced_busy "
                            "draining host_waits unassigned terminal_escalation deferred launch_after_swap")
                or (member.get("check") or {}).get("state", "agree") != "agree"
                or data["status"] == "stopped" and member.get("session") and member.get("state") == "active"):
            blockers.add("pending_member_action")

    # In layout 3 the head records only the identities of changed tasks and
    # phases. Their pre-change records live separately, with at most 300 changes.
    if data["layout"] == 3:
        missing = {}
        for change in source.items(head.get("lead_changes", []), 300):
            expected = (change.get("changed", []), change.get("phases_changed", []))
            if any(expected):
                missing[change["id"]] = expected
        if table("team_lead_changes"):
            query = ("SELECT id,rev,CASE WHEN length(CAST(payload AS BLOB))<=? THEN payload END "
                     "FROM team_lead_changes WHERE team=? ORDER BY id LIMIT 301")
            for i, row in enumerate(db.execute(query, (source.MAX_ROW, team))):
                require(i < 300 and type(row[1]) is int and 0 <= row[1] <= data["revision"])
                change = record(row)
                found = ([t["id"] for t in source.items(change.get("tasks_before", []), source.TASKS)],
                         [p["n"] for p in source.items(change.get("phases_before", []), source.PHASES)])
                if missing.pop(row[0], None) != found:
                    blockers.add("missing_change_history")
        if missing:
            blockers.add("missing_change_history")

    phases = {p["n"]: p for p in head.get("phases", [])}
    old_phases = archived("team_phase_archive", "phase", source.PHASES, phases, "header")
    phases.update(old_phases)
    if data["layout"] == 1:
        tasks = {task["id"]: task for task in head.get("tasks", [])}
    else:
        tasks = dict(rows("team_tasks", "task,ord,rev", "ord", source.TASKS))
        for task in tasks.values():
            task["attempts"] = []
        for no, attempt in rows("team_attempts", "task,ord,attempt,rev", "task,ord", source.STEPS):
            tasks[no]["attempts"].append(attempt)
    old_tasks = archived("team_task_archive", "task,phase,status", source.TASKS, tasks, "stub")
    tasks.update(old_tasks)
    require(len(tasks) == len(data["tasks"]) and len(phases) == len(data["phases"]))
    for no, task in tasks.items():
        history(task, issues[no])
        if (no in old_tasks or task.get("phase", 1) in old_phases) and task["status"] not in FINISHED:
            issues[no].add("unfinished_archive")
        if task.get("added_late"):
            manual[no].add("added_late")
        if any(set(dep) - {"task", "kind"} for dep in task.get("deps", [])):
            manual[no].add("unsupported_dependency")

    # A rejected late report is recorded in events, not in the attempt.
    # Read a cursor and only the bounded alert classes, never a full feed.
    if not table("events"):
        blockers.add("missing_events")
    else:
        fields = "seq,kind,at,CASE WHEN length(CAST(payload AS BLOB))<=? THEN payload END"
        latest = db.execute(f"SELECT {fields} FROM events WHERE team=? ORDER BY seq DESC LIMIT 1",
                            (source.MAX_ROW, team)).fetchone()
        if not latest:
            blockers.add("missing_events")
        elif latest[1] not in ALERTS:
            record(latest)
        for kind in ALERTS:
            query = (f"SELECT {fields} FROM events WHERE team=? AND kind=? "
                     "ORDER BY at,seq LIMIT ?")
            for i, row in enumerate(db.execute(query, (source.MAX_ROW, team, kind, source.TASKS + 1))):
                require(i < source.TASKS, "audit_limit")
                no = record(row).get("task")
                if type(no) is int and no in tasks:
                    issues[no].add(kind)
                else:
                    blockers.add(kind)
    metadata = {}
    for phase in data["phases"]:
        no = phase["n"]
        raw = phases[no]
        order = source.number(raw.get("order", 0), 0) or no
        if phase["state"] == "awaiting_acceptance":
            blockers.add("phase_decision")
        unsupported = (raw.get("kind", "plan") != "plan" or raw.get("acceptance", "lead") != "lead"
                       or present(raw, "urgent pause target_hours checks acceptance_rework"))
        metadata[no] = dict(phase, order=order, unsupported=unsupported)
    if 1 not in metadata and any(t["phase"] == 1 for t in data["tasks"]):
        metadata[1] = dict(n=1, title="", state="approved", barrier=False, order=1, unsupported=False)
    if len({p["order"] for p in metadata.values()}) != len(metadata):
        blockers.add("ambiguous_phase_order")
    snapshot = dict(data=data, phases=metadata, issues=issues, manual=manual, blockers=blockers)
    if project is not None:
        # A continuation needs the old assignees and receipts. Extract only
        # the reviewed projection here, on the very same immutable copy.
        project(snapshot, head, tasks, phases, db, table, pin)
    if any(issues.values()):
        blockers.add("reconcile_history")
    snapshot["records"] = pin.hexdigest()
    return snapshot


def plain(text, limit):
    return text.isprintable() and 0 < len(text) <= limit and text.strip() == text


def classify(snapshot):
    """Order hard dependencies within a phase, retaining phase order and all barriers."""
    phases, tasks = snapshot["phases"], snapshot["data"]["tasks"]
    result, drafts = [], {}
    prior_manual = False
    target_phase = 0
    for phase in sorted(phases.values(), key=lambda p: (p["order"], p["n"])):
        name = phase["title"] or f"Phase {phase['n']}"
        left = {t["id"]: t for t in tasks if t["phase"] == phase["n"]}
        first, incomplete = True, False
        while left:
            # The validated graph is acyclic. Keep source order for peers.
            n = next(n for n, t in left.items() if not any(d["task"] in left for d in t["deps"]))
            task = left.pop(n)
            status, deps = task["status"], task["deps"]
            reasons = set(snapshot["issues"][n])
            row = dict(task=n, phase=phase["n"], status=status, attempts=len(task["attempts"]),
                       stages=len(task["stages"]), dependencyCount=len(deps), dependencies=deps[:8])
            result.append(row)
            if status in FINISHED and not reasons:
                row["classification"] = "settled"
                continue
            reasons.update(snapshot["manual"][n])
            if task["locked"] or task["pipeline"]:
                reasons.add("unsupported_task")
            if task["attempts"] or task["stages"]:
                reasons.add("existing_work")
            if (phase["state"] not in ("draft", "approved") or phase["unsupported"]
                    or not plain(name, 48)):
                reasons.add("unsupported_phase")
            if prior_manual and phase["barrier"]:
                reasons.add("unresolved_barrier")
            if len(deps) > 8 or any(dep["kind"] != "hard" for dep in deps):
                reasons.add("unsupported_dependency")
            if any(dep["task"] not in drafts for dep in deps):
                reasons.add("unresolved_dependency")
            needs = sorted(drafts[d["task"]] for d in deps if d["task"] in drafts)
            prefix = "[" + ",".join(map(str, needs)) + "] " if needs else ""
            title = task["title"]
            if (not plain(title, 96) or title.startswith("[") or len(title.encode()) > 108
                    or len(prefix + title) > 96):
                reasons.add("unsupported_title")
            if reasons:
                incomplete = True
                row.update(classification="manual", reasons=sorted(reasons))
                continue
            if first:
                target_phase += 1
            drafts[n] = len(drafts) + 1
            row.update(classification="draft", target=drafts[n], targetPhase=target_phase,
                       first=first, phaseTitle=name, barrier=phase["barrier"], title=title, needs=needs)
            first = False
        prior_manual |= incomplete
    if len(drafts) > 64 or target_phase > 8:
        snapshot["blockers"].add("destination_limit")
    return result


def commands(row):
    """The destination is a new, empty standard plan. No approval or dispatch action."""
    steps = []
    if row["first"]:
        steps.append(dict(id="phases"))
        if row["targetPhase"] == 1:
            steps.extend([dict(id="rename", value=row["phaseTitle"]), dict(id="home")])
        else:
            steps.append(dict(id="extend", value=row["phaseTitle"]))
            if not row["barrier"]:
                steps.extend([dict(id="phases"), dict(id="barrier"), dict(id="home")])
    prefix = "[" + ",".join(map(str, row["needs"])) + "] " if row["needs"] else ""
    steps.append(dict(id="add", value=prefix + row["title"]))
    return steps


def read_pair(before, after, team, *, project=None):
    """Audit the same records on two independent, closed copies."""
    def identity(path):
        state = os.stat(path, follow_symlinks=False)
        require(not any(os.path.lexists(str(path) + suffix) for suffix in ("-wal", "-journal", "-shm")))
        return state.st_dev, state.st_ino, state.st_size, state.st_mtime_ns, state.st_ctime_ns

    pins = identity(before), identity(after)
    require(pins[0][:2] != pins[1][:2], "need_distinct_backups")

    def inspect(db, data):
        return audit(db, data, project=project)

    first, second = [source.read_snapshot(path, team, audit=inspect) for path in (before, after)]
    require(pins == (identity(before), identity(after)), "changed_inputs")
    blockers = first["blockers"] | second["blockers"]
    for key in ("layout", "revision", "status"):
        if first["data"][key] != second["data"][key]:
            blockers.add("changed_" + key)
    if first["records"] != second["records"]:
        blockers.add("changed_records")

    def pin(snapshot):
        data = snapshot["data"]
        return dict(sha256=data["source"], recordsSha256=snapshot["records"], layout=data["layout"],
                    status=data["status"], revision=data["revision"])

    second["blockers"] = blockers
    return second, dict(team=team, before=pin(first), after=pin(second))


def _compare(before, after, team, expect):
    """Derive all output from the same two verified copies, independently of page size."""
    require(expect is None or type(expect) is str and re.fullmatch("[a-f0-9]{64}", expect), "invalid_digest")
    second, pins = read_pair(before, after, team)
    rows = classify(second)
    blockers = second["blockers"]
    counts = Counter(row["classification"] for row in rows)
    if not counts["draft"]:
        blockers.add("no_drafts")
    drafts = [row for row in rows if row["classification"] == "draft"] if not blockers else []
    instructions = [commands(row) for row in drafts]
    scope = dict(format=FORMAT, **pins,
                 counts=dict(counts), blockers=sorted(blockers), rowsSha256=digest(rows),
                 sourceTasks=[row["task"] for row in drafts],
                 destination="empty_standard_draft", commandsSha256=digest(instructions))
    key = digest(scope)
    if expect is not None:
        require(expect == key, "changed_review")
        require(not blockers, "cutover_blocked")
    return second["data"], scope, instructions, rows, key


def seed(before, after, team, expect):
    """Return reviewed portable history, scope and ordered draft command groups. Execute nothing."""
    require(expect is not None, "expected_digest_required_for_plan")
    data, scope, instructions, _, _ = _compare(before, after, team, expect)
    return data, scope, instructions


def report(before, after, team, *, expect=None, offset=0, limit=8):
    """Return one deterministic page. Only a pinned, quiet comparison can include commands."""
    require(type(offset) is int and 0 <= offset < source.TASKS and type(limit) is int and 1 <= limit <= MAX_PAGE,
            "invalid_page")
    _, scope, instructions, rows, key = _compare(before, after, team, expect)
    require(offset == 0 or offset < len(rows), "invalid_page")
    page = rows[offset:offset + limit]
    if expect is not None:
        for row in page:
            if row["classification"] == "draft":
                row["commands"] = instructions[row["target"] - 1]
    end = offset + len(page)
    return dict(mode="plan" if expect is not None else "preview", scope=scope, scopeSha256=key,
                offset=offset, nextOffset=end if end < len(rows) else None, rows=page)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("mode", choices=("preview", "plan"))
    parser.add_argument("--before", required=True, type=Path)
    parser.add_argument("--after", required=True, type=Path)
    parser.add_argument("--team", required=True)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--limit", type=int, default=8)
    parser.add_argument("--expect")
    args = parser.parse_args(argv)
    try:
        require((args.mode == "plan") == (args.expect is not None), "expected_digest_required_for_plan")
        result = report(args.before, args.after, args.team, expect=args.expect, offset=args.offset, limit=args.limit)
        print(encode(result).decode("ascii"))
        return 0
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, OverflowError) as error:
        code = str(error) if isinstance(error, Refused) else "invalid_source"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
