"""Foundry, a small batch ledger for the session/1 author contract."""

import json
import re
import sqlite3
import uuid
from contextlib import closing, contextmanager


API = {"view": 1, "command": 1, "outcome": 1, "notify": 1, "migrate": 1, "groups": 1}
HANDLE = re.compile("[0-9a-f]{32}")
PAGE = 10
CREW = (("lead", 0), ("worker-a", 0), ("worker-b", 1), ("reviewer", 1))
LEAD_START = "start-1"
RELIEF = ("worker-c", 1)
DECISIONS = ("(request TEXT PRIMARY KEY, seq INTEGER UNIQUE NOT NULL, "
             "body TEXT NOT NULL, status TEXT NOT NULL)")


def _handle(value):
    return isinstance(value, str) and HANDLE.fullmatch(value) is not None


def _draft():
    return {
        "revision": 1, "status": "draft", "page": 0, "edited": False,
        "jobs": [{"add": i % 9 + 1, "attempts": []} for i in range(30)],
        "completed": 0, "returns": 0, "total": None, "sessions": {},
        "effects": [],
    }


@contextmanager
def _store(path):
    marker = path.with_name(path.name + ".initialized")
    initialized = marker.is_file()
    if initialized and not path.is_file():
        raise ValueError("Missing provider database")
    with closing(sqlite3.connect(path, timeout=1)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        if db.execute("PRAGMA user_version").fetchone()[0] == 0:
            if initialized:
                raise ValueError("Missing provider schema")
            db.execute("CREATE TABLE plan (state TEXT NOT NULL)")
            db.execute("INSERT INTO plan VALUES (?)", (json.dumps(_draft()),))
            db.execute("CREATE TABLE decisions " + DECISIONS)
            db.execute("PRAGMA user_version = 1")
        if not initialized:
            db.commit()
            marker.touch(exist_ok=False)
            db.execute("BEGIN IMMEDIATE")
        yield db


def _load(db):
    return json.loads(db.execute("SELECT state FROM plan").fetchone()[0])


def _read_only(path):
    uri = path.absolute().as_uri() + "?mode=ro"
    return closing(sqlite3.connect(uri, uri=True, timeout=1))


def _save(db, plan):
    plan["revision"] += 1
    db.execute("UPDATE plan SET state = ?", (json.dumps(plan),))


def migrate(path, event):
    # Version 2 groups recorded command outcomes by request in a single B-tree.
    with _store(path) as db:
        old = db.execute("PRAGMA user_version").fetchone()[0]
        new = event["to"]
        if old != event["from"] or (old, new) not in ((1, 2), (2, 1)):
            raise ValueError("Unexpected Foundry schema")
        db.execute("CREATE TABLE replacement " + DECISIONS +
                   (" WITHOUT ROWID" if new == 2 else ""))
        db.execute("INSERT INTO replacement SELECT * FROM decisions")
        db.execute("DROP TABLE decisions")
        db.execute("ALTER TABLE replacement RENAME TO decisions")
        db.execute("PRAGMA user_version = 2" if new == 2 else "PRAGMA user_version = 1")
    return {"schema": new}


def _worker(number):
    if number % 2:
        return "worker-a"
    return "worker-b" if number <= 15 else "worker-c"


def _actions(plan, event):
    actions = []
    selection = event.get("selection")
    if event["surface"] == "page" and selection is None:
        suffix = ""
        if plan["status"] == "draft":
            actions.append({"id": "edit", "label": "Change addition",
                            "input": "Job and addition, e.g. 1 7"})
            if plan["edited"]:
                actions.append({"id": "begin", "label": "Start batch"})
    elif event["surface"] == "tab" and _handle(selection):
        suffix = "." + selection
    else:
        return []
    if plan["page"] > 0:
        actions.append({"id": "prev" + suffix, "label": "Previous jobs"})
    if (plan["page"] + 1) * PAGE < len(plan["jobs"]):
        actions.append({"id": "next" + suffix, "label": "Next jobs"})
    return actions


def _job_label(job):
    if not job["attempts"]:
        return "Queued"
    last = job["attempts"][-1]
    if "vote" not in last:
        return f"Review {last['value']}"
    if last["vote"] == 0:
        return f"Returned {last['value']}"
    prefix = "Corrected" if len(job["attempts"]) > 1 else "Accepted"
    return f"{prefix} {last['value']}"


def groups(path, event):
    if not path.is_file():
        return {"groups": []}
    with _read_only(path) as db:
        sessions = _load(db)["sessions"]
    # Keep B's receipt for recovery, but give C the same place in the crew.
    relief = RELIEF[0]
    members = []
    for role, _ in CREW:
        if role == "worker-b" and relief in sessions:
            role = relief
        if role in sessions:
            members.append({"handle": sessions[role], "label": role.replace("-", " ").title(),
                            "primary": role == "lead"})
    group = {"id": "main", "label": "Foundry batch", "members": members}
    return {"groups": [group] if members else []}


def view(path, event):
    with _store(path) as db:
        plan = _load(db)
    start = plan["page"] * PAGE
    rows = [{"label": "Batch", "value": f"{plan['status']}  {plan['completed']}/30"}]
    if "reason" in plan:
        rows.append({"label": "Stopped", "value": plan["reason"]})
    elif plan["status"] == "build":
        rows.append({"label": "Build", "value": "Waiting for operator verification"})
    elif plan["effects"] and not plan["effects"][-1]["done"]:
        rows.append({"label": "Pending", "value": plan["effects"][-1]["request"]["id"]})
    graph = []
    for number, job in enumerate(plan["jobs"][start:start + PAGE], start + 1):
        label = f"Job {number}"
        value = f"{_worker(number)}  +{job['add']}  {_job_label(job)}"
        rows.append({"label": label, "value": value})
        graph.append({"id": f"job-{number}", "label": label,
                      "after": [graph[-1]["id"]] if graph else []})
    return {"title": "Foundry", "revision": plan["revision"], "rows": rows,
            "graph": graph, "actions": _actions(plan, event)}


def _change(plan, event):
    if event["revision"] != plan["revision"]:
        return "stale"
    action = event["id"]
    if action not in {a["id"] for a in _actions(plan, event)}:
        return "refused"
    if action == "edit":
        match = re.fullmatch(r"([1-9]|[12][0-9]|30) ([1-9])", event.get("value", ""))
        if not match:
            return "refused"
        number, addition = map(int, match.groups())
        job = plan["jobs"][number - 1]
        if job["add"] == addition:
            return "refused"
        job["add"] = addition
        plan["edited"] = True
    elif "value" in event:
        return "refused"
    elif action == "begin":
        plan["status"] = "active"
    else:
        plan["page"] += 1 if action.startswith("next") else -1
    return "applied"


def _verify(plan, event):
    # Only the trusted operator can attest successful verification.
    if not re.fullmatch("[0-9a-f]{32} [0-9a-f]{64}", event["value"]):
        return "refused"
    ticket, digest = event["value"].split()
    if plan["status"] != "build" or ticket != plan["ticket"]:
        return "stale"
    plan["evidence"] = digest
    plan["verification"] = event["request"]
    plan["status"] = "active"
    return "applied"


def _decide(path, event, operation):
    request = event["request"]
    body = json.dumps([operation.__name__, event], sort_keys=True)
    with _store(path) as db:
        row = db.execute("SELECT body, status FROM decisions WHERE request = ?",
                         (request,)).fetchone()
        if row:
            return {"status": row[1] if row[0] == body else "refused"}
        plan = _load(db)
        status = operation(plan, event)
        if status == "applied":
            _save(db, plan)
        seq = db.execute("SELECT coalesce(max(seq), 0) + 1 FROM decisions").fetchone()[0]
        db.execute("INSERT INTO decisions VALUES (?,?,?,?)", (request, seq, body, status))
        # All outcomes are final at commit. Keep the 256 latest and the build attestation.
        db.execute("DELETE FROM decisions WHERE seq <= ? AND request != ?",
                   (seq - 256, plan.get("verification", "")))
        return {"status": status}


def command(path, event):
    return _decide(path, event, _change)


def notify(path, event):
    return _decide(path, event, _verify)


def outcome(path, event):
    if not path.is_file():
        return {"status": "unknown"}
    with _read_only(path) as db:
        row = db.execute("SELECT status FROM decisions WHERE request = ?",
                         (event["request"],)).fetchone()
    return {"status": row[0] if row else "absent"}


def _send(plan, role, key, task):
    return {"op": "send", "id": key, "session": plan["sessions"][role],
            "text": task + " Mental math only. No file reads, edits or tools "
            "except the numeric submission instructed below."}


def _next(plan):
    crew = CREW + ((RELIEF,) if "evidence" in plan else ())
    for role, index in crew:
        if role not in plan["sessions"]:
            key = LEAD_START if role == "lead" else "start-" + role
            return {"op": "start", "id": key, "target": plan["targets"][index]}
    if plan["total"] is None:
        return _send(plan, "lead", "seed", "Lead. How many pieces in 6 trays of 4?")
    if plan["completed"] == len(plan["jobs"]):
        added = sum(job["add"] for job in plan["jobs"])
        return _send(plan, "lead", "close",
                     f"Lead. Check 24 + {added} = {plan['total']}. Return 1 if true, 0 if false.")
    number = plan["completed"] + 1
    job = plan["jobs"][number - 1]
    attempts = job["attempts"]
    expression = f"{plan['total']} + {job['add']}"
    if attempts and "vote" not in attempts[-1]:
        value = attempts[-1]["value"]
        return _send(plan, "reviewer", f"review-{number}-{len(attempts)}",
                     f"Reviewer. Job {number}. Check {expression} = {value}. "
                     "Return 1 if true, 0 if false.")
    if attempts:
        task = f"Returned for correction. Calculate only {expression}."
    elif number == 20:
        task = f"Fault exercise. Calculate {expression} + 1, including the deliberate extra one."
    else:
        task = f"Calculate {expression}."
    return _send(plan, _worker(number), f"make-{number}-{len(attempts) + 1}",
                 f"Implementer. Job {number}. {task}")


def _block(plan, reason):
    plan.update(status="blocked", reason=reason)


def _settle(plan, effect, reply):
    request = effect["request"]
    if request["op"] == "start":
        session = reply.get("session")
        if not _handle(session) or session in plan["sessions"].values():
            return _block(plan, "Expected a fresh session")
        # Older ledgers may still be waiting for the original "a" receipt.
        role = "lead" if request["id"] in (LEAD_START, "a") else request["id"][6:]
        plan["sessions"][role] = session
        effect["session"] = session
        return
    result = reply["result"]
    if type(result) is not int or not 0 <= result <= 0xffffffff:
        return _block(plan, "Invalid numeric reply")
    effect["result"] = result
    if request["id"] == "seed":
        if result != 24:
            return _block(plan, "Incorrect initial quantity")
        plan["total"] = result
    elif request["id"] == "close":
        if result != 1:
            return _block(plan, "Lead declined final count")
        plan["status"] = "done"
    else:
        job = plan["jobs"][plan["completed"]]
        attempts = job["attempts"]
        if request["id"].startswith("make-"):
            attempts.append({"value": result})
            return
        attempt = attempts[-1]
        expected = plan["total"] + job["add"]
        correct = attempt["value"] == expected
        exercise = plan["completed"] == 19 and len(attempts) == 1
        if result != int(correct) or attempt["value"] != expected + int(exercise):
            return _block(plan, "Unexpected calculation or review")
        attempt["vote"] = result
        if result == 0:
            plan["returns"] += 1
            return
        plan["total"] = attempt["value"]
        plan["completed"] += 1
        if plan["completed"] == 15:
            plan.update(status="build", ticket=uuid.uuid4().hex)


def _report(plan):
    data = {k: plan[k] for k in ("status", "revision", "completed", "total", "returns",
                                 "evidence", "reason") if k in plan}
    if plan["status"] == "build":
        data["ticket"] = plan["ticket"]
    effects = plan["effects"]
    data["effects"] = len(effects)
    data["pending"] = effects[-1]["request"]["id"] if effects and not effects[-1]["done"] else None
    return data


def native_step(path, call):
    with _store(path) as db:
        plan = _load(db)
        if plan["status"] != "active":
            return _report(plan)
        if "targets" not in plan:
            targets = call({"op": "targets"}).get("targets", [])
            if (not isinstance(targets, list) or len(targets) != 2 or not all(map(_handle, targets))
                    or targets[0] == targets[1]):
                _block(plan, "Expected two session/1 targets")
                _save(db, plan)
                return _report(plan)
            plan["targets"] = targets

        effects = plan["effects"]
        if not effects or effects[-1]["done"]:
            effects.append({"request": _next(plan), "reserved": False, "done": False})
            _save(db, plan)
            db.commit()
        effect = effects[-1]
        request = effect["request"]
        reply = call({"op": "receipt", "request": request})
        if not effect["reserved"]:
            # Consume the only submission opportunity before crossing the port.
            # Even an unknown first lookup permanently disables submission.
            effect["reserved"] = True
            _save(db, plan)
            db.commit()
            if reply["status"] == "absent":
                reply = call(request)
        if reply["status"] == "confirmed":
            if request["op"] == "start" or "result" in reply:
                _settle(plan, effect, reply)
                effect["done"] = True
                _save(db, plan)
        elif reply["status"] == "refused":
            _block(plan, "Operator refused " + request["id"] + " (" + reply["reason"] + ")")
            _save(db, plan)
        elif reply["status"] == "absent":
            _block(plan, "Missing reserved receipt for " + request["id"] + ". Reconcile with operator")
            _save(db, plan)
        elif reply["status"] != "unknown":
            _block(plan, "Unsupported session receipt")
            _save(db, plan)
        return _report(plan)
