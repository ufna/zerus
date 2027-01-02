"""List WhiteWh owner decisions from explicitly named private source operators."""

import argparse
from contextlib import closing, contextmanager
import fcntl
from itertools import zip_longest
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import time
from types import SimpleNamespace
import uuid

if __package__:
    from . import control
    from .whitewh import FREE_BUILD, checkpoint_version, delayed_request, initial_plan, lead_cutoff, stage_limit
else:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import control
        from whitewh import FREE_BUILD, checkpoint_version, delayed_request, initial_plan, lead_cutoff, stage_limit
    finally:
        sys.path.pop(0)


# Only fixed descriptions and checked identifiers cross the reporting boundary.
ACTIONS = {
    "unavailable": "Check the private operator and kit. Read this team again before deciding.",
    "inactive": "Check operator status and authorization before acting.",
    "command": "Inspect the unresolved page command and query its original outcome.",
    "notification": "Check the original operator notification receipt. Do not resubmit.",
    "delivery": "Inspect the owner audit for uncertain delivery. Do not repeat the input.",
    "git_unknown": "Inspect the original local Git transaction. Do not replay the update.",
    "missing": "Inspect the missing reservation and original receipt. Do not retry.",
    "pending": "Check the original reservation in the operator audit before continuing.",
    "error": "Inspect the operator audit and Waiting for you before continuing.",
    "exhausted": "Check the remaining grant and unfinished work before dispatch.",
    "held": "Open the task and inspect Attempts and evidence before authorizing a correction.",
    "phase_build": "Inspect the failed phase build in Tests and builds. Review a new attempt there.",
    "files": "Review clean output paths and prior changes again with the operator for this attempt.",
    "slot": "Review the unavailable member and affected assignments.",
    "question": "Open the task by number in Plan, then choose Read question to answer or decline.",
    "parked": "Inspect the task's waiting condition before resuming.",
    "build": "Review the Build inputs with the operator for this attempt.",
    "command_check": "Check the script, commit and exit map with the source operator.",
    "land": "Check the measured commit, local queue and original Git outcome.",
    "owner": "Review build evidence in Waiting for you before recording a verdict.",
    "decide": "Review the self-check and decide in Waiting for you.",
    "recommendation": "Review the pipeline suggestion in Designer.",
    "inbox": "Open the numbered Lead inbox request and review its result.",
    "delayed": "This request reached the Lead wait limit. Check its original session.",
    "budget": "Review elapsed time and notices in Team operations / Time budgets.",
    "plan": "Review all phases, routes and dependencies before approving the whole Standard plan.",
    "draft": "Inspect the draft, routes and dependencies in Phases before approval.",
    "paused": "Check the pause and outstanding work before resuming.",
}


class Invalid(ValueError):
    pass


def require(ok, code="invalid_data"):
    if not ok:
        raise Invalid(code)


def number(value, maximum, low=1):
    require(type(value) is int and low <= value <= maximum)
    return value


def digest(value):
    return control.digest(control.encode(value))


def stamp(path, *, folder=False, private=True):
    info = path.lstat()
    require(info.st_uid == os.geteuid() and not info.st_mode & (0o077 if private else 0o022)
            and (stat.S_ISDIR(info.st_mode) if folder else stat.S_ISREG(info.st_mode) and info.st_nlink == 1),
            "unsafe_storage")
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


@contextmanager
def snapshot(path, *, operator=False):
    # The source operator uses rollback journals. Never open a live WAL, create
    # shared-memory files, attempt recovery, or read past an interrupted write.
    def pin():
        require(not any(os.path.lexists(str(path) + s) for s in ("-wal", "-shm", "-journal")), "busy")
        return stamp(path, private=operator)

    before = pin()
    require(0 < before[2] <= 1 << 30, "size_limit")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True, timeout=0)) as db:
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA temp_store=MEMORY")
        if hasattr(db, "setlimit"):
            db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, 2 << 20)
        ticks = iter(range(1000))
        db.set_progress_handler(lambda: next(ticks, None) is None, 1000)
        schema = db.execute("SELECT type,sql FROM sqlite_schema WHERE type IN ('table','view') LIMIT 65").fetchall()
        require(len(schema) <= 64 and all(t == "table" and re.match(r"CREATE\s+TABLE\b", sql, re.I)
                                          for t, sql in schema), "unsupported_store")
        yield db
    require(pin() == before, "changed")


def one(db, sql):
    rows = db.execute(sql + " LIMIT 2").fetchall()
    require(len(rows) == 1)
    return rows[0]


def _draft(db):
    try:
        version = checkpoint_version(db)
    except ValueError:
        raise Invalid("unsupported_checkpoint") from None
    data = json.loads(one(db, "SELECT data FROM team")[0], object_pairs_hook=control.unique)
    tasks = {}
    for n, (key, text) in enumerate(db.execute("SELECT number,data FROM task ORDER BY number LIMIT 65"), 1):
        require(n <= 64 and len(text) <= 8192, "size_limit")
        task = json.loads(text, object_pairs_hook=control.unique)
        require(key == number(task["n"], 64) == n)
        tasks[n] = task
    return version, data, tasks


def _draft_sha(version, data, tasks):
    # Page navigation consumes revisions. Keep all execution settings, task
    # details and routing decisions bound across the entire private review.
    navigation = {"revision", "screen", "page", "focus", "selected", "plan_review"}
    return digest([version, {k: v for k, v in data.items() if k not in navigation}, tasks])


def draft_sha(db):
    """Pin one bounded WhiteWh plan from an already open checkpoint snapshot."""
    return _draft_sha(*_draft(db))


def checkpoint(db, team, targets, history, now, add, *, operations=control.DEFAULT_OPERATIONS):
    version, data, tasks = _draft(db)
    require(data.get("previous_team") == history, "different_history")
    require(data.get("operation_limit", control.DEFAULT_OPERATIONS) == operations, "different_operation_limit")
    team["revision"] = number(data["revision"], 2**53 - 1)
    slots, phases = len(targets), data["phases"]
    require(len(data["roles"]) == slots and 1 <= len(phases) <= 8
            and (data["targets"] == targets or data["targets"] == [] and not data["effects"]),
            "different_roster")
    if data["error"]:
        add("error")
    if data["paused"]:
        add("paused")
    for seat in data["unavailable"]:
        add("slot", slot=number(seat, slots))
    if (data["proposal"] or {}).get("state") in ("ready", "failed"):
        add("recommendation")
    inbox = data.get("inbox", [])
    require(len(inbox) <= 32)
    delegated = set()
    cutoff = lead_cutoff(db, data, now) if inbox else None
    for n, item in enumerate(inbox, 1):
        require(item["id"] == n)
        state = item["state"]
        if item.get("escalation") and state in ("queued", "starting", "running"):
            delegated.add(number(item["task"]["n"], 64))
        if state in ("ready", "answered", "failed", "deferred"):
            require(item["kind"] in ("add", "pipeline", "retry", "question", "budget", "priority"))
            add("inbox", request=n, topic=item["kind"], state=state)
        elif delayed_request(item, cutoff):
            add("delayed", request=n, minutes=(now - cutoff) // 60)

    # Gate rows are separate. Read only the fields needed for current waits.
    bound = stage_limit(operations)
    elapsed, failures, gates = {}, {}, {}
    pending = set()
    stages = ("start", "work", "review", "test", "lead", "verify", "build", "owner", "decide", "land", "command")
    for i, row in enumerate(db.execute("SELECT task,ordinal,slot,kind,state,started,ended "
                                       "FROM stage_run ORDER BY rowid LIMIT ?", (bound + 1,))):
        require(i < bound, "size_limit")
        task, attempt, slot, kind, state, started, ended = row
        number(task, 64, 0)
        number(attempt, 32, 0)
        number(slot, slots, 0)
        if slot and kind != "start":
            duration = (now if ended is None else ended) - started
            elapsed[slot] = elapsed.get(slot, 0) + max(0, duration)
        if state in ("missing", "unknown", "reserved"):
            require(slot and slot not in pending)
            pending.add(slot)
            add("missing" if state == "missing" else "pending", slot=slot, task=task)
        if state in ("failed", "blocked", "refused", "invalid") and kind in stages:
            failures[task, attempt] = dict(stage=kind, outcome=state)
        if state == "gate":
            require(kind in ("owner", "decide", "build", "land", "command"))
            gates[task, attempt] = kind
    require(len(data.get("budgets", {})) <= slots)
    for key, limit in data.get("budgets", {}).items():
        slot = number(int(key), slots)
        minutes = number(limit["minutes"], 1440)
        if elapsed.get(slot, 0) >= 60 * minutes:
            add("budget", slot=slot, minutes=minutes, noticeRequested="notice" in limit)

    drafts, active, gate = {}, False, data["gate"]
    for n, task in tasks.items():
        phase = number(task["phase"], len(phases))
        attempt = number(task["ordinal"], 10)
        fields = dict(task=n, phase=phase, attempt=attempt, author=number(task["owner"], slots))
        state = task["state"]
        if not phases[phase-1]["released"]:
            drafts[phase] = drafts.get(phase, 0) + 1
        active |= state != "accepted"
        if task.get("renew_baseline"):
            require(state == "queued" and not task["index"])
            add("files", **fields)
        elif state == "held":
            if n not in delegated:
                kind = "phase_build" if task.get("pipeline") == FREE_BUILD else "held"
                add(kind, **fields, **failures.get((n, attempt), {}))
        elif state == "parked":
            kind = task["park"]["kind"]
            if kind == "owner":
                require(version >= 1100 and phases[phase-1]["released"])
                add("question", **fields)
            else:
                require(kind in ("time", "external", "task"))
                add("parked", **fields, condition=kind)
        elif state == "gate":
            require((gate["task"], gate["ordinal"]) == (n, attempt)
                    and gates.pop((n, attempt)) == gate["kind"])
            add("command_check" if gate["kind"] == "command" else gate["kind"], **fields)
            gate = None
        else:
            require(state in ("queued", "starting", "running", "accepted"))
    require(gate is None and not gates)
    for i, phase in enumerate(phases, 1):
        require(type(phase["released"]) is bool and type(phase.get("free", False)) is bool)
        if not phase["released"] and phase.get("free"):
            drafts.setdefault(i, 0)
    # Submitted Standard drafts are already approved. The scheduler removes
    # their pins on edits, suspension and any change of the agreed policy.
    for submitted in data.get("standard_auto", {}).get("drafts", {}):
        drafts.pop(int(submitted), None)
    if drafts:
        pin = _draft_sha(version, data, tasks)
        # Reuse the trusted guest's initial draft guard. An actual approval
        # still needs the exact current page offer after review.
        project = SimpleNamespace(db=db, meta=data, tasks=tasks, pending=pending)
        if team["status"] == "active" and team["remaining"] and initial_plan(project):
            add("plan", phases=len(phases), tasks=len(tasks), draftSha256=pin)
        for i in sorted(drafts):
            mode = "free" if phases[i-1].get("free") else "standard"
            add("draft", phase=i, tasks=drafts[i], mode=mode, draftSha256=pin)
    if (active or any(p.get("free") and not p.get("closed") for p in phases)) and (
            not team["remaining"] or data["effects"] >= operations):
        add("exhausted")


def inspect(root, team, now, add):
    require(root.resolve(strict=True) == root, "unsafe_storage")
    stamp(root.parent, folder=True)
    directory = stamp(root, folder=True)
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        # Share the existing coordinator lease briefly. Never wait for a busy worker.
        fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        require(os.path.samestat(os.fstat(fd), root.lstat()), "changed")
        with snapshot(root / "operator.db", operator=True) as db:
            install = one(db, "SELECT * FROM installation")
            saved = one(db, "SELECT * FROM whitewh_control")
            generation, program = install["generation"], install["program"]
            require(str(uuid.UUID(generation)) == generation == saved["generation"], "wrong_generation")
            require(control.recognized(program) and control.digest(program) == install["digest"], "unknown_program")
            history = control.source_pin(program)
            operations = control.operation_limit(program)
            host = SimpleNamespace(root=root, generation=generation, db=db)
            require(re.fullmatch("[a-f0-9]{64}", saved["scope_sha"]) and saved["binding"] == control.binding(
                host, saved["cli"], saved["cli_sha"], saved["scope_sha"]), "wrong_binding")
            envelope, pairs = json.loads(install["targets"], object_pairs_hook=control.unique)
            targets = [key for key, _ in pairs]
            require(envelope in control.session_host.SESSION_ENVELOPES and len(targets) == len(set(targets))
                    == int(re.search(rb'"targets":"([0-9]+)"', program[:256])[1]), "different_roster")
            state = install["state"]
            require(state in ("active", "closing", "enrolling", "expired", "revoked"))
            if state == "active" and install["expires"] <= now:
                state = "expired"
            team.update(status=state, generation=generation, programSha256=install["digest"],
                        scopeSha256=saved["scope_sha"], remaining=number(install["budget"], operations, 0))
            if state != "active":
                add("inactive")
            tables = {r[0] for r in db.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
            for name, kind in (("notifications", "notification"), ("view_tickets", "command")):
                if name in tables and db.execute(f"SELECT 1 FROM {name} WHERE activation=? "
                                                 "AND status='unknown' LIMIT 1", (generation,)).fetchone():
                    add(kind)
            if db.execute("SELECT 1 FROM effects WHERE state IN ('unknown','declining') "
                          "OR delivery='unknown' LIMIT 1").fetchone():
                add("delivery")
            if "whitewh_land" in tables and db.execute(
                    "SELECT 1 FROM whitewh_land WHERE state='unknown' LIMIT 1").fetchone():
                add("git_unknown")
            if "whitewh_switch" in tables and db.execute(
                    "SELECT 1 FROM whitewh_switch WHERE confirmed IS NULL LIMIT 1").fetchone():
                add("git_unknown")
            data = root / "data"
            if "release_state" in tables:
                row = db.execute("SELECT directory,candidate_id FROM release_state LIMIT 1").fetchone()
                if row:
                    require(row[1] is None, "pending_update")
                    if row[0]:
                        data = root / ("data-" + str(uuid.UUID(row[0])))
            path = data / "checkpoint"
            marker = data / "checkpoint.initialized"
            if os.path.lexists(data):
                stamp(data, folder=True)
            if not os.path.lexists(path) and not os.path.lexists(marker):
                require(not db.execute("SELECT 1 FROM effects LIMIT 1").fetchone()
                        and not db.execute("SELECT 1 FROM control WHERE action!='install' LIMIT 1").fetchone(),
                        "missing_checkpoint")
            else:
                stamp(marker, private=False)
                with snapshot(path) as store:
                    checkpoint(store, team, targets, history, now, add, operations=operations)
        require(stamp(root, folder=True) == directory, "changed")
    finally:
        os.close(fd)


def report(operators, *, limit=12, offset=0, expect=None):
    """Return one digest-bound page without invoking the operator or the provider."""
    number(limit, 40)
    number(offset, 10000, 0)
    require(1 <= len(operators) <= 16, "operator_count")
    roots, names, teams, queues = set(), set(), [], []
    now = int(time.time())
    for name, path in operators:
        root = Path(path)
        require(re.fullmatch("[A-Za-z][A-Za-z0-9_-]{0,31}", name) and name not in names and root not in roots
                and root.is_absolute() and ".." not in root.parts and str(root) == str(path), "invalid_operator")
        roots.add(root)
        names.add(name)
        team = dict(name=name, pathSha256=digest(str(root)))
        queue = []

        def add(kind, **fields):
            queue.append(dict(team=name, kind=kind, **fields, action=ACTIONS[kind]))

        try:
            inspect(root, team, now, add)
            require(len(queue) <= 200, "size_limit")
        except (OSError, sqlite3.Error, TypeError, ValueError, KeyError, IndexError, AttributeError,
                RuntimeError, OverflowError) as error:
            reason = str(error) if isinstance(error, Invalid) else (
                "busy" if isinstance(error, BlockingIOError) else "unreadable")
            team = dict(name=name, pathSha256=digest(str(root)), status="unavailable", reason=reason)
            queue.clear()
            add("unavailable")
        team["items"] = len(queue)
        teams.append(team)
        queues.append(sorted(queue, key=lambda row: list(ACTIONS).index(row["kind"])))
    # Surface one decision from each team before filling a page from a large queue.
    rows = [row for group in zip_longest(*queues) for row in group if row]
    key = digest([teams, rows])
    require((offset == 0 and expect is None) or expect == key, "changed_queue")
    require(offset == 0 or offset < len(rows), "invalid_offset")
    end = offset + limit
    return dict(teams=teams, rows=rows[offset:end], total=len(rows), offset=offset,
                nextOffset=end if end < len(rows) else None, queueSha256=key)


def check_tools(result, operators, name, recipe, expected):
    """Annotate one visible Build. Advisory data never changes a decision digest."""
    matches = [row for row in result["rows"] if row["team"] == name and row["kind"] == "build"]
    require(len(matches) == 1, "build_not_on_page")
    item = matches[0]
    team = next(t for t in result["teams"] if t["name"] == name)
    require(team["status"] == "active", "inactive_operator")
    if __package__:
        from . import tools
    else:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        try:
            import tools
        finally:
            sys.path.pop(0)
    try:
        check = tools.current_gate(Path(dict(operators)[name]), item["task"], item["attempt"],
                                   Path(recipe), expected, generation=team["generation"], revision=team["revision"])
    except tools.ReviewError as error:
        raise Invalid("check_build_and_recipe") from error
    # Only the local tool check's fixed dependencies and advice are public.
    # In particular the private recipe identity, file names and commands stay out.
    return dict(team=name, task=item["task"], attempt=item["attempt"], recipeSha256=expected,
                status=check["status"], stepCount=check["stepCount"], issues=check["issues"])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--operator", action="append", required=True, metavar="NAME=/absolute/folder")
    parser.add_argument("--tools", nargs=3, metavar=("NAME", "RECIPE", "SHA256"),
                        help="Check all local prerequisites for one Build on this page")
    parser.add_argument("--limit", type=int, default=12)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--expect")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        operators = [item.partition("=")[::2] for item in args.operator]
        result = report(operators, limit=args.limit, offset=args.offset, expect=args.expect)
        if args.tools:
            result["toolCheck"] = check_tools(result, operators, *args.tools)
    except Invalid as error:
        print(json.dumps(dict(error=str(error))), file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(result, sort_keys=True))
    else:
        for t in result["teams"]:
            identity = t.get("scopeSha256", t["pathSha256"])[:12]
            print(t["name"], identity, t["status"], t.get("reason", ""), f"({t['items']})")
        for row in result["rows"]:
            fields = " ".join(f"{k}={v}" for k, v in row.items() if k not in ("team", "kind", "action"))
            print(row["team"], row["kind"], fields, row["action"])
        if check := result.get("toolCheck"):
            print(check["team"], "Local prerequisites", check["status"], check["recipeSha256"])
            for issue in check["issues"]:
                print(issue["name"], issue["status"], "steps", *issue["steps"], issue["offer"])
        print("Queue SHA-256", result["queueSha256"])
        if result["nextOffset"] is not None:
            print("Next page", "--offset", result["nextOffset"], "--expect", result["queueSha256"])
    return int(any(t["status"] == "unavailable" for t in result["teams"])
               or result.get("toolCheck", {}).get("status") == "blocked")


if __name__ == "__main__":
    raise SystemExit(main())
