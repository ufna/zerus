"""Offline, bounded reader of the WhiteWh Teams SQLite store. Never run fork code."""

from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import tempfile

MAX_DB = 1 << 30
MAX_ROW = 8 << 20
MAX_READ = 32 << 20
TASKS, PHASES, STEPS = 512, 128, 4096
TEAM = "draft planning running paused stopped done archived"
PHASE = "draft approved discarded rejected awaiting_acceptance done"
TASK = "draft pending assigned in_progress submitted in_review in_test accepted rejected cancelled"
ATTEMPT = "delivering delivered unconfirmed refused revoked reported rejected parked"
STAGE = "waiting delivered passed returned skipped revoked"
SENTINEL = "stored in team_tasks (Zerus team store layout {}): this hgs is too old to read this team"


def check(ok, reason="Invalid WhiteWh snapshot"):
    if not ok:
        raise ValueError(reason)


def number(n, minimum=1):
    check(type(n) is int and minimum <= n <= 0xffffffff)
    return n


def text(s, limit=256, empty=False):
    check(type(s) is str and (s.strip() or empty) and len(s) <= limit and
          all(c.isprintable() or c in "\n\t\r" for c in s), "Invalid history text")
    return s


def items(value, limit):
    check(type(value) is list and len(value) <= limit and all(type(i) is dict for i in value),
          "Malformed or oversized history")
    return value


def unique(pairs):
    result = dict(pairs)
    check(len(result) == len(pairs), "Duplicate JSON field")
    return result


def parse(raw):
    """Rust's JSON reader cannot have emitted non-finite numeric literals."""
    def reject(_):
        raise ValueError("Invalid history number")

    return json.loads(raw, object_pairs_hook=unique, parse_constant=reject)


def exact(value, keys):
    check(type(value) is dict and value.keys() == set(keys.split()))


def validate(data):
    """Only these fields may cross into a generated installation."""
    exact(data, "source layout team revision name status phases tasks")
    check(re.fullmatch("[0-9a-f]{64}", data["source"]))
    check(number(data["layout"]) <= 3 and data["status"] in TEAM.split())
    text(data["team"])
    text(data["name"])
    check(type(data["revision"]) is int and 0 <= data["revision"] <= 2**63 - 1)
    phases = set()
    for phase in items(data["phases"], PHASES):
        exact(phase, "n title state barrier")
        key = number(phase["n"])
        check(key not in phases and phase["state"] in PHASE.split() and type(phase["barrier"]) is bool)
        text(phase["title"], 1024, True)
        phases.add(key)
    tasks = {}
    seen = set()
    total = 0
    for task in items(data["tasks"], TASKS):
        exact(task, "id phase title status pipeline locked deps attempts stages")
        key = number(task["id"])
        check(key not in tasks and task["status"] in TASK.split() and type(task["locked"]) is bool)
        # The approved initial plan predates the first explicit phase.
        check(number(task["phase"]) in phases | {1}, "Missing phase")
        text(task["title"], 4096)
        text(task["pipeline"], 256, True)
        edges = set()
        for dep in items(task["deps"], TASKS):
            exact(dep, "task kind")
            no = number(dep["task"])
            check(no != key and no not in edges and dep["kind"] in ("hard", "soft"))
            edges.add(no)
        tasks[key] = edges
        for seq, states in (("attempts", ATTEMPT), ("stages", STAGE)):
            for event in items(task[seq], STEPS):
                total += 1
                check(total <= STEPS and event["state"] in states.split())
                identity = (seq, text(event["id"]))
                check(identity not in seen, "Duplicate history identity")
                seen.add(identity)
                if seq == "attempts":
                    exact(event, "id n state")
                    number(event["n"])
                else:
                    exact(event, "id stage kind round attempt state")
                    number(event["stage"], 0)
                    number(event["round"], 0)
                    number(event["attempt"], 0)
                    text(event["kind"])
    check(all(edges <= tasks.keys() for edges in tasks.values()), "Missing dependency")
    while tasks:
        ready = {key for key, edges in tasks.items() if not edges.intersection(tasks)}
        check(ready, "Cyclic dependency")
        for key in ready:
            del tasks[key]


def project(task):
    run = task.get("pipeline_run")
    check(run is None or type(run) is dict)
    # Treat a richer task (including future fields) as history only. An
    # explicit empty needs list still overrides the upstream requirements.
    simple = {"id", "phase", "title", "kind", "status", "deps", "attempts", "pipeline"}
    empty = {"description", "criteria", "output", "control", "kept_cancelled", "requires",
             "severity", "assignee", "pinned", "fresh_retry", "estimate_source", "phase_build",
             "build_merge_ranges", "decision_reason", "history", "reopen_note", "models", "role", "prepare"}
    locked = task.get("kind", "task") != "task" or any(
        name not in simple and value is not None and (name not in empty or value)
        for name, value in task.items())
    # Unmapped conditions, deliverables and work assignments are never silently lost
    # when turning an old title into a new draft.
    return dict(id=task["id"], phase=task.get("phase", 1), title=task["title"], status=task["status"],
                pipeline=task.get("pipeline", ""), locked=bool(locked),
                deps=[dict(task=d["task"], kind=d.get("kind", "hard")) for d in items(task.get("deps", []), TASKS)],
                attempts=[dict(n=a["n"], id=a["id"], state=a["state"])
                          for a in items(task.get("attempts", []), STEPS)],
                stages=[{k: s[k] for k in ("id", "stage", "kind", "round", "attempt", "state")}
                        for s in items((run or {}).get("runs", []), STEPS)])


def decode(db, team, digest):
    left = MAX_READ

    def obj(value):
        nonlocal left
        check(type(value) is str)
        size = len(value.encode())
        left -= size
        check(size <= MAX_ROW and left >= 0, "Snapshot exceeds read limit")
        record = parse(value)
        check(type(record) is dict)
        return record

    def table(name):
        row = db.execute("SELECT type,sql FROM sqlite_schema WHERE name=?", (name,)).fetchone()
        if row:
            check(row[0] == "table" and re.match(r"CREATE\s+TABLE\b", row[1], re.I), "Unexpected table")
        return row is not None

    def rows(name, columns, order, bound):
        if table(name):
            # Rows are keyed by identity, not display order. Bound the
            # selected records before SQLite can sort the payload column.
            count, peak, total = db.execute(
                f"SELECT count(*), coalesce(max(size),0), coalesce(sum(size),0) FROM "
                f"(SELECT length(CAST(payload AS BLOB)) AS size FROM {name} WHERE team=? LIMIT ?)",
                (team, bound + 1)).fetchone()
            check(count <= bound and peak <= MAX_ROW and total <= left, "Snapshot exceeds read limit")
            query = f"SELECT {columns} FROM {name} WHERE team=? ORDER BY {order} LIMIT ?"
            for index, row in enumerate(db.execute(query, (team, bound + 1))):
                check(index < bound, "Too many rows")
                yield row

    check(table("teams"), "Missing team store")
    layout_column = any(r[1] == "layout" for r in db.execute("PRAGMA table_info(teams)"))
    column = "coalesce(layout,1)" if layout_column else "1"
    result = db.execute(f"SELECT revision,status,{column},CASE WHEN length(CAST(payload AS BLOB))<=? "
                        "THEN payload END FROM teams WHERE id=? LIMIT 2", (MAX_ROW, team))
    row = result.fetchone()
    check(row is not None and result.fetchone() is None, "Select a unique team ID")
    revision, status, layout, raw = row
    del result
    head = obj(raw)
    check(head["id"] == team and head["status"] == status and type(revision) is int)
    check(number(layout) <= 3, "Unsupported store layout")
    if layout == 1:
        check(head["revision"] == revision)
        live = items(head.get("tasks", []), TASKS)
    else:
        check(head.get("revision", 0) == 0 and head["tasks"] in {
            SENTINEL.format(k) for k in range(2, layout + 1)}, "Mismatched layout sentinel")
        check(table("team_tasks") and table("team_attempts"))
        live, by_id = [], {}
        for no, order, rev, value in rows("team_tasks", "task,ord,rev,payload", "ord", TASKS):
            task = obj(value)
            check(order == len(live) and no == task["id"] and 0 <= rev <= revision and
                  no not in by_id and not task.get("attempts"))
            task["attempts"] = []
            live.append(task)
            by_id[no] = task
        for no, order, key, rev, value in rows("team_attempts", "task,ord,attempt,rev,payload",
                                                "task,ord", STEPS):
            attempt = obj(value)
            check(no in by_id and attempt["id"] == key and 0 <= rev <= revision and
                  order == len(by_id[no]["attempts"]), "Inconsistent attempt row")
            by_id[no]["attempts"].append(attempt)

    def combine(active, key, records):
        index = {x[key]: x for x in active}
        check(len(index) == len(active))
        archived = set()
        for record in records:
            no = record[key]
            check(no not in archived and (no not in index or index[no].get("archived")))
            if no in index:
                check(record.get("status", record.get("state")) ==
                      index[no].get("status", index[no].get("state")))
            index[no] = record
            archived.add(no)
        check(all(not x.get("archived") for x in index.values()), "Missing archive row")
        return index.values()

    def archive():
        for no, phase, state, value in rows("team_task_archive", "task,phase,status,payload", "task", TASKS):
            task = obj(value)
            check(no == task["id"] and phase == task["phase"] and state == task["status"])
            yield task

    def old_phases():
        for no, value in rows("team_phase_archive", "phase,payload", "phase", PHASES):
            phase = obj(value)
            check(no == phase["n"])
            yield phase

    archived_phases, archived_tasks = list(old_phases()), list(archive())
    totals = head.get("archive_totals")
    if totals is not None:
        counts = dict(phases=len(archived_phases), tasks=len(archived_tasks))
        for state in ("accepted", "rejected", "cancelled"):
            counts[state] = sum(t["status"] == state for t in archived_tasks)
        check(all(number(totals.get(k, 0), 0) == v for k, v in counts.items()), "Missing archive data")
    phases = combine(items(head.get("phases", []), PHASES), "n", archived_phases)
    tasks = combine(live, "id", archived_tasks)
    members = {}
    for task in tasks:
        members.setdefault(task.get("phase", 1), set()).add(task["id"])
    for phase in phases:
        if "tasks" in phase and not (phase["n"] == 1 and phase["tasks"] == []):
            ids = phase["tasks"]
            check(type(ids) is list and len(ids) <= TASKS and len(set(ids)) == len(ids)
                  and {number(n) for n in ids} == members.get(phase["n"], set()), "Missing phase task")
    data = dict(source=digest, layout=layout, team=team, revision=revision, name=head["name"], status=status,
                phases=[dict(n=p["n"], state="approved" if p.get("state") == "queued" else p.get("state", "draft"),
                             barrier=p.get("barrier", False),
                             title=p.get("title", "")) for p in phases], tasks=[project(t) for t in tasks])
    validate(data)
    return data


def read_snapshot(path, team, *, audit=None):
    """Open only a private copy. An optional local audit reads the same verified bytes."""
    text(team)
    path = Path(path).absolute()
    check(path == path.resolve(strict=True), "Select a regular file, without links")
    digest = hashlib.sha256()

    def identity(info):
        check(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= MAX_DB)
        for suffix in ("-wal", "-shm", "-journal"):
            check(not os.path.lexists(str(path) + suffix), "Select a closed standalone SQLite backup")
        return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns

    pin = identity(path.lstat())
    with tempfile.TemporaryDirectory() as folder:
        copy = Path(folder) / "copy.sqlite3"
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as src, \
                copy.open("xb") as dst:
            check(identity(os.fstat(src.fileno())) == pin)
            while chunk := src.read(1 << 20):
                check(dst.tell() + len(chunk) <= pin[2])
                digest.update(chunk)
                dst.write(chunk)
            check(dst.tell() == pin[2] and identity(os.fstat(src.fileno())) == identity(path.lstat()) == pin)
        try:
            with closing(sqlite3.connect(copy.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
                db.execute("PRAGMA trusted_schema=OFF")
                db.execute("PRAGMA query_only=ON")
                db.execute("PRAGMA temp_store=MEMORY")
                if hasattr(db, "setlimit"):
                    db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, MAX_ROW + 65536)
                ticks = iter(range(20000))
                db.set_progress_handler(lambda: next(ticks, None) is None, 1000)
                data = decode(db, team, digest.hexdigest())
                return data if audit is None else audit(db, data)
        except (sqlite3.Error, TypeError, AttributeError, KeyError, RecursionError, OverflowError) as error:
            raise ValueError("Unreadable or inconsistent team snapshot") from error
