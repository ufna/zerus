# zerus-provider: {"api":"provider.session/1","id":"whitewh.teams","name":"WhiteWh Teams","targets":"4"}
"""One private team, catalog and workflow editor per approved installation."""

import hashlib
import json
import re
import secrets
import sqlite3
import time
from contextlib import closing, contextmanager


API = {"view": 1, "command": 1, "outcome": 1, "groups": 1, "notify": 1, "migrate": 1}
SLOTS = range(1, 5)
TASKS, PHASES, EFFECTS, DECISIONS = 64, 8, 128, 16384
PAGE = 7
ROLES = ("Lead", "Worker A", "Worker B", "Reviewer")
GATES = ("build", "owner", "decide")
FINDINGS = {3: "incomplete work", 4: "failing tests", 5: "scope violation"}
CATALOG = {
    "docs": ["review"],
    "code": ["review", "test", "lead"],
    "check": ["lead"],
    "none": [],
    "solo": ["verify", "decide"],
    "desktop": ["review", "owner", "lead"],
    "release": ["review", "build", "lead"],
}
INSTRUCTIONS = {
    "work": "Do only this task in the shared folder. Preserve others' work.",
    "review": "Read only. Inspect the work against the request.",
    "test": "Run relevant safe tests. Do not edit sources.",
    "lead": "Read only. Decide if the shared output is ready.",
    "verify": "Self-check the result in this session. Do not edit.",
}
WAITING = "('reserved','unknown','missing','delivered')"
SCHEMA = """
CREATE TABLE team(data TEXT NOT NULL);
CREATE TABLE task(number INTEGER PRIMARY KEY, data TEXT NOT NULL);
CREATE TABLE attempt(
    task INTEGER, ordinal INTEGER, slot INTEGER NOT NULL, state TEXT NOT NULL,
    started INTEGER NOT NULL, ended INTEGER, note TEXT,
    PRIMARY KEY(task, ordinal));
CREATE TABLE stage_run(
    id TEXT PRIMARY KEY, task INTEGER NOT NULL, ordinal INTEGER NOT NULL,
    kind TEXT NOT NULL, slot INTEGER NOT NULL, state TEXT NOT NULL,
    started INTEGER NOT NULL, ended INTEGER, request TEXT, result TEXT, evidence TEXT,
    ticket TEXT UNIQUE);
CREATE INDEX pending ON stage_run(state);
CREATE TABLE decision(request TEXT PRIMARY KEY, digest BLOB NOT NULL,
                      status TEXT NOT NULL) WITHOUT ROWID;
PRAGMA user_version=1;
"""


class Invalid(ValueError):
    """The submitted value is invalid for this offer."""


def require(condition):
    if not condition:
        raise Invalid()


def valid_id(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{32}", value)


def plain(value, limit=96):
    return (isinstance(value, str) and 0 < len(value) <= limit
            and value == value.strip() and value.isprintable())


def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def now():
    return int(time.time())


def phase(name):
    return dict(name=name, released=False, barrier=True)


def initial():
    return dict(name="WhiteWh Teams", goal="", revision=1, phases=[phase("First delivery")],
                selected=1, screen="home", page=0, focus=0, paused=False, roles=list(ROLES),
                targets=[], sessions={}, bound=[], unavailable=[], catalog=CATALOG,
                default="docs", rounds=2, workflow=1, gate=None, returns=0, effects=0,
                error="", templates={}, proposal=None)


def marker(path):
    return path.with_name(path.name + ".initialized")


def reader(path):
    return closing(sqlite3.connect(path.absolute().as_uri() + "?mode=ro", uri=True, timeout=1))


@contextmanager
def store(path):
    # A missing ledger must never become proof that an earlier edit was absent.
    initialized = marker(path).is_file()
    if initialized != path.is_file():
        raise ValueError("Incomplete WhiteWh checkpoint")
    with closing(sqlite3.connect(path, timeout=1)) as db, db:
        db.row_factory = sqlite3.Row
        if not initialized:
            db.executescript("BEGIN IMMEDIATE;" + SCHEMA)
            db.execute("INSERT INTO team VALUES (?)", (encode(initial()),))
            db.commit()
            marker(path).touch(exist_ok=False)
        db.execute("BEGIN IMMEDIATE")
        if db.execute("PRAGMA user_version").fetchone()[0] not in (1, 2):
            raise ValueError("Unsupported WhiteWh checkpoint")
        db.execute("SELECT request,digest,status FROM decision LIMIT 0")
        yield db


def migrate(path, event):
    """Version 2 indexes per-task history. Rollback preserves every receipt."""
    with store(path) as db:
        old = db.execute("PRAGMA user_version").fetchone()[0]
        new = event["to"]
        require(old == event["from"] and (old, new) in ((1, 2), (2, 1)))
        if new == 2:
            db.execute("CREATE INDEX history ON stage_run(task,ordinal)")
            db.execute("PRAGMA user_version=2")
        else:
            db.execute("DROP INDEX history")
            db.execute("PRAGMA user_version=1")
    return {"schema": new}


def team(db):
    return json.loads(db.execute("SELECT data FROM team").fetchone()[0])


class Project:
    """Load the bounded plan and at most one unresolved operation per slot."""

    def __init__(self, db):
        self.db = db
        self.meta = team(db)
        self.original = encode(self.meta)
        self.saved = dict(db.execute("SELECT number,data FROM task ORDER BY number LIMIT ?", (TASKS + 1,)))
        self.tasks = {n: json.loads(data) for n, data in self.saved.items()}
        self.pending = {}
        for row in db.execute(f"SELECT * FROM stage_run WHERE state IN {WAITING} ORDER BY rowid LIMIT 5"):
            self.pending[row["id"]] = dict(row)
        if len(self.tasks) > TASKS or len(self.pending) > 4:
            raise ValueError("Unrecognized plan")

    def save(self, force=False):
        for number, task in self.tasks.items():
            value = encode(task)
            if value != self.saved.get(number):
                self.db.execute("INSERT OR REPLACE INTO task VALUES (?,?)", (number, value))
                self.saved[number] = value
                force = True
        if force or encode(self.meta) != self.original:
            self.meta["revision"] += 1
            self.original = encode(self.meta)
            self.db.execute("UPDATE team SET data=?", (self.original,))

    def phase(self, number=None):
        return self.meta["phases"][(number or self.meta["selected"]) - 1]

    def has_free_phase(self):
        item = self.meta["phases"][-1]
        return item.get("free") is True and not item.get("closed")

    def intake(self, selected=False):
        item = self.meta["phases"][-1]
        return self.has_free_phase() and item["released"] and (not selected or item is self.phase())

    def rows(self, number=None):
        number = number or self.meta["selected"]
        return [t for t in self.tasks.values() if t["phase"] == number]

    def draft(self, task):
        return not self.phase(task["phase"])["released"]

    def role(self, slot):
        return self.meta["roles"][slot - 1]

    def goto(self, screen, page=0):
        self.meta.update(screen=screen, page=page)

    def dependencies(self, task, value):
        if value == "none":
            return []
        require(re.fullmatch(r"[1-9][0-9]?(,[1-9][0-9]?){0,7}", value))
        numbers = list(map(int, value.split(",")))
        require(len(set(numbers)) == len(numbers))
        for n in numbers:
            require(n in self.tasks and n < task["n"] and self.tasks[n]["phase"] <= task["phase"])
        return sorted(numbers)

    def prepare(self, text, solo=None, literal=False):
        """Construct a candidate without mutating the plan or reserving work."""
        m = self.meta
        n = len(self.tasks) + 1
        require(n <= TASKS)
        deps = []
        if not literal and text.startswith("["):
            match = re.fullmatch(r"\[([^]]+)\] (.+)", text)
            require(match)
            deps = self.dependencies(dict(n=n, phase=m["selected"]), match[1])
            text = match[2]
        elif solo and self.rows():
            deps = [self.rows()[-1]["n"]]
        task = dict(n=n, phase=m["selected"], text=text, deps=deps, criteria="", output="",
                    minutes=15, owner=solo or (3 if n % 2 == 0 else 2), routes=[0, 0, 0],
                    pipeline="solo" if solo else m["default"], rounds=m["rounds"],
                    state="queued", ordinal=1, index=0, reason="", note="")
        validate_task(task)
        if not solo and not literal:
            # No marker on older tasks, explicit assignments, templates
            # or session steps. Their selected worker is never guessed.
            task["automatic_slot"] = task["owner"]
        return task

    def intake_issue(self, task):
        m = self.meta
        if any(run["state"] == "missing" for run in self.pending.values()):
            return "Check the missing receipt with the operator"
        if suggestion_active(m):
            return "Wait for the lead's recommendation"
        if self.estimate([task]) + m["effects"] > EFFECTS:
            return "Not enough operations for one pass. Check the default pipeline."
        return m["error"] or self.issue(task)

    def add(self, text, solo=None, literal=False, stream=False):
        m = self.meta
        task = self.prepare(text, solo, literal)
        if stream:
            require(self.intake(selected=True) and not self.intake_issue(task))
            task["admitted"] = m["revision"] + 1
        else:
            require(not self.phase()["released"])
        self.tasks[task["n"]] = task
        if m["screen"] in ("home", "session"):
            m["page"] = (len(self.rows()) - 1) // PAGE
        return task

    def stages(self, task):
        return ["work"] + self.meta["catalog"][task["pipeline"]]

    def issue(self, task):
        for kind in self.stages(task):
            slot = executor(task, kind)
            if kind in ("review", "test", "lead") and slot == task["owner"]:
                return "Choose a different executor for " + kind
            if slot in self.meta["unavailable"]:
                return f"Slot {slot} unavailable"
        return ""

    def estimate(self, extra=()):
        """One pass over this draft and all unfinished releases. No retries."""
        outstanding = 0
        slots = set()
        for task in (*self.tasks.values(), *extra):
            if self.draft(task) and task["phase"] != self.meta["selected"]:
                continue
            if task["state"] in ("accepted", "held"):
                continue
            index = task["index"] + int(task["state"] == "running")
            for kind in self.stages(task)[index:]:
                slot = executor(task, kind)
                if slot:
                    slots.add(slot)
                    outstanding += 1
        occupied = {int(i) for i in self.meta["sessions"]}
        occupied.update(row["slot"] for row in self.pending.values() if row["kind"] == "start")
        return outstanding + len(slots - occupied)

    def wait(self, task):
        if self.draft(task):
            return "Draft"
        if self.phase(task["phase"])["barrier"]:
            for n in range(1, task["phase"]):
                if not self.phase(n)["released"] or any(t["state"] != "accepted" for t in self.rows(n)):
                    return f"Wait for phase {n}"
        for n in task["deps"]:
            if self.tasks[n]["state"] != "accepted":
                return f"Wait for #{n}"
        if task["output"]:
            for other in self.tasks.values():
                if other == task or other["output"] != task["output"] or other["state"] == "accepted":
                    continue
                if other["state"] != "queued" or other["index"] or other["ordinal"] > 1:
                    return f"Output held by #{other['n']}"
        return ""

    def label(self, task):
        state = task["state"]
        if state == "accepted":
            return "Accepted"
        if state == "held":
            return "Held"
        if state == "starting":
            return "Opening session"
        stage = self.stages(task)[task["index"]]
        if state == "gate":
            return {"build": "Broker evidence", "owner": "Build review", "decide": "Your decision"}[stage]
        if state == "running":
            row = self.pending[task["run"]]
            return stage.title() if row["state"] == "delivered" else f"{stage.title()} / {row['state']}"
        return self.wait(task) or ("Correction ready" if stage == "work" and task["note"] else "Ready to " + stage)

    def next_job(self):
        m = self.meta
        if m["paused"] or m["error"] or m["gate"] or any(
                row["state"] == "missing" for row in self.pending.values()):
            return
        busy = {row["slot"] for row in self.pending.values()}
        if m["proposal"] and m["proposal"]["state"] == "queued" and 1 not in busy:
            return None, "design", 1
        ready = [t for t in self.tasks.values() if t["state"] == "queued" and not self.wait(t)]
        # Drain submitted work before starting another job. Gates run alone.
        ready.sort(key=lambda t: (self.stages(t)[t["index"]] not in GATES,
                                  not t["index"], not t["note"], t["n"]))
        for t in ready:
            kind = self.stages(t)[t["index"]]
            if kind in GATES:
                return None if busy else (t, kind, 0)
            slot = executor(t, kind)
            if slot not in busy:
                return t, kind, slot

        # Prefer any ready job with its assigned worker. Never move a task
        # on a read, start an alternate or infer availability from an unknown.
        working = {r["slot"] for r in self.pending.values() if r["state"] == "delivered"}
        for t in ready:
            if t["owner"] in working:
                slot = self.alternate(t)
                if slot and slot not in busy and slot in m["bound"] and str(slot) in m["sessions"]:
                    return t, "work", slot

    def alternate(self, t):
        owner = t["owner"]
        if (owner not in (2, 3) or owner != t.get("automatic_slot") or t["state"] != "queued" or
                t["index"] or t["ordinal"] != 1 or "run" in t or any(t["routes"]) or
                self.phase(t["phase"]).get("balance") is not True or self.issue(t)):
            return
        other = 5 - owner
        moved = dict(t, owner=other)
        if not self.issue(moved) and all(executor(t, k) == executor(moved, k) for k in self.stages(t)[1:]):
            return other

    def report(self):
        m = self.meta
        completed = sum(t["state"] == "accepted" for t in self.tasks.values())
        held = [t["n"] for t in self.tasks.values() if t["state"] == "held"]
        missing = [k for k, row in self.pending.items() if row["state"] == "missing"]
        active = any(not self.draft(t) and t["state"] != "accepted" for t in self.tasks.values())
        gate = m["gate"]
        if m["error"] or missing:
            status = "blocked"
        elif gate:
            status = "build" if gate["kind"] == "build" else "waiting"
        elif m["paused"] and (active or self.intake()):
            status = "paused"
        elif self.pending or self.next_job():
            status = "active"
        elif held:
            status = "blocked"
        elif self.intake():
            status = "open"
        elif not active and all(p["released"] for p in m["phases"]):
            status = "done"
        else:
            status = "draft"
        result = dict(status=status, revision=m["revision"], completed=completed, total=len(self.tasks),
                      idle=status != "active" and not self.pending,
                      returns=m["returns"], effects=m["effects"], pending=list(self.pending), held=held)
        if m["error"] or missing:
            result["reason"] = m["error"] or "Missing reserved receipt for " + missing[0]
        if gate:
            result.update(ticket=gate["ticket"], build_task=gate["task"],
                          build_attempt=gate["ordinal"], gate=gate["kind"])
        return result


def executor(task, kind):
    if kind in GATES:
        return 0
    if kind in ("work", "verify"):
        return task["owner"]
    i = ("review", "test", "lead").index(kind)
    return task["routes"][i] or (4, 2 if task["owner"] == 3 else 3, 1)[i]


def validate_task(task):
    require(plain(task["text"]) and len((task["text"] + task["criteria"]).encode()) <= 108)
    require(len(task["note"].encode()) <= 32)


def prompt(task, kind):
    criteria = " Require " + task["criteria"] + "." if task["criteria"] else ""
    note = " Fix " + task["note"] + "." if kind == "work" and task["note"] else ""
    instruction = "Correct only this task." if note else INSTRUCTIONS[kind]
    findings = "" if kind == "work" else ", 3 gaps, 4 tests, 5 scope"
    text = (f"{kind.title()} #{task['n']} A{task['ordinal']}. {instruction} {task['text']}."
            f"{criteria}{note} Report 1 pass, 0 fail, 2 blocked{findings}.")
    require(len(text.encode()) <= 256)
    return text


def end_run(p, run, state, result, evidence=None):
    p.db.execute("UPDATE stage_run SET state=?,ended=?,result=?,evidence=? WHERE id=?",
                 (state, now(), str(result), evidence, run["id"]))
    p.pending.pop(run["id"], None)


def finish(p, task, state, reason):
    p.db.execute("UPDATE attempt SET state=?,ended=? WHERE task=? AND ordinal=?",
                 (state, now(), task["n"], task["ordinal"]))
    task.update(state=state, reason=reason)


def retry(task, note):
    require(len(note.encode()) <= 32)
    task.update(ordinal=task["ordinal"] + 1, index=0, state="queued", note=note, reason="")


def advance(p, run, result):
    task = p.tasks[run["task"]]
    require(task["ordinal"] == run["ordinal"] and task["run"] == run["id"])
    kind = run["kind"]
    if result == 1:
        task["index"] += 1
        if task["index"] == len(p.stages(task)):
            finish(p, task, "accepted", "")
        else:
            task["state"] = "queued"
    elif kind != "work" and (result == 0 or result in FINDINGS):
        p.meta["returns"] += 1
        finding = kind + " " + FINDINGS.get(result, "declined")
        if task["ordinal"] < task["rounds"]:
            finish(p, task, "returned", "")
            retry(task, finding)
        else:
            finish(p, task, "held", finding.capitalize() + " at the attempt limit")
    else:
        reason = {0: "Failed", 2: "Blocked"}.get(result, "Unexpected result")
        finish(p, task, "held", f"{reason} at {kind}")


def reserve(p, task, kind, slot):
    """Write all identities and consume the only right to submit before any call."""
    m = p.meta
    n, ordinal = (task["n"], task["ordinal"]) if task else (0, 0)
    key = f"{kind}-{n}-{ordinal}"
    request, ticket = None, None
    if kind in GATES:
        ticket = secrets.token_hex(16)
        m["gate"] = dict(id=key, ticket=ticket, task=n, ordinal=ordinal, kind=kind)
        task.update(state="gate", run=key)
    else:
        if m["effects"] >= EFFECTS:
            m["error"] = "128 operations reserved. Inspect the remaining plan before a new installation."
            return
        if slot in m["unavailable"]:
            if task:
                finish(p, task, "held", f"Slot {slot} unavailable")
            else:
                m["proposal"]["state"] = "failed"
            return
        m["effects"] += 1
        if str(slot) not in m["sessions"]:
            key, kind = f"start-{slot}", "start"
            request = dict(op="start", id=key, target=m["targets"][slot - 1])
            if task:
                task.update(state="starting", run=key)
            else:
                m["proposal"]["state"] = "starting"
        else:
            if task:
                if kind == "work" and slot != task["owner"]:
                    # Same transaction as the first attempt and its exact wire.
                    task.update(moved_from=task["owner"], moved_to=slot, owner=slot)
                text = prompt(task, kind)
                task.update(state="running", run=key)
                if kind == "work":
                    p.db.execute("INSERT INTO attempt VALUES (?,?,?,'running',?,NULL,?)",
                                 (n, ordinal, slot, now(), task["note"]))
            else:
                key = "design-" + str(m["effects"])
                m["proposal"]["state"] = "running"
                text = ("Designer. Read only. Pick a workflow for " + m["proposal"]["goal"]
                        + ". Report 1 for code, 2 for docs, 3 for lead check or 0 to defer.")
            request = dict(op="send", id=key, session=m["sessions"][str(slot)], text=text)
    state = "gate" if ticket else "reserved"
    p.db.execute("""INSERT INTO stage_run(id,task,ordinal,kind,slot,state,started,request,ticket)
                    VALUES (?,?,?,?,?,?,?,?,?)""",
                 (key, n, ordinal, kind, slot, state, now(), encode(request) if request else None, ticket))
    if request:
        row = dict(p.db.execute("SELECT * FROM stage_run WHERE id=?", (key,)).fetchone())
        p.pending[key] = row
        return row


def settle(p, run, reply):
    status = reply["status"]
    if status in ("unknown", "absent") or (status == "confirmed" and run["kind"] != "start"
                                          and "result" not in reply):
        state = {"unknown": "unknown", "absent": "missing", "confirmed": "delivered"}[status]
        if run["state"] != state:
            run["state"] = state
            p.db.execute("UPDATE stage_run SET state=? WHERE id=?", (state, run["id"]))
            p.save(force=True)
        return
    m, slot = p.meta, run["slot"]
    task = p.tasks.get(run["task"])
    if status == "refused":
        reason = reply.get("reason", "")
        if not plain(reason, 24):
            reason = "unknown"
        end_run(p, run, "refused", reason)
        if reason == "conflict":
            m["error"] = "Conflicting operator record for " + run["id"]
        if run["kind"] == "start" or reason == "session":
            m["unavailable"].append(slot)
        if task:
            finish(p, task, "held", f"Operator refused {run['id']} ({reason})")
        else:
            m["proposal"]["state"] = "failed"
        return
    if status != "confirmed":
        raise ValueError("Invalid receipt")
    if run["kind"] == "start":
        handle = reply.get("session")
        if not valid_id(handle) or handle in m["sessions"].values():
            m["error"] = "Operator returned an invalid or duplicate session"
            end_run(p, run, "invalid", "session")
            if task:
                finish(p, task, "held", m["error"])
            else:
                m["proposal"]["state"] = "failed"
            return
        m["sessions"][str(slot)] = handle
        end_run(p, run, "confirmed", handle)
        if task:
            task["state"] = "queued"
        else:
            m["proposal"]["state"] = "queued"
        return
    value = reply["result"]
    valid = type(value) is int and 0 <= value <= 0xffffffff
    if valid and slot not in m["bound"]:
        # A first Codex result also binds its provisional conversation.
        m["bound"].append(slot)
    if task:
        result = value if valid else -1
        state = {1: "passed", 0: "failed", 2: "blocked"}.get(result, "invalid")
        finding = FINDINGS.get(result) if run["kind"] != "work" else None
        end_run(p, run, "failed" if finding else state, result, finding)
        advance(p, run, result)
    else:
        choice = {1: "code", 2: "docs", 3: "check"}.get(value) if valid else None
        m["proposal"].update(state="ready" if choice else "failed", choice=choice)
        end_run(p, run, "confirmed" if choice else "declined", value if valid else "invalid")


def native_step(path, call):
    """At most four port calls per step, including at most one start or send."""
    with store(path) as db:
        p = Project(db)
        # Leave room for admission when a fourth executor is ready. If all
        # are busy, a full pass over the outstanding receipts comes first.
        limit = 2 if len(p.pending) == 3 and p.next_job() else 4
        calls = 0
        for row in list(p.pending.values())[:limit]:
            settle(p, row, call(dict(op="receipt", request=json.loads(row["request"]))))
            calls += 1
        job = p.next_job() if calls <= 2 else None
        if job:
            if not p.meta["targets"]:
                require(calls == 0)
                targets = call({"op": "targets"}).get("targets")
                if (type(targets) is not list or len(targets) != 4 or
                        not all(map(valid_id, targets)) or len(set(targets)) != 4):
                    p.meta["error"] = "Approve four distinct targets"
                    p.save()
                    return p.report()
                p.meta["targets"] = targets.copy()
            run = reserve(p, *job)
            if run:
                p.save()
                db.commit()
                db.execute("BEGIN IMMEDIATE")
                if team(db) != p.meta:
                    raise ValueError("Changed reservation")
                request = json.loads(run["request"])
                reply = call(dict(op="receipt", request=request.copy()))
                if reply["status"] == "absent":
                    reply = call(request.copy())
                settle(p, run, reply)
        p.save()
        return p.report()


def resolve_gate(p, passed, evidence):
    gate = p.meta["gate"]
    end_run(p, gate, "passed" if passed else "failed", int(passed), evidence)
    p.meta["gate"] = None
    advance(p, gate, int(passed))


def attest(p, event):
    value = event.get("value")
    require(isinstance(value, str))
    match = re.fullmatch("([0-9a-f]{32}) (pass|fail) ([0-9a-f]{64})", value)
    require(match)
    ticket, result, digest = match.groups()
    gate = p.meta["gate"]
    if not gate or gate["kind"] != "build" or ticket != gate["ticket"]:
        return "stale"
    resolve_gate(p, result == "pass", digest)
    return "applied"


def decide(path, event, action):
    key = event.get("request")
    if not valid_id(key):
        return {"status": "refused"}
    digest = hashlib.sha256(json.dumps([action.__name__, event], sort_keys=True).encode()).digest()
    with store(path) as db:
        prior = db.execute("SELECT digest,status FROM decision WHERE request=?", (key,)).fetchone()
        if prior:
            return {"status": prior["status"] if digest == prior["digest"] else "refused"}
        if db.execute("SELECT count(*) FROM decision").fetchone()[0] >= DECISIONS:
            return {"status": "refused"}
        p = Project(db)
        db.execute("SAVEPOINT apply_input")
        try:
            status = action(p, event)
        except Invalid:
            status = "refused"
        if status == "applied":
            p.save(force=True)
        else:
            db.execute("ROLLBACK TO apply_input")
        db.execute("INSERT INTO decision VALUES (?,?,?)", (key, digest, status))
        return {"status": status}


def notify(path, event):
    return decide(path, event, attest)


def command(path, event):
    return decide(path, event, submit)


def outcome(path, event):
    if not path.is_file() or not marker(path).is_file() or not valid_id(event.get("request")):
        return {"status": "unknown"}
    try:
        with reader(path) as db:
            if db.execute("PRAGMA user_version").fetchone()[0] not in (1, 2):
                return {"status": "unknown"}
            team(db)
            row = db.execute("SELECT status FROM decision WHERE request=?", (event["request"],)).fetchone()
    except (sqlite3.Error, ValueError, TypeError):
        return {"status": "unknown"}
    # Decisions are never evicted. Only the operator's unresolved input needs
    # a proof of absence after an interrupted transaction.
    return {"status": row[0] if row else "absent"}


def groups(path, event):
    if not path.is_file() or not marker(path).is_file():
        return {"groups": []}
    with reader(path) as db:
        m = team(db)
    members = [dict(handle=m["sessions"][str(i)], label=m["roles"][i - 1], primary=i == 1)
               for i in SLOTS if i in m["bound"]]
    if not members:
        return {"groups": []}
    return dict(groups=[dict(id="team", label=m["name"], members=members)], memberTabs=1)


def numbers(values):
    if len(values) > 24:
        return numbers(values[:20]) + f", … (+{len(values) - 24}), " + numbers(values[-4:])
    return ", ".join(f"#{n}" for n in values) or "None"


def graph(tasks):
    ids = {t["n"] for t in tasks}
    return [dict(id="t" + str(t["n"]), label=f"#{t['n']}  {t['text']}"[:96].rstrip(),
                 after=["t" + str(d) for d in t["deps"] if d in ids]) for t in tasks]


def flow(kinds):
    return " → ".join(["Work"] + [k.title() for k in kinds])


def route(p, task, kind):
    slot = executor(task, kind)
    return f"{kind.title()} / {p.role(slot)}" if slot else {
        "build": "Broker build", "owner": "Manual build", "decide": "Your decision"}[kind]


def stage_graph(p, task):
    kinds = p.stages(task)
    return [dict(id=k, label=route(p, task, k), after=[kinds[i - 1]] if i else [])
            for i, k in enumerate(kinds)]


def positive(value, maximum):
    require(re.fullmatch("[1-9][0-9]{0,3}", value) and int(value) <= maximum)
    return int(value)


def suggestion_active(m):
    return m["proposal"] and m["proposal"]["state"] in ("queued", "starting", "running")


def pick(p, value):
    n = positive(value, len(p.tasks))
    task = p.tasks[n]
    p.meta.update(focus=n, selected=task["phase"])
    p.goto("task")


def choose(p, number):
    p.meta["selected"] = number
    p.goto("home")


def extend(p, value):
    require(not p.has_free_phase() and len(p.meta["phases"]) < PHASES and len(value) <= 48)
    p.meta["phases"].append(phase(value))
    choose(p, len(p.meta["phases"]))


def approve(p):
    p.phase()["released"] = True
    p.phase()["revision"] = p.meta["revision"] + 1
    p.goto("home")


def stop_reason(p):
    for task in p.rows():
        issue = p.issue(task)
        if issue:
            return f"#{task['n']}  {issue}"
    if suggestion_active(p.meta):
        return "Wait for the lead's recommendation"
    if p.estimate() + p.meta["effects"] > EFFECTS:
        return "Too few operations for one pass. Shorten this draft or its pipelines."
    return p.meta["error"]


class Page:
    """Render the offered actions and rebuild exactly those closures on submit."""

    def __init__(self, p, title):
        self.p, self.m = p, p.meta
        self.actions = {}
        self.view = dict(title=title, revision=self.m["revision"], rows=[], actions=[])

    def row(self, label, value):
        self.view["rows"].append(dict(label=label[:96].rstrip(), value=value[:256]))

    def action(self, key, label, callback=None, prompt=None):
        item = dict(id=key, label=label)
        if prompt:
            item["input"] = prompt
        self.view["actions"].append(item)
        self.actions[key] = callback or (lambda: self.p.goto(key))

    def home(self):
        def back():
            tasks = self.p.rows()
            number = self.m["focus"]
            page = next((i // PAGE for i, t in enumerate(tasks) if t["n"] == number), 0)
            self.p.goto("home", page)
        self.action("home", "Back to plan", back)

    def window(self, items, count=PAGE):
        page = self.m["page"]
        start = page * count
        if start:
            self.action("prev", "Previous", lambda: self.m.update(page=page - 1))
        if start + count < len(items):
            self.action("next", "Next", lambda: self.m.update(page=page + 1))
        return items[start:start + count]

    def open(self):
        if self.p.tasks:
            self.action("open", "Open task", lambda value: pick(self.p, value), "Task number")

    def pause(self):
        active = any(not self.p.draft(t) and t["state"] != "accepted" for t in self.p.tasks.values())
        if active or self.p.intake() or (self.m["paused"] and self.p.phase().get("closed")):
            if self.m["paused"]:
                self.action("resume", "Resume assignments", lambda: self.m.update(paused=False))
            else:
                self.action("pause", "Pause assignments", lambda: self.m.update(paused=True))

    def summary(self):
        s = self.p.report()
        self.row(s["status"].title(), f"{s['completed']} of {s['total']} accepted, "
                 f"{s['returns']} returned, {s['effects']} of {EFFECTS} operations reserved")
        if "reason" in s:
            self.row("Inspect the operator", s["reason"])
        elif self.m["gate"]:
            gate = self.m["gate"]
            self.row("Waiting", f"Open Workflow / Waiting for task #{gate['task']} ({gate['kind']})")
        elif s["held"]:
            self.row("Needs attention", "Open a held task to check its history. " + numbers(s["held"]))
        elif s["status"] == "paused":
            self.row("Paused", "Existing requests can finish. No new work starts.")
        elif suggestion_active(self.m):
            self.row("Designer", "The lead is choosing a workflow for your goal.")

    def task_rows(self, tasks, waves=None):
        for t in tasks:
            deps = "After " + numbers(t["deps"]) + "  " if t["deps"] else ""
            note = f"Wave {waves[t['n']]}  " if waves else ""
            self.row(f"{note}#{t['n']}  {self.p.role(t['owner'])}  {self.p.label(t)}",
                     f"{deps}{t['text']}  /  {t['pipeline']}")
        if tasks:
            self.view["graph"] = graph(tasks)


def plan(ui):
    p, m = ui.p, ui.m
    tasks = p.rows()
    draft = not p.phase()["released"]
    ui.summary()
    cost = f"  /  {p.estimate()} operations for one pass including other releases" if tasks and draft else ""
    free = p.phase().get("free")
    suffix = "  /  Worker balancing enabled" if p.phase().get("balance") else ""
    if free:
        state = "closed" if p.phase().get("closed") else "draft" if draft else "open"
        suffix += "  /  Free mode " + state
    ui.row(f"Phase {m['selected']}  " + ("Draft" if draft else "Released"), p.phase()["name"] + suffix + cost)
    if m["goal"]:
        ui.row("Goal", m["goal"])
    if not tasks and draft:
        ui.row("Plan your first step", "Add a task or open Designer for roles, pipelines and a single-session workflow.")
        ui.row("Who works", "Workers alternate on new tasks. Open a task to change its assignment and checks.")
        ui.row("Before approval", "Check the plan and the shared folder. Only approved phases can dispatch tasks.")
    if draft:
        issue = stop_reason(p)
        if issue and (tasks or free):
            ui.row("Before approval", issue)
        elif any("build" in p.stages(t) for t in tasks):
            ui.row("Broker required", "Build stages require a trusted operator. For manual evidence choose desktop.")
        if len(p.tasks) < TASKS:
            ui.action("add", "Add task", p.add, "Task or [1,2] dependent task, up to 108 UTF-8 bytes")
        if (tasks or free) and not issue:
            label = "Approve while paused" if m["paused"] else "Approve and run"
            if free:
                label = "Approve and open while paused" if m["paused"] else "Approve and open"
            ui.action("approve", label + f" phase {m['selected']} ({len(tasks)} tasks)", lambda: approve(p))
    else:
        if p.intake(selected=True):
            intake(ui)
        ui.pause()
    ui.open()
    ui.action("designer", "Designer")
    ui.action("phases", "Phases")
    ui.action("workflow", "Workflow")
    ui.task_rows(ui.window(tasks))


def intake(ui):
    p, m = ui.p, ui.m
    task = p.prepare("Next") if len(p.tasks) < TASKS else None
    issue = p.intake_issue(task) if task else "Task limit reached"
    if issue:
        ui.row("Intake unavailable", issue.rstrip(".") + ". Close intake in Phases.")
        return
    worker = "2 or 3" if p.alternate(task) else str(task["owner"])
    steps = m["catalog"][task["pipeline"]]
    note = "  /  Trusted build operator required" if "build" in steps else ""
    ui.row("Next job", f"{flow(steps)}  /  {task['rounds']} attempts{note}  /  Close intake in Phases")
    start = "Queued until you resume" if m["paused"] else "May start immediately"
    ui.action("append", f"Add and approve / slot {worker} / {task['pipeline']}",
              lambda text: p.add(text, stream=True), "Task or [1,2] dependent task. " + start)


def phases(ui):
    p, m = ui.p, ui.m
    hint = "Select a phase to edit or approve. A barrier waits for all earlier phases."
    if p.intake(selected=True):
        hint = "Intake open. Close it to stop adding jobs. Approved work can still finish."
    elif p.intake():
        hint = f"Intake open in phase {len(m['phases'])}. Select it to add work or close intake."
    elif not p.phase()["released"]:
        hint = "Free mode keeps the last phase open for new jobs you approve in Plan."
    if not p.phase()["released"]:
        hint += (" Allow either worker only if slots 2 and 3 are interchangeable. "
                 "Automatic assignments may move before first use. Manual choices and checks stay fixed.")
    ui.row("Phase controls", hint)
    for i, item in enumerate(m["phases"], 1):
        tasks = p.rows(i)
        done = sum(t["state"] == "accepted" for t in tasks)
        finished = done == len(tasks) and not (item.get("free") and not item.get("closed"))
        status = "Draft" if not item["released"] else ("Complete" if finished else "Released")
        prefix = "Selected  " if i == m["selected"] else ""
        wait = "Barrier" if item["barrier"] else "Parallel"
        ui.row(f"{prefix}{i}  {status}  {wait}", f"{item['name']}  /  {done} of {len(tasks)} accepted")
    ui.action("select", "Open phase", lambda v: choose(p, positive(v, len(m["phases"]))), "Phase number")
    if (not p.has_free_phase() and len(m["phases"]) < PHASES and len(p.tasks) < TASKS and
            (p.rows() or p.phase().get("closed"))):
        ui.action("extend", "Add phase", lambda v: extend(p, v), "Name for the new draft, up to 48 characters")
    item = p.phase()
    if not item["released"]:
        if m["selected"] == len(m["phases"]):
            ui.action("mode", "Use standard plan" if item.get("free") else "Use Free mode",
                      lambda: item.update(free=not item.get("free")))
        ui.action("balance", "Keep worker assignments" if item.get("balance") else "Allow either worker",
                  lambda: item.update(balance=not item.get("balance")))

        def rename(value):
            require(len(value) <= 48)
            item["name"] = value
        ui.action("rename", "Rename selected phase", rename, "Phase name, up to 48 characters")
        if m["selected"] > 1:
            ui.action("barrier", "Run in parallel" if item["barrier"] else "Wait for earlier phases",
                      lambda: item.update(barrier=not item["barrier"]))
    elif p.intake(selected=True):
        def close():
            item.update(closed=True)
            p.goto("home")
        ui.action("close", "Close intake", close)
    ui.pause()
    ui.home()


def designer(ui):
    p, m = ui.p, ui.m
    ui.row("Team", m["name"])
    ui.row("Goal", m["goal"] or "Set a goal to ask the lead for a recommendation.")
    ui.row("New tasks", f"{m['default']}  /  {flow(m['catalog'][m['default']])}  /  {m['rounds']} attempts")
    ui.row("Approval", "Your four settings slots stay fixed. Only needed sessions start.")
    ui.row("Session workflow", "Create a series of steps for one slot. Preview steps and save plans as templates.")
    ui.row("Designer", "Ask the lead to choose a pipeline. The suggestion changes new tasks only after you apply it.")

    def rename(value):
        require(len(value) <= 48)
        m["name"] = value

    def goal(value):
        require(len(value.encode()) <= 120)
        m["goal"] = value

    ui.action("name", "Rename team", rename, "Team name, up to 48 characters")
    if not m["proposal"]:
        ui.action("goal", "Set goal", goal, "Goal for the lead, up to 120 UTF-8 bytes")
        if (m["goal"] and not m["paused"] and not p.pending and not m["error"] and
                1 not in m["unavailable"] and all(p.draft(t) or t["state"] == "accepted"
                                                for t in p.tasks.values())):
            ui.action("suggest", "Send goal to Lead for a suggestion",
                      lambda: m.update(proposal=dict(goal=m["goal"], state="queued")))
    else:
        item = m["proposal"]
        if item["state"] == "ready":
            key = item["choice"]
            ui.row("Lead suggests", key + "  /  " + flow(m["catalog"][key]))
            ui.action("apply", "Use for new tasks", lambda: m.update(default=key, proposal=None))
        else:
            ui.row("Recommendation", item["state"].title())
        if not suggestion_active(m):
            ui.action("dismiss", "Dismiss suggestion", lambda: m.update(proposal=None))
    ui.action("members", "Members and roles")
    ui.action("catalog", "Pipeline catalog")
    ui.action("session", "Session Workflow")
    ui.action("templates", "Plan templates")
    ui.home()


def members(ui):
    p, m = ui.p, ui.m
    ui.row("Session slots", "Labels are local. Agents, accounts, computers and folders come from Settings approval.")
    for i in SLOTS:
        waiting = next((key for key, row in p.pending.items() if row["slot"] == i), None)
        status = ("Unavailable" if i in m["unavailable"] else waiting or
                  ("Bound" if i in m["bound"] else "Started" if str(i) in m["sessions"] else "On demand"))
        assigned = [t["n"] for t in p.tasks.values() if t["state"] != "accepted"
                    and any(executor(t, k) == i for k in p.stages(t)[t["index"]:])]
        ui.row(f"{i}  {p.role(i)}  /  {ROLES[i - 1]}", f"{status}  /  {len(assigned)} tasks  {numbers(assigned[:12])}")

    def rename(value):
        match = re.fullmatch("([1-4]) (.{1,24})", value)
        require(match and plain(match[2]) and match[2] not in m["roles"])
        m["roles"][int(match[1]) - 1] = match[2]

    ui.action("role", "Set slot label", rename, "Slot and name, e.g. 2 Backend")
    ui.open()
    ui.action("designer", "Designer")
    ui.home()


def catalog(ui):
    p, m = ui.p, ui.m
    ui.row("Default", m["default"] + f"  /  {m['rounds']} attempts for new tasks")
    ui.row("Build evidence", "Owner asks for a manual digest. Build waits for a trusted operator. Decide asks for a verdict.")
    for key, stages in m["catalog"].items():
        ui.row(key, flow(stages))

    def default(value):
        require(value in m["catalog"])
        m["default"] = value

    def builder():
        m["palette"] = []
        p.goto("palette")

    ui.action("default", "Set default for new tasks", default, "Pipeline name")
    ui.action("rounds", "Set attempt limit", lambda v: m.update(rounds=positive(v, 5)), "Attempts, 1 to 5")
    if len(m["catalog"]) < 10:
        ui.action("builder", "Design a pipeline", builder)
    ui.action("designer", "Designer")
    ui.home()


def palette(ui):
    p, m = ui.p, ui.m
    steps = m["palette"]
    ui.row("Preview", flow(steps))
    ui.row("Routing", "A pass advances. A failed check returns to Work within the attempt limit. Blocked work waits.")
    ui.row("Independence", "Verify is a self-check. Review, Test and Lead each require a different slot from Work.")
    ui.view["graph"] = [dict(id=k, label=k.title(), after=[steps[i - 2] if i > 1 else "work"] if i else [])
                        for i, k in enumerate(["work"] + steps)]
    if len(steps) < 5:
        for kind in ("review", "test", "lead", "verify"):
            if kind not in steps:
                ui.action("append-" + kind, "Add " + kind, lambda k=kind: steps.append(k))
        if not set(steps).intersection(GATES):
            def gate(value):
                require(value in GATES)
                steps.append(value)
            ui.action("append-gate", "Add gate", gate, "decide, owner (manual build) or build (broker)")
    if steps:
        ui.action("undo", "Undo last stage", steps.pop)

        def save(value):
            require(re.fullmatch("[a-z][a-z0-9-]{0,15}", value) and value not in m["catalog"])
            m["catalog"][value] = m.pop("palette")
            p.goto("catalog")
        ui.action("save", "Save pipeline", save, "New name, up to 16 lowercase letters, digits or hyphens")
    ui.action("catalog", "Cancel")


def session(ui):
    p, m = ui.p, ui.m
    slot = m["workflow"]
    ui.row(f"Slot {slot}  {p.role(slot)}", "One session does the work and self-check. You decide whether to accept it.")
    ui.row("Draft steps", "New steps depend on the previous task in this phase. Open a step to edit links or preview.")
    ui.row("Apply", "The plan stays off until you approve the phase. To start fresh open Phases and add a draft.")
    ui.task_rows(ui.window(p.rows()))
    if not p.phase()["released"] and len(p.tasks) < TASKS:
        ui.action("slot", "Choose session slot", lambda v: m.update(workflow=positive(v, 4)), "Slot 1 to 4 for new steps")
        ui.action("step", "Add step", lambda v: p.add(v, slot), "Step for this session, up to 108 UTF-8 bytes")
    ui.open()
    ui.action("templates", "Plan templates")
    ui.action("phases", "Phases")
    ui.home()


def templates(ui):
    p, m = ui.p, ui.m
    ui.row("Plan library", "Save a self-contained phase of up to 12 tasks. Applying creates a new, unapproved draft.")
    tasks = p.rows()
    local = {task["n"]: i for i, task in enumerate(tasks)}
    library = m["templates"]
    for key, data in library.items():
        ui.row(key, f"{len(data)} tasks  /  " + ", ".join(item["pipeline"] for item in data))
    if (0 < len(tasks) <= 12 and len(library) < 8 and
            all(n in local for t in tasks for n in t["deps"])):
        def save(value):
            require(value not in library and len(value) <= 32)
            data = []
            for t in tasks:
                item = {key: t[key] for key in ("text", "criteria", "pipeline", "owner", "routes",
                                                "minutes", "rounds", "output")}
                data.append(dict(item, deps=[local[n] for n in t["deps"]]))
            library[value] = data
        ui.action("save", "Save selected phase", save, "Template name, up to 32 characters")
    if library and not p.has_free_phase() and len(m["phases"]) < PHASES and p.rows():
        def apply(value):
            require(value in library and len(p.tasks) + len(library[value]) <= TASKS)
            extend(p, value)
            base = len(p.tasks) + 1
            for item in library[value]:
                task = p.add(item["text"], literal=True)
                task.update(item)
                task["deps"] = [base + n for n in item["deps"]]
            p.goto("home")
        ui.action("apply", "Create phase from template", apply, "Template name")
    ui.action("designer", "Designer")
    ui.home()


def full_task(ui):
    p, m = ui.p, ui.m
    t = p.tasks[m["focus"]]
    state = t["state"]
    ui.row(f"#{t['n']}  {p.label(t)}", t["text"])
    ui.row("Acceptance", t["criteria"] or "Complete the requested task")
    ui.row("Depends on", numbers(t["deps"]))
    ui.row("Pipeline", t["pipeline"] + "  /  " + flow(p.stages(t)[1:]))
    ui.row("Assignment", "  →  ".join(route(p, t, k) for k in p.stages(t)))
    ui.row("Plan", f"{t['minutes']} minutes  /  Attempt {t['ordinal']}  /  Automatic limit {t['rounds']}"
           + ("  /  Output lock " + t["output"] if t["output"] else ""))
    if "admitted" in t:
        ui.row("Free mode", f"Added and approved at revision {t['admitted']}")
    if "moved_from" in t:
        ui.row("Worker choice", f"First assignment moved from slot {t['moved_from']} to slot {t['moved_to']}")
    elif p.alternate(t):
        ui.row("Worker choice", "Slot 2 or 3 can take the first assignment. Choose a slot to keep it fixed.")
    if t["reason"] or t["note"]:
        ui.row("Findings", t["reason"] or t["note"])
    issue = p.issue(t)
    if issue and state != "accepted":
        ui.row("Routing", issue)
    ui.view["graph"] = graph([p.tasks[n] for n in t["deps"]] + [t])
    draft = p.draft(t)
    if draft:
        ui.row("Message budget", f"{len((t['text'] + t['criteria']).encode())} of 108 UTF-8 bytes for task and acceptance")
        ui.row("Catalog", ", ".join(sorted(m["catalog"])))

        def edit(field, value):
            t[field] = value
            validate_task(t)

        def pipeline(value):
            require(value in m["catalog"])
            t["pipeline"] = value

        def links():
            m["links"] = t["deps"].copy()
            p.goto("links")

        ui.action("edit", "Edit task", lambda v: edit("text", v), "Replace the assignment")
        ui.action("criteria", "Set acceptance", lambda v: edit("criteria", "" if v == "-" else v),
                  "Acceptance criteria or - to clear")
        ui.action("pipeline", "Change pipeline", pipeline, "Name from the catalog")
        if candidates(p, t):
            ui.action("links", "Edit dependencies", links)
    else:
        ui.action("history", "Attempts and evidence")
    if state == "held" or (state == "queued" and t["index"] == 0):
        def assign(value):
            slot = positive(value, 4)
            require(slot not in m["unavailable"])
            t["owner"] = slot
            t.pop("automatic_slot", None)
            if not draft:
                require(not p.issue(t))
        ui.action("assign", "Assign work", assign, "Slot 1 Lead, 2 Worker A, 3 Worker B or 4 Reviewer")
        ui.action("settings", "Task settings")
    if state == "held" and not issue and t["ordinal"] < 10 and not m["error"]:
        def restart(value):
            retry(t, value)
            p.goto("task")
        ui.action("retry", "Authorize a new attempt", restart, "Correction for the worker, up to 32 UTF-8 bytes")
    if state == "gate":
        ui.action("waiting", "Review gate")
    if draft:
        def preview():
            m["preview"] = dict(index=0, ordinal=1, state="ready")
            p.goto("preview")
        ui.action("preview", "Preview workflow", preview)
    ui.home()


def settings(ui):
    p, m = ui.p, ui.m
    t = p.tasks[m["focus"]]
    ui.row(f"Task #{t['n']}", t["text"])
    ui.row("Assigned slots", "  /  ".join(route(p, t, k) for k in p.stages(t)))
    ui.row("Review, test and lead", "Use 0 for automatic assignment. The author cannot be their own independent reviewer.")
    ui.row("Output", t["output"] or "No lock. Equal output names serialize tasks until acceptance.")
    ui.row("Plan", f"{t['minutes']} minutes, {t['rounds']} attempts")
    if p.draft(t) or t["state"] == "held":
        def roles(value):
            require(re.fullmatch("[0-4] [0-4] [0-4]", value))
            t["routes"] = list(map(int, value.split()))
        ui.action("routes", "Set stage slots", roles, "Review, test and lead, e.g. 4 0 1")
    if p.draft(t):
        ui.action("minutes", "Estimate", lambda v: t.update(minutes=positive(v, 1440)), "Minutes from 1 to 1440")
        ui.action("rounds", "Set attempt limit", lambda v: t.update(rounds=positive(v, 5)), "Attempts, 1 to 5")
        ui.action("output", "Set output lock", lambda v: t.update(output="" if v == "-" else v),
                  "Exact shared resource name or - to clear")
        if t["n"] == len(p.tasks) and t["phase"] == len(m["phases"]):
            def remove(value):
                require(value == str(t["n"]))
                p.db.execute("DELETE FROM task WHERE number=?", (t["n"],))
                del p.tasks[t["n"]]
                m.update(focus=0)
                p.goto("home")
            ui.action("remove", "Remove last draft task", remove, f"Confirm by entering task number {t['n']}")
    ui.action("task", "Back to task")
    ui.home()


def candidates(p, task):
    return [t for t in p.tasks.values() if t["n"] < task["n"] and t["phase"] <= task["phase"]]


def links(ui):
    p, m = ui.p, ui.m
    task, deps = p.tasks[m["focus"]], m["links"]
    ui.row(f"Editing #{task['n']}", task["text"])
    ui.row("Saved", numbers(task["deps"]))
    ui.row("Preview", numbers(deps))
    ui.row("Choose prerequisites", "Up to eight earlier tasks from this phase or a previous one.")
    ui.view["graph"] = graph([p.tasks[n] for n in deps] + [dict(task, deps=deps)])
    for item in ui.window(candidates(p, task), 4):
        n = item["n"]
        ui.row(f"#{n}  Phase {item['phase']}", item["text"])
        if n in deps:
            ui.action(f"drop-{n}", f"Remove #{n}", lambda number=n: deps.remove(number))
        elif len(deps) < 8:
            ui.action(f"need-{n}", f"Require #{n}", lambda number=n: deps.append(number))
    if sorted(deps) != task["deps"]:
        def save():
            task["deps"] = sorted(m.pop("links"))
            p.goto("task")
        ui.action("save", "Save dependencies", save)
    ui.action("task", "Cancel")


def preview(ui):
    p, m = ui.p, ui.m
    task, cursor = p.tasks[m["focus"]], m["preview"]
    kinds = p.stages(task)
    ui.view["graph"] = stage_graph(p, task)
    ui.row("Simulation", "No sessions or builds run. Your task and its history stay unchanged.")
    ui.row(f"Task #{task['n']}", task["text"])
    if cursor["state"] == "ready":
        kind = kinds[cursor["index"]]
        ui.row(f"Attempt {cursor['ordinal']}", route(p, task, kind))
        if kind in GATES:
            ui.row("Evidence", {"build": "Operator ticket and SHA-256", "owner": "Manual SHA-256",
                                "decide": "Your decision"}[kind])
        else:
            item = dict(task, ordinal=cursor["ordinal"], note=cursor.get("note", ""))
            ui.row("Message", prompt(item, kind))

        def passed():
            cursor["index"] += 1
            if cursor["index"] == len(kinds):
                cursor["state"] = "accepted"

        def failed():
            if kind == "work" or cursor["ordinal"] >= task["rounds"]:
                cursor["state"] = "held"
            else:
                cursor.update(index=0, ordinal=cursor["ordinal"] + 1, note=kind + " declined")
        ui.action("pass", "Simulate pass", passed)
        ui.action("fail", "Simulate failure", failed)
        ui.action("block", "Simulate block", lambda: cursor.update(state="held"))
    else:
        ui.row("Outcome", cursor["state"].title())
    ui.action("task", "End preview")


def history(ui):
    p, m = ui.p, ui.m
    n = m["focus"]
    ui.row(f"Task #{n}", p.tasks[n]["text"])
    ui.row("Evidence", "Numeric reports come from the assigned session. Manual and broker results show the supplied digest.")
    rows = p.db.execute("""SELECT * FROM stage_run WHERE task=? AND kind!='start'
                           ORDER BY rowid LIMIT 8 OFFSET ?""", (n, m["page"] * PAGE)).fetchall()
    for r in rows[:PAGE]:
        name = p.role(r["slot"]) if r["slot"] else "Gate"
        outcome = r["result"] if r["result"] is not None else "Waiting"
        elapsed = f"{max(0, r['ended'] - r['started'])}s" if r["ended"] else "Pending"
        ui.row(f"{r['id']}  /  {r['state']}", f"{name}  /  {elapsed}  /  {outcome}  {r['evidence'] or ''}")
    if m["page"]:
        ui.action("prev", "Earlier runs", lambda: m.update(page=m["page"] - 1))
    if len(rows) > PAGE:
        ui.action("next", "Later runs", lambda: m.update(page=m["page"] + 1))
    ui.action("task", "Back to task")
    ui.home()


def workflow(ui):
    p = ui.p
    ui.summary()
    ui.row("Team", ui.m["name"])
    ui.row("Pending receipts", ", ".join(p.pending) or "None")
    ui.row("Runs", "Open a task for its attempts and evidence. Waiting shows build requests and held work.")
    ui.action("board", "Board and layers")
    ui.action("waiting", "Waiting for you")
    ui.action("profile", "Profile")
    ui.action("builds", "Tests and builds")
    ui.action("session", "Session Workflow")
    ui.action("members", "Members")
    ui.pause()
    ui.home()


def waiting(ui):
    p, m = ui.p, ui.m
    ui.summary()
    draft = [i for i, item in enumerate(m["phases"], 1) if not item["released"]]
    ui.row("Phases to approve", numbers(draft))
    gate = m["gate"]
    if gate:
        t, kind = p.tasks[gate["task"]], gate["kind"]
        ui.row(f"#{t['n']}  Attempt {gate['ordinal']}", t["text"])
        ui.row("Acceptance", t["criteria"] or "Complete the requested task")
        if kind == "build":
            ui.row("Trusted operator required", "Only the operator can attest this build. Verify the task and attempt first.")
            ui.row("Build ticket", gate["ticket"])
        elif kind == "owner":
            ui.row("Manual build", "Check the build output yourself. Record the SHA-256 digest of the evidence.")
            for key, label in (("pass", "Record passed build"), ("fail", "Record failed build")):
                def attest_manual(value, passed=key == "pass"):
                    require(re.fullmatch("[0-9a-f]{64}", value))
                    resolve_gate(p, passed, value)
                ui.action(key, label, attest_manual, "Evidence digest, 64 lowercase hex characters")
        else:
            ui.row("Review", "Check the work and the self-check before deciding.")
            ui.action("accept", "Accept this step", lambda: resolve_gate(p, True, "Owner accepted"))
            ui.action("return", "Return for correction", lambda: resolve_gate(p, False, "Owner returned"))
    for t in ui.window([t for t in p.tasks.values() if t["state"] == "held"], 4):
        ui.row(f"Held #{t['n']}", t["reason"])
    ui.open()
    ui.action("phases", "Phases")
    ui.action("workflow", "Workflow")
    ui.home()


def waves(p):
    depth, longest, chain = {}, {}, {}
    for task in sorted(p.tasks.values(), key=lambda t: (t["phase"], t["n"])):
        deps = set(task["deps"])
        if p.phase(task["phase"])["barrier"]:
            deps.update(t["n"] for t in p.tasks.values() if t["phase"] < task["phase"])
        n = task["n"]
        depth[n] = 1 + max((depth[d] for d in deps), default=0)
        predecessor = max(sorted(deps), key=longest.get, default=None)
        longest[n] = task["minutes"] + longest.get(predecessor, 0)
        chain[n] = chain.get(predecessor, []) + [n]
    tail = max(longest, key=longest.get, default=None)
    return depth, longest.get(tail, 0), chain.get(tail, [])


def board(ui):
    p, m = ui.p, ui.m
    ui.summary()
    depth, _, _ = waves(p)
    layers = m["screen"] == "layers"
    order = ("held", "gate", "running", "starting", "queued", "accepted")
    rows = list(p.tasks.values())
    rows.sort(key=lambda t: depth[t["n"]] if layers else order.index(t["state"]))
    ui.row("Layers" if layers else "Board", "All phases by dependency wave" if layers else "All phases by status")
    ui.task_rows(ui.window(rows), depth if layers else None)
    ui.open()
    if layers:
        ui.action("board", "Group by state")
    else:
        ui.action("layers", "Group by wave")
    ui.action("workflow", "Workflow")
    ui.home()


def profile(ui):
    p = ui.p
    depth, minutes, chain = waves(p)
    ui.row("Critical path", f"{minutes} min estimated, {max(depth.values(), default=0)} waves")
    ui.row("Dependency chain", numbers(chain))
    ui.row("Time accounting", "Elapsed seconds from reservation to result, including waiting. Estimates cover work only.")
    for slot in SLOTS:
        estimate = sum(t["minutes"] for t in p.tasks.values() if t["owner"] == slot)
        count, seconds = p.db.execute("""SELECT count(*),coalesce(sum(max(0,ended-started)),0)
            FROM stage_run WHERE slot=? AND kind!='start' AND ended IS NOT NULL""", (slot,)).fetchone()
        ui.row(p.role(slot), f"{estimate} min planned, {count} finished stages, {seconds}s elapsed")
    ui.action("layers", "Dependency waves")
    ui.action("workflow", "Workflow")
    ui.home()


def builds(ui):
    p, m = ui.p, ui.m
    ui.row("Evidence", "Tests use the assigned session. Builds need manual (owner) or external (build) evidence.")
    rows = p.db.execute("""SELECT * FROM stage_run WHERE kind IN ('test','owner','build','verify')
                           ORDER BY rowid LIMIT 9 OFFSET ?""", (m["page"] * 8,)).fetchall()
    if not rows:
        ui.row("No checks yet", "Choose code, solo, desktop or release in a draft task.")
    for row in rows[:8]:
        ui.row(row["id"] + "  /  " + row["state"], row["evidence"] or row["result"] or "Pending")
    if m["page"]:
        ui.action("prev", "Earlier checks", lambda: m.update(page=m["page"] - 1))
    if len(rows) > 8:
        ui.action("next", "Later checks", lambda: m.update(page=m["page"] + 1))
    ui.open()
    ui.action("waiting", "Waiting for you")
    ui.action("workflow", "Workflow")
    ui.home()


def member(p, event):
    selection, handle = event.get("selection"), event.get("member")
    m = p.meta
    slot = next((i for i in m["bound"] if m["sessions"][str(i)] == handle), None)
    if event.get("surface") != "tab" or not valid_id(selection) or not valid_id(handle) or slot is None:
        ui = Page(p, "WhiteWh Teams")
        ui.row("Member unavailable", "Open a member from the Sessions group after their first confirmed result.")
        return ui
    ui = Page(p, "WhiteWh Teams / " + p.role(slot))
    ui.summary()
    ui.row(f"Slot {slot}", m["name"] + "  /  " + ROLES[slot - 1])
    order = ("running", "starting", "gate", "held", "queued", "accepted")
    tasks = [t for t in p.tasks.values() if any(executor(t, k) == slot for k in p.stages(t))]
    tasks.sort(key=lambda t: (order.index(t["state"]), -t["n"] if t["state"] == "accepted" else t["n"]))
    ui.task_rows(tasks[:6])
    suffix = "." + selection
    for t in tasks[:4]:
        n = t["n"]
        if p.draft(t) and t["owner"] == slot and candidates(p, t):
            def dependencies(value, task=t):
                task["deps"] = p.dependencies(task, value)
            ui.action(f"links-{n}" + suffix, f"Set links for #{n}", dependencies,
                      "Earlier task numbers, e.g. 1,2 or none")
    if len(p.tasks) < TASKS and not p.phase()["released"]:
        ui.row("Session workflow", f"Add a draft step in phase {m['selected']}. Approve it on the team page.")
        ui.action(f"step-{slot}" + suffix, "Add step for this session", lambda v: p.add(v, slot),
                  "Work and self-check, up to 108 UTF-8 bytes")
    return ui


PAGES = {
    "home": ("Plan", plan), "phases": ("Phases", phases), "designer": ("Designer", designer),
    "members": ("Members", members), "catalog": ("Pipelines", catalog), "palette": ("New pipeline", palette),
    "session": ("Session Workflow", session), "templates": ("Templates", templates),
    "task": ("Task", full_task), "settings": ("Task settings", settings), "links": ("Dependencies", links),
    "preview": ("Preview", preview), "history": ("Attempts", history), "workflow": ("Workflow", workflow),
    "waiting": ("Waiting for you", waiting), "board": ("Board", board), "layers": ("Layers", board),
    "profile": ("Profile", profile), "builds": ("Tests and builds", builds),
}


def page(p, event):
    if event.get("surface") != "page" or event.get("selection", False) is not None or "member" in event:
        return member(p, event)
    title, render = PAGES[p.meta["screen"]]
    ui = Page(p, p.meta["name"] + " / " + title)
    render(ui)
    return ui


def view(path, event):
    with store(path) as db:
        return page(Project(db), event).view


def submit(p, event):
    if type(event.get("revision")) is not int or event["revision"] != p.meta["revision"]:
        return "stale"
    ui = page(p, event)
    key = event.get("id")
    item = next((a for a in ui.view["actions"] if a["id"] == key), None)
    require(item and ("input" in item) == ("value" in event))
    if "input" in item:
        require(plain(event["value"]))
        ui.actions[key](event["value"])
    else:
        ui.actions[key]()
    return "applied"
