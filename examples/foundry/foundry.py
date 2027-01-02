"""Foundry, a small batch ledger for the session/1 author contract."""

import json
import re
import sqlite3
import time
import uuid
from contextlib import closing, contextmanager


API = {"view": 1, "command": 1, "outcome": 1, "notify": 1, "migrate": 1, "groups": 1,
       "session.activity": 1, "session.events": 1}
EVENT_LABELS = {
    "start": "Session started", "send": "Message sent", "result": "Result reported",
    "refused": "Request refused", "turn_started": "Turn started", "turn_ended": "Turn ended",
    "attention": "Attention requested", "attention_cleared": "Attention cleared", "exit": "Session exited",
}
HANDLE = re.compile("[0-9a-f]{32}")
PAGE = 10
MEMBER_JOBS = 4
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


def _save(db, plan, *, advance=True):
    if advance:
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


def _roster(sessions):
    # Keep B's receipt for recovery, but give C the same place in the crew.
    for role, _ in CREW:
        if role == "worker-b" and RELIEF[0] in sessions:
            role = RELIEF[0]
        if role in sessions:
            yield role, sessions[role]


def _role_label(role):
    return role.replace("-", " ").title()


def groups(path, event):
    if not path.is_file():
        return {"groups": []}
    with _read_only(path) as db:
        sessions = _load(db)["sessions"]
    members = [{"handle": handle, "label": _role_label(role), "primary": role == "lead"}
               for role, handle in _roster(sessions)]
    group = {"id": "main", "label": "Foundry batch", "members": members}
    return {"groups": [group], "memberTabs": 1} if members else {"groups": []}


def _member_plan(plan, event):
    # The operator supplies the member. A UI selection alone never identifies one.
    selection, member = event.get("selection"), event.get("member")
    if event.get("surface") != "tab" or not _handle(selection) or not _handle(member):
        return None, [], {}
    roles = [role for role, handle in _roster(plan["sessions"]) if handle == member]
    if len(roles) != 1:
        return None, [], {}
    role = roles[0]
    assigned = [n for n in range(1, len(plan["jobs"]) + 1)
                if role == "reviewer" or _worker(n) == role]
    # Follow the next assignment, keeping the last window at the end.
    completed = plan["completed"]
    start = min(sum(n <= completed for n in assigned), max(0, len(assigned) - MEMBER_JOBS))
    visible = assigned[start:start + MEMBER_JOBS]
    offers = {}
    for n in visible:
        if (plan["status"] == "active" and _worker(n) == role and n > completed + 1
                and not plan["jobs"][n - 1]["attempts"]
                and not any(e["request"]["id"].startswith((f"make-{n}-", f"review-{n}-"))
                            for e in plan["effects"])):
            offers[f"add-{n}.{selection}"] = n
    return role, visible, offers


def _member_view(plan, event):
    role, visible, offers = _member_plan(plan, event)
    if not role:
        return {"title": "Foundry / Member unavailable", "revision": plan["revision"],
                "rows": [], "actions": []}
    rows = [{"label": "Batch", "value": f"{plan['status']}  {plan['completed']}/30"}]
    if role == "lead":
        target = 24 + sum(job["add"] for job in plan["jobs"])
        rows.append({"label": "Opening count", "value": "Count 6 trays of 4" if plan["total"] is None
                     else "Confirmed 24 pieces"})
        final = "Confirmed" if plan["status"] == "done" else "Verify"
        rows.append({"label": "Final check", "value": f"{final} {target} pieces"})
    for n in visible:
        job = plan["jobs"][n - 1]
        state = _job_label(job)
        if n == plan["completed"] + 1 and not job["attempts"]:
            state = "Current"
        owner = _role_label(_worker(n)) + "  " if role == "reviewer" else ""
        rows.append({"label": f"Job {n}", "value": f"+{job['add']}  {owner}{state}"})
    last = plan.get("observations", {}).get("latest", {}).get(role)
    if last:
        rows.append({"label": "Last observed", "value": last})
    actions = [{"id": key, "label": f"Change job {n}", "input": f"New addition for job {n} (1–9)"}
               for key, n in offers.items()]
    return {"title": "Foundry / " + _role_label(role), "revision": plan["revision"],
            "rows": rows, "actions": actions}


def _activity(sample):
    if (type(sample) is dict and set(sample) == {"state", "since", "sampled"}
            and type(sample["state"]) is str and type(sample["since"]) is int and type(sample["sampled"]) is int
            and 0 < sample["since"] <= sample["sampled"] <= time.time() <= sample["sampled"] + 120):
        return {"working": "Session working", "idle": "Session idle", "needs_attention": "Needs attention",
                "exited": "Session exited", "unreadable": "Activity unavailable"}.get(sample["state"])


def _observe(plan, call):
    """Keep one display label per current member, independent of job receipts."""
    previous = plan.get("observations", {})
    after = previous.get("cursor", 0)
    roles = {handle: role for role, handle in _roster(plan["sessions"])}
    page = call({"op": "events", "after": after})
    # An older operator can refuse the optional read. Hide old labels.
    observations = {"cursor": after}
    if page.get("gap") is True:
        snapshot = call({"op": "snapshot"})
        if "sessions" in snapshot:
            latest = {roles[row["handle"]]: "Request active at refresh" for row in snapshot["sessions"]
                      if row["handle"] in roles and row["active"] is not None}
            observations = {"cursor": snapshot["cursor"], "latest": latest}
    elif page.get("gap") is False:
        latest = {role: label for role, label in previous.get("latest", {}).items() if role in roles.values()}
        for item in page["events"]:
            role = roles.get(item["session"])
            label = EVENT_LABELS.get(item["kind"])
            if role and label and after < item["seq"] <= page["cursor"]:
                latest[role] = label
        observations = {"cursor": page["cursor"], "latest": latest}
    plan["observations"] = observations
    return page.get("gap") is True


def view(path, event):
    with _store(path) as db:
        plan = _load(db)
    if "member" in event:
        return _member_view(plan, event)
    start = plan["page"] * PAGE
    rows = [{"label": "Batch", "value": f"{plan['status']}  {plan['completed']}/30"}]
    if "reason" in plan:
        rows.append({"label": "Stopped", "value": plan["reason"]})
    elif plan["status"] == "build":
        rows.append({"label": "Build", "value": "Waiting for operator verification"})
    elif plan["effects"] and not plan["effects"][-1]["done"]:
        effect = plan["effects"][-1]
        request = effect["request"]
        hint = _activity(effect.get("activity")) if request["op"] == "send" else None
        rows.append({"label": "Pending", "value": request["id"] + ("  /  " + hint if hint else "")})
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
    if "member" in event:
        _, _, offers = _member_plan(plan, event)
        value = event.get("value")
        if (not isinstance(action, str) or action not in offers
                or not isinstance(value, str) or not re.fullmatch("[1-9]", value)):
            return "refused"
        job = plan["jobs"][offers[action] - 1]
        if job["add"] == int(value):
            return "refused"
        job["add"] = int(value)
        return "applied"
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
    for position, (role, group) in enumerate(crew):
        if role not in plan["sessions"]:
            # The desktop approves one target per session. The standalone
            # operator can group two and three slots under two targets.
            index = group if len(plan["targets"]) == 2 else position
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
        first = "targets" not in plan
        if first:
            targets = call({"op": "targets"}).get("targets", [])
            if (not isinstance(targets, list) or len(targets) not in (2, 5) or not all(map(_handle, targets))
                    or len(set(targets)) != len(targets)):
                _block(plan, "Expected two grouped or five individual session targets")
                _save(db, plan)
                return _report(plan)
            plan["targets"] = targets
            # Subscribe before launching. A gap uses one extra call, so leave
            # the first receipt and possible submission for the next step.
            if _observe(plan, call):
                _save(db, plan, advance=False)
                return _report(plan)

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
        previous = effect.pop("activity", None)
        if reply["status"] == "confirmed":
            if request["op"] == "start" or "result" in reply:
                _settle(plan, effect, reply)
                effect["done"] = True
                _save(db, plan)
            elif request["op"] == "send" and _activity(reply.get("activity")):
                effect["activity"] = reply["activity"]
        elif reply["status"] == "refused":
            _block(plan, "Operator refused " + request["id"] + " (" + reply["reason"] + ")")
            _save(db, plan)
        elif reply["status"] == "absent":
            _block(plan, "Missing reserved receipt for " + request["id"] + ". Reconcile with operator")
            _save(db, plan)
        elif reply["status"] != "unknown":
            _block(plan, "Unsupported session receipt")
            _save(db, plan)
        # Match events to confirmed starts, never the other way around.
        observations = plan.get("observations")
        if not first:
            _observe(plan, call)
        # Display changes alone leave all command revisions intact.
        if (observations != plan.get("observations")
                or not effect["done"] and plan["status"] == "active" and previous != effect.get("activity")):
            _save(db, plan, advance=False)
        return _report(plan)
