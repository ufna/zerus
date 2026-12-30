"""Relay. Thirty jobs, two implementation lanes and a mid-plan build gate."""

import json
import re
import sqlite3
from contextlib import closing, contextmanager

API = {"view": 1, "command": 1, "outcome": 1, "migrate": 1}
ROLES = ("lead", "worker-a", "worker-b", "reviewer")
COUNT = 30
BUILD = 15
PAGE = 10

# Lifecycle of an effect
# prepared = full intent committed, ready for a receipt check
# issued = reserved for dispatch, only receipt checks allowed from here
# active = delivery confirmed, waiting for the worker's explicit result
# done, cancelled and refused = terminal receipts kept across upgrades
_SCHEMA = (
    "CREATE TABLE plan(revision INTEGER, page INTEGER, poll_after INTEGER, problem TEXT)",
    "INSERT INTO plan VALUES(1, 0, 0, NULL)",
    "CREATE TABLE team(role TEXT PRIMARY KEY, target TEXT, session TEXT UNIQUE)",
    "CREATE TABLE jobs(n INTEGER PRIMARY KEY, phase TEXT, dep INTEGER, revised INTEGER)",
    """CREATE TABLE effects(
         seq INTEGER PRIMARY KEY, role TEXT, job INTEGER, phase TEXT,
         body TEXT, state TEXT, result INTEGER)""",
    """CREATE UNIQUE INDEX one_per_role ON effects(role)
       WHERE state IN ('prepared', 'issued', 'active')""",
    "CREATE TABLE commands(request TEXT PRIMARY KEY, body TEXT, status TEXT)",
    "PRAGMA user_version=1",
)


def _initial_dep(n):
    if n in (1, BUILD, COUNT):
        return None
    root = 1 if n < BUILD else BUILD
    return max(root, n - 2)


@contextmanager
def _database(path):
    marker = path.with_name(path.name + ".initialized")
    initialized = marker.is_file()
    if initialized and not path.is_file():
        raise ValueError("Missing provider database")
    db = sqlite3.connect(path, timeout=1)
    db.row_factory = sqlite3.Row
    try:
        with db:
            db.execute("BEGIN IMMEDIATE")
            version = db.execute("PRAGMA user_version").fetchone()[0]
            if version == 0:
                if initialized:
                    raise ValueError("Missing provider schema")
                for sql in _SCHEMA:
                    db.execute(sql)
                db.executemany("INSERT INTO team(role) VALUES(?)", ((r,) for r in ROLES))
                db.executemany(
                    "INSERT INTO jobs VALUES(?, ?, ?, 0)",
                    ((n, "plan" if n == 1 else "pending", _initial_dep(n))
                     for n in range(1, COUNT + 1)),
                )
            elif version not in (1, 2):
                raise ValueError("Unsupported Relay schema")
            if not initialized:
                db.commit()
                marker.touch(exist_ok=False)
                db.execute("BEGIN IMMEDIATE")
            yield db
    finally:
        db.close()


def _touch(db):
    db.execute("UPDATE plan SET revision = revision + 1")


def _block(db, problem):
    db.execute("UPDATE plan SET problem = ?", (problem,))
    _touch(db)


def _plan(db):
    return db.execute("SELECT * FROM plan").fetchone()


def _jobs(db):
    return db.execute("SELECT * FROM jobs ORDER BY n").fetchall()


def _after(job):
    # The joins cover every earlier job in their lane group, even after edits.
    n = job["n"]
    if n in (BUILD, COUNT):
        return range(1 if n == BUILD else BUILD, n)
    return (job["dep"],) if job["dep"] else ()


def _role(n, phase):
    if phase in ("plan", "build"):
        return "lead"
    if phase == "review":
        return "reviewer"
    return "worker-a" if n % 2 else "worker-b"


def _choose(db):
    team = {r["role"]: r for r in db.execute("SELECT * FROM team")}
    busy = {r[0] for r in db.execute(
        "SELECT role FROM effects WHERE state IN ('active', 'prepared')"
    )}
    for name in ROLES:
        if name not in busy and not team[name]["session"]:
            return team[name], None, "start"
    jobs = _jobs(db)
    for job in jobs:
        n, phase = job["n"], job["phase"]
        if phase == "done":
            continue
        if any(jobs[k - 1]["phase"] != "done" for k in _after(job)):
            continue
        if phase == "pending":
            phase = "implement"
        name = _role(n, phase)
        if name not in busy:
            return team[name], n, phase
    return None


def _assignment(db, n, phase):
    """Return the worker instruction, expected integer and scheduler decision."""
    if phase == "plan":
        return f"Count the integers from 1 through {COUNT} inclusive.", COUNT, 1
    if phase == "build":
        total = sum(k * k for k in range(1, COUNT + 1))
        return (f"Compute the sum of the squares of all integers from 1 through {COUNT} "
                "inclusive.", total, 1)
    if phase == "implement":
        # Deliberately submit one incorrect square for independent review.
        if n == 20 and not db.execute("SELECT revised FROM jobs WHERE n = ?", (n,)).fetchone()[0]:
            return f"Compute {n} squared plus 1.", n * n + 1, 1
        return f"Compute {n} squared.", n * n, 1
    candidate = db.execute(
        """SELECT result FROM effects WHERE job = ? AND phase = 'implement' AND state = 'done'
           ORDER BY seq DESC LIMIT 1""", (n,)
    ).fetchone()[0]
    decision = 1 if candidate == n * n else 2
    return (f"Check whether {candidate} equals {n} squared. Return 1 if equal or 2 if unequal.",
            decision, decision)


def _prepare(db, choice, native):
    member, n, phase = choice
    role = member["role"]
    seq = db.execute("SELECT coalesce(max(seq), 0) + 1 FROM effects").fetchone()[0]
    rid = ("relay.native." if native else "relay.") + str(seq)
    if phase == "start":
        body = {"op": "start", "id": rid, "target": member["target"]}
    else:
        attempt = db.execute(
            "SELECT count(*) + 1 FROM effects WHERE job = ? AND phase = ?", (n, phase)
        ).fetchone()[0]
        if native:
            task, _, _ = _assignment(db, n, phase)
            text = (f"Relay job {n}, {phase} attempt {attempt} as {role}. This request only. "
                    f"{task} Return one integer. Use mental arithmetic. Do not inspect or edit files.")
        else:
            text = "Relay job=%02d phase=%s role=%s attempt=%d" % (n, phase, role, attempt)
        body = {"op": "send", "id": rid, "session": member["session"], "text": text}
        db.execute("UPDATE jobs SET phase = ? WHERE n = ?", (phase, n))
    db.execute(
        "INSERT INTO effects VALUES(?, ?, ?, ?, ?, 'prepared', NULL)",
        (seq, role, n, phase, json.dumps(body)),
    )
    _touch(db)
    db.commit()  # A crash during either port call must leave a recoverable intent.
    return db.execute("SELECT * FROM effects WHERE seq = ?", (seq,)).fetchone()


def _advance(db, effect, result):
    n, phase = effect["job"], effect["phase"]
    if result == 1:
        next_phase = {
            "plan": "implement",
            "implement": "review",
            "review": "build" if n == BUILD else "done",
            "build": "done",
        }[phase]
    elif result == 2 and db.execute(
        "UPDATE jobs SET revised = 1 WHERE n = ? AND revised = 0", (n,)
    ).rowcount:
        next_phase = "plan" if phase == "plan" else "implement"
    else:
        _block(db, "Job %02d needs attention after result %s" % (n, result))
        return
    db.execute("UPDATE jobs SET phase = ? WHERE n = ?", (next_phase, n))


def _record(db, effect, reply, native):
    status = reply.get("status")
    role = effect["role"]
    result = None
    if status == "refused":
        state = "refused"
        _block(db, "Request refused for " + role)
    elif status != "confirmed":
        return
    elif effect["phase"] == "start":
        db.execute("UPDATE team SET session = ? WHERE role = ?", (reply["session"], role))
        state = "done"
    elif reply.get("cancelled") is True:
        # Keep the job in this phase. A fresh start and send each get a new ID.
        db.execute("UPDATE team SET session = NULL WHERE role = ?", (role,))
        state = "cancelled"
    elif reply.get("result") is not None:
        state = "done"
        value = reply["result"]
        if type(value) is not int or not 0 <= value <= 0xffffffff:
            _block(db, "Invalid integer result for " + role)
        elif native:
            result = value
            _, expected, decision = _assignment(db, effect["job"], effect["phase"])
            if result != expected:
                _block(db, f"Job {effect['job']:02d} {effect['phase']} returned {result}, expected {expected}")
            else:
                _advance(db, effect, decision)
        else:
            result = value
            _advance(db, effect, result)
    else:
        state = "active"
    if state != effect["state"]:
        db.execute("UPDATE effects SET state = ?, result = ? WHERE seq = ?",
                   (state, result, effect["seq"]))
        _touch(db)


def _resolve(db, call, effect, native):
    body = json.loads(effect["body"])
    reply = call({"op": "receipt", "request": body})
    if reply.get("status") == "absent":
        if effect["state"] != "prepared":
            _block(db, "Missing receipt after dispatch reservation")
            return
        db.execute("UPDATE effects SET state = 'issued' WHERE seq = ?", (effect["seq"],))
        db.commit()  # A lost return must never make this request eligible for another send.
        reply = call(body)
    _record(db, effect, reply, native)


def _report(db):
    jobs = _jobs(db)
    done = sum(j["phase"] == "done" for j in jobs)
    problem = _plan(db)["problem"]
    report = {"done": done, "total": COUNT, "status": "running"}
    if problem:
        report.update(status="blocked", reason=problem)
    elif done == COUNT:
        report.update(status="complete")
    elif jobs[BUILD - 1]["phase"] == "build":
        report.update(status="waiting", waiting="build")
    return report


def step(path, call):
    """Run the offline simulator with its fixed response codes."""
    return _step(path, call, native=False)


def native_step(path, call):
    """Ask ordinary workers for integers and check the answers here."""
    return _step(path, call, native=True)


def _step(path, call, native):
    with _database(path) as db:
        first = db.execute("SELECT body FROM effects WHERE seq = 1").fetchone()
        if first and json.loads(first[0])["id"].startswith("relay.native.") != native:
            raise ValueError("Relay needs separate simulator and native checkpoints")
        if _plan(db)["problem"]:
            return _report(db)
        prepared = db.execute("SELECT * FROM effects WHERE state IN ('prepared', 'issued')").fetchone()
        if prepared:
            _resolve(db, call, prepared, native)
            return _report(db)

        if not db.execute("SELECT target FROM team LIMIT 1").fetchone()[0]:
            targets = list(dict.fromkeys(call({"op": "targets"})["targets"]))
            if len(targets) < 2:
                return {"status": "waiting", "waiting": "targets", "done": 0, "total": COUNT}
            db.executemany("UPDATE team SET target = ? WHERE role = ?",
                           ((targets[i // 2], name) for i, name in enumerate(ROLES)))
            _touch(db)

        # Poll round-robin, reserving two of four calls for a receipt and an effect.
        # Enrollment occurs only before the very first intent, with no active sends.
        active = db.execute(
            """SELECT * FROM effects WHERE state = 'active'
               ORDER BY (seq <= ?), seq LIMIT 2""", (_plan(db)["poll_after"],)
        ).fetchall()
        for effect in active:
            _resolve(db, call, effect, native)
            db.execute("UPDATE plan SET poll_after = ?", (effect["seq"],))
            if _plan(db)["problem"]:
                return _report(db)
        choice = _choose(db)
        if choice:
            _resolve(db, call, _prepare(db, choice, native), native)
        return _report(db)


def _state_text(report):
    if report["status"] == "waiting":
        return "Waiting for build"
    return report.get("reason", report["status"].capitalize())


def _view(db, event):
    plan = _plan(db)
    report = _report(db)
    rows = [{"label": "Progress", "value": "%d/%d complete" % (report["done"], COUNT)}]
    actions = []
    doc = {"revision": plan["revision"], "title": "Relay", "rows": rows, "actions": actions}
    if event["surface"] == "tab":
        doc["title"] = "Relay selection"
        rows.append({"label": "Selection", "value": event["selection"]})
        rows.append({"label": "Workflow", "value": _state_text(report)})
        return doc

    page = plan["page"]
    first = page * PAGE + 1
    last = first + PAGE - 1
    rows.append({"label": "Page %d of %d" % (page + 1, COUNT // PAGE),
                 "value": _state_text(report)})
    graph = []
    editable = False
    for job in _jobs(db)[first - 1:last]:
        n, phase = job["n"], job["phase"]
        label = "Job %02d" % n
        value = phase.capitalize()
        if phase not in ("pending", "done"):
            value += " by " + _role(n, phase)
        if job["revised"]:
            value += ", revised"
        if n in (BUILD, COUNT):
            value += ", after jobs %02d to %02d" % (min(_after(job)), n - 1)
        elif job["dep"]:
            value += ", after %02d" % job["dep"]
            if phase == "pending":
                editable = True
        rows.append({"label": label, "value": value})
        graph.append({"id": "j%02d" % n, "label": label + " " + phase,
                      "after": ["j%02d" % k for k in _after(job) if first <= k <= last]})
    doc["graph"] = graph
    if page:
        actions.append({"id": "previous", "label": "Previous"})
    if last < COUNT:
        actions.append({"id": "next", "label": "Next"})
    if editable and not plan["problem"]:
        actions.append({"id": "edit", "label": "Edit dependency",
                        "input": "Pending job and earlier job, for example 08 03"})
    return doc


def view(path, event):
    with _database(path) as db:
        return _view(db, event)


def _apply(db, event):
    plan = _plan(db)
    if event["revision"] != plan["revision"]:
        return "stale"
    if event["surface"] != "page" or "selection" not in event or event["selection"] is not None:
        return "refused"
    action = event["id"]
    if action not in {a["id"] for a in _view(db, event)["actions"]}:
        return "refused"
    if action == "edit":
        value = event.get("value", "")
        if not isinstance(value, str) or not re.fullmatch(r"[0-9]{1,2} [0-9]{1,2}", value):
            return "refused"
        n, dep = map(int, value.split())
        root = 1 if n <= BUILD else BUILD
        if (n - 1) // PAGE != plan["page"] or not root <= dep < n:
            return "refused"
        changed = db.execute(
            """UPDATE jobs SET dep = ? WHERE n = ? AND phase = 'pending'
               AND dep IS NOT NULL AND dep != ?""", (dep, n, dep)
        ).rowcount
        if not changed:
            return "refused"
    elif "value" in event:
        return "refused"
    else:
        db.execute("UPDATE plan SET page = page + ?", (1 if action == "next" else -1,))
    _touch(db)
    return "applied"


def command(path, event):
    key = event["request"]
    body = json.dumps(event, sort_keys=True)
    with _database(path) as db:
        row = db.execute("SELECT * FROM commands WHERE request = ?", (key,)).fetchone()
        if row:
            return {"status": row["status"] if row["body"] == body else "refused"}
        status = _apply(db, event)
        db.execute("INSERT INTO commands VALUES(?, ?, ?)", (key, body, status))
        return {"status": status}


def outcome(path, event):
    # Opening an empty database here could turn lost evidence into a refusal.
    if not path.is_file():
        return {"status": "unknown"}
    uri = path.absolute().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True, timeout=1)) as db:
        row = db.execute("SELECT status FROM commands WHERE request = ?",
                         (event["request"],)).fetchone()
        return {"status": row[0] if row else "absent"}


def migrate(path, event):
    old, new = event["from"], event["to"]
    with _database(path) as db:
        if db.execute("PRAGMA user_version").fetchone()[0] != old:
            raise ValueError("Unexpected source schema")
        if (old, new) == (1, 2):
            db.execute("CREATE INDEX attempt_count ON effects(job, phase)")
            db.execute("PRAGMA user_version=2")
        elif (old, new) == (2, 1):
            db.execute("DROP INDEX attempt_count")
            db.execute("PRAGMA user_version=1")
        else:
            raise ValueError("Unsupported migration")
        _touch(db)
        return {"schema": new}
