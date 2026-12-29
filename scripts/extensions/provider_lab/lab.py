"""An offline, single-authority model. No process, IPC or network effects."""

from dataclasses import dataclass
import hashlib
import json
import re
import secrets
import sqlite3
from typing import Optional

# Each operation has its own (major, minor), independent of the app release.
VERSIONS = {key: (1, 0) for key in ("targets", "start", "send", "interrupt")}
VERSIONS["events"] = VERSIONS["snapshot"] = (1, 1)  # Optional lifecycle observations.
VERSIONS["receipt"] = (2, 0)  # Requires the complete original request.
EFFECTS = ("start", "send", "interrupt")
FIELDS = {
    "targets": (), "snapshot": (), "events": ("after",),
    "start": ("id", "target"), "send": ("id", "session", "text"),
    "interrupt": ("id", "session", "expected"),
}
WINDOW, PAGE = 16, 5


def opaque():
    return secrets.token_hex(16)


@dataclass(frozen=True)
class Review:
    """The host supplies this model for a single trust decision."""

    package: str
    digest: str
    project: str
    # Each tuple names a computer and a synthetic account on that computer.
    targets: tuple
    operations: tuple
    parallel: int
    per_hour: int
    expires: Optional[int] = None  # Until disabled unless a deadline was chosen.


def negotiate(requirements):
    for name, (major, minor) in requirements.items():
        if (name not in VERSIONS or type(major) is not int or type(minor) is not int
                or major != VERSIONS[name][0] or not 0 <= minor <= VERSIONS[name][1]):
            raise ValueError("incompatible operation")
    return tuple(sorted(requirements))


def refused(reason):
    return {"status": "refused", "reason": reason}


def valid_id(value):
    return isinstance(value, str) and re.fullmatch(r"[a-z0-9.-]{1,64}", value)


def valid_request(req):
    if not isinstance(req, dict):
        return False
    # Unwrap once. A receipt must describe a complete effect, never another read.
    if req.get("op") == "receipt":
        if set(req) != {"op", "request"}:
            return False
        req = req["request"]
        if not isinstance(req, dict) or req.get("op") not in EFFECTS:
            return False
    op = req.get("op")
    if not isinstance(op, str) or op not in FIELDS or set(req) != {"op", *FIELDS[op]}:
        return False
    for key in FIELDS[op]:
        value = req[key]
        if key == "after":
            if type(value) is not int or not 0 <= value < 2**63:
                return False
        elif key in ("id", "expected"):
            if not valid_id(value):
                return False
        elif key == "text":
            if not isinstance(value, str) or not 0 < len(value) <= 256:
                return False
            try:
                if len(value.encode()) > 256:
                    return False
            except UnicodeEncodeError:
                return False
        elif not isinstance(value, str) or not re.fullmatch("[0-9a-f]{32}", value):
            return False
    return True


SCHEMA = """
CREATE TABLE IF NOT EXISTS grants (
  generation TEXT PRIMARY KEY, package TEXT NOT NULL, digest TEXT NOT NULL,
  project TEXT NOT NULL, ops TEXT NOT NULL, parallel INTEGER, hourly INTEGER,
  expiry INTEGER, disabled INTEGER DEFAULT 0, cursor INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS targets (
  handle TEXT PRIMARY KEY, gen TEXT, machine TEXT, account TEXT, fenced INTEGER DEFAULT 0
);
CREATE INDEX IF NOT EXISTS bindings ON targets(gen);
CREATE TABLE IF NOT EXISTS sessions (
  handle TEXT PRIMARY KEY, gen TEXT, target TEXT, active TEXT, pending TEXT, live INTEGER DEFAULT 1
);
CREATE INDEX IF NOT EXISTS live_sessions ON sessions(gen, live);
CREATE TABLE IF NOT EXISTS requests (
  gen TEXT, id TEXT, input TEXT, op TEXT, session TEXT, at INTEGER,
  status TEXT, result INTEGER, cancelled INTEGER DEFAULT 0, late_result INTEGER,
  PRIMARY KEY(gen, id)
);
CREATE INDEX IF NOT EXISTS usage ON requests(gen, at);
CREATE INDEX IF NOT EXISTS unresolved ON requests(gen) WHERE status='unknown';
CREATE TABLE IF NOT EXISTS owner_effects (
  gen TEXT, id TEXT, input TEXT, op TEXT, session TEXT, target TEXT, expected TEXT,
  PRIMARY KEY(gen, id)
);
CREATE TABLE IF NOT EXISTS observations (
  session TEXT PRIMARY KEY, id TEXT, seq INTEGER, kind TEXT, turn TEXT, attention INTEGER
);
CREATE TABLE IF NOT EXISTS events (
  gen TEXT, seq INTEGER, kind TEXT, session TEXT, id TEXT, PRIMARY KEY(gen, seq)
);
CREATE TABLE IF NOT EXISTS offline (machine TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS clock (id INTEGER PRIMARY KEY, now INTEGER);
INSERT OR IGNORE INTO clock VALUES(1, 0);
"""

# Only the operator sees pending handles. No message bodies or account names.
RESERVATION = """
SELECT r.rowid AS seq,r.id,r.op,r.session,s.target,r.input AS digest,r.at
FROM requests r JOIN sessions s ON s.gen=r.gen AND s.handle=r.session
WHERE r.gen=?
"""


class Interrupted(Exception):
    """Simulated loss of the host reply, never a request to repeat an effect."""


class Lab:
    def __init__(self, path):
        self.db = sqlite3.connect(path)
        self.db.row_factory = sqlite3.Row
        self.db.executescript(SCHEMA)
        # Older ledgers have confirmed requests that must survive this upgrade.
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            if not self.row("SELECT 1 FROM pragma_table_info('requests') WHERE name='late_result'"):
                self.db.execute("ALTER TABLE requests ADD COLUMN late_result INTEGER")
        self.crash = None

    def close(self):
        self.db.close()

    def row(self, sql, *args):
        return self.db.execute(sql, args).fetchone()

    @property
    def now(self):
        return self.row("SELECT now FROM clock")[0]

    def partition(self, machine, offline=True):
        with self.db:
            if offline:
                self.db.execute("INSERT OR IGNORE INTO offline VALUES(?)", (machine,))
            else:
                self.db.execute("DELETE FROM offline WHERE machine=?", (machine,))

    def advance(self, seconds):
        if type(seconds) is not int or seconds < 0:
            raise ValueError("invalid clock")
        with self.db:
            self.db.execute("UPDATE clock SET now=now+?", (seconds,))

    def trust(self, review, *, on_grant=None):
        """Operator only. Every decision creates a fresh immutable installation."""
        r = review
        if not (re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+", r.package)
                and re.fullmatch("[a-f0-9]{64}", r.digest) and r.project
                and 0 < len(r.targets) <= 8 and len(set(r.targets)) == len(r.targets)
                and all(machine and account for machine, account in r.targets)
                and set(r.operations) <= VERSIONS.keys()
                and all(type(i) is int for i in (r.parallel, r.per_hour))
                and 1 <= r.parallel <= 16 and 1 <= r.per_hour <= 10000
                and (r.expires is None or (type(r.expires) is int and self.now < r.expires < 2**63))):
            raise ValueError("invalid review")
        gen = opaque()
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            if self.row("SELECT 1 FROM grants WHERE package=? AND project=? "
                        "AND (disabled=0 OR EXISTS (SELECT 1 FROM targets WHERE "
                        "gen=generation AND fenced=0))",
                        r.package, r.project):
                raise ValueError("disable the existing installation first")
            self.db.execute("INSERT INTO grants VALUES(?,?,?,?,?,?,?,?,0,0)",
                            (gen, r.package, r.digest, r.project, json.dumps(r.operations),
                             r.parallel, r.per_hour, r.expires))
            for machine, account in r.targets:
                self.db.execute("INSERT INTO targets VALUES(?,?,?,?,0)",
                                (opaque(), gen, machine, account))
            if on_grant is not None:
                on_grant(gen)
        return gen

    def revoke(self, gen, *, guard=None):
        """An unreachable owner keeps acknowledgement pending. Repeat to poll."""
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            if guard is not None:
                guard()
            if not self.db.execute("UPDATE grants SET disabled=1 WHERE generation=?", (gen,)).rowcount:
                return "missing"
            self.db.execute("UPDATE targets SET fenced=1 WHERE gen=? AND machine NOT IN "
                            "(SELECT machine FROM offline)", (gen,))
            pending = self.row("SELECT 1 FROM targets WHERE gen=? AND fenced=0", gen)
            return "pending" if pending else "revoked"

    def _emit(self, gen, kind, session, rid):
        # The operator can still reconcile an earlier reservation. Its proof
        # belongs in the ledger even when the provider cursor is frozen.
        if not self.active(gen):
            return
        self.db.execute("UPDATE grants SET cursor=cursor+1 WHERE generation=?", (gen,))
        cursor = self.row("SELECT cursor FROM grants WHERE generation=?", gen)[0]
        self.db.execute("INSERT INTO events VALUES(?,?,?,?,?)", (gen, cursor, kind, session, rid))
        self.db.execute("DELETE FROM events WHERE gen=? AND seq<=?", (gen, cursor - WINDOW))

    def _read(self, gen, cursor, req):
        op = req["op"]
        if op == "targets":
            return {"targets": [r[0] for r in self.db.execute(
                "SELECT handle FROM targets WHERE gen=? ORDER BY rowid", (gen,))]}
        if op == "snapshot":
            rows = self.db.execute(
                "SELECT s.handle,s.active,o.turn,o.attention FROM sessions s "
                "LEFT JOIN observations o ON o.session=s.handle AND o.id=s.active "
                "WHERE s.gen=? AND s.live=1 AND s.pending IS NULL", (gen,))
            sessions = []
            for handle, active, turn, attention in rows:
                item = {"handle": handle, "active": active}
                if turn is not None:
                    item["status"] = {"turn": turn, "attention": bool(attention)}
                sessions.append(item)
            return {"cursor": cursor, "sessions": sessions}
        after = req["after"]
        if after > cursor or after < cursor - WINDOW:
            return {"gap": True}
        rows = self.db.execute("SELECT seq,kind,session,id FROM events WHERE gen=? "
                               "AND seq>? ORDER BY seq LIMIT ?", (gen, after, PAGE)).fetchall()
        return {"gap": False, "events": [dict(r) for r in rows],
                "cursor": rows[-1]["seq"] if rows else after}

    def _receipt(self, gen, rid, digest, *, details):
        record = self.row("SELECT * FROM requests WHERE gen=? AND id=?", gen, rid)
        if not record:
            return {"status": "absent"}
        if record["input"] != digest:
            return refused("conflict")
        if record["status"] != "confirmed":
            return {"status": "unknown"}
        reply = {"status": "confirmed"}
        if record["op"] == "start":
            reply["session"] = record["session"]
        if details and record["result"] is not None:
            reply["result"] = record["result"]
        if details and record["cancelled"]:
            reply["cancelled"] = True
        return reply

    def connect(self, gen):
        """The harness selects the installation. Messages cannot override it."""
        return lambda request: self._call(gen, request)

    def active(self, gen):
        return self.row("SELECT * FROM grants WHERE generation=? AND disabled=0 "
                        "AND (expiry IS NULL OR expiry>?)", gen, self.now)

    def _call(self, gen, req):
        if not valid_request(req):
            return refused("input")
        op = req["op"]
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            g = self.active(gen)
            if not g:
                return refused("disabled")
            if op not in json.loads(g["ops"]):
                return refused("scope")
            lookup = op == "receipt"
            if not lookup and op not in EFFECTS:
                return self._read(gen, g["cursor"], req)
            effect = req["request"] if lookup else req
            rid = effect["id"]
            digest = hashlib.sha256(json.dumps(effect, sort_keys=True).encode()).hexdigest()
            previous = self._receipt(gen, rid, digest, details=lookup)
            if lookup or previous["status"] != "absent":
                return previous
            if op == "start":
                target = req["target"]
                session = opaque()
                live = self.row("SELECT count(*) FROM sessions WHERE gen=? AND live=1", gen)[0]
                if live >= g["parallel"]:
                    return refused("parallel")
            else:
                session = req["session"]
                current = self.row("SELECT * FROM sessions WHERE gen=? AND handle=? AND live=1",
                                   gen, session)
                if not current:
                    return refused("session")
                if current["pending"]:
                    return refused("unsettled")
                if op == "interrupt" and current["active"] != req["expected"]:
                    return refused("stale")
                if op == "send" and current["active"]:
                    return refused("busy")
                target = current["target"]
            binding = self.row("SELECT * FROM targets WHERE gen=? AND handle=? AND fenced=0",
                               gen, target)
            if not binding or self.row("SELECT 1 FROM offline WHERE machine=?", binding["machine"]):
                return refused("target")
            if self.row("SELECT count(*) FROM requests WHERE gen=? AND at>?",
                        gen, self.now - 3600)[0] >= g["hourly"]:
                return refused("hourly")
            # This commit admits the operation. Later revocation stops new admissions.
            self.db.execute("INSERT INTO requests(gen,id,input,op,session,at,status) "
                            "VALUES(?,?,?,?,?,?,'unknown')",
                            (gen, rid, digest, op, session, self.now))
            if op == "start":
                self.db.execute("INSERT INTO sessions VALUES(?,?,?,NULL,?,1)",
                                (session, gen, target, rid))
            else:
                self.db.execute("UPDATE sessions SET pending=? WHERE handle=?", (rid, session))
        self._stop("reserved")
        # This is the entire simulated effect. Only the owner writes this proof,
        # in the same commit, independent of the short-lived event window.
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            if not self.row("SELECT 1 FROM requests WHERE gen=? AND id=? AND status='unknown'",
                            gen, rid):
                return self._receipt(gen, rid, digest, details=False)
            self.db.execute("INSERT INTO owner_effects VALUES(?,?,?,?,?,?,?)",
                            (gen, rid, digest, op, session, target, req.get("expected")))
            self._emit(gen, op, session, rid)
        self._stop("executed")
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            self._confirm(gen, rid)
        self._stop("confirmed")
        return self._receipt(gen, rid, digest, details=False)

    def _confirm(self, gen, rid):
        """Under the admission lock, settle only the exact pending reservation."""
        proof = self.row(
            "SELECT r.op,r.session,e.expected FROM requests r "
            "JOIN owner_effects e ON e.gen=r.gen AND e.id=r.id AND e.input=r.input "
            "AND e.op=r.op AND e.session=r.session "
            "JOIN sessions s ON s.gen=r.gen AND s.handle=r.session AND s.target=e.target "
            "AND s.live=1 AND s.pending=r.id AND s.active IS e.expected "
            "WHERE r.gen=? AND r.id=? AND r.status='unknown'", gen, rid)
        if not proof:
            return False
        op, session, expected = proof
        if op == "send":
            self.db.execute("UPDATE sessions SET active=? WHERE handle=?", (rid, session))
        elif op == "interrupt":
            self._cancel(gen, session, expected)
        self.db.execute("UPDATE sessions SET pending=NULL WHERE handle=?", (session,))
        self.db.execute("UPDATE requests SET status='confirmed' WHERE gen=? AND id=?", (gen, rid))
        self.db.execute("DELETE FROM owner_effects WHERE gen=? AND id=?", (gen, rid))
        return True

    def unresolved(self, gen, before=None):
        """Operator page, newest reservations first. New admissions stay ahead of the cursor."""
        if before is not None and (type(before) is not int or not 1 <= before < 2**63):
            raise ValueError("invalid cursor")
        # The disposable ledger never prunes or reuses a request.
        rows = self.db.execute(
            RESERVATION + " AND r.status='unknown' AND r.rowid<=? ORDER BY r.rowid DESC LIMIT ?",
            (gen, 2**63 - 1 if before is None else before - 1, PAGE + 1)).fetchall()
        return {"requests": [dict(row) for row in rows[:PAGE]],
                "before": rows[PAGE - 1]["seq"] if len(rows) > PAGE else None}

    def reconcile(self, gen, item):
        """Operator only. Evidence comes from the simulated owner, never the caller."""
        return self._resolve(gen, item, abandon=False)

    def abandon(self, gen, item):
        """Operator only. Retire this handle permanently without claiming an outcome."""
        return self._resolve(gen, item, abandon=True)

    def _resolve(self, gen, item, *, abandon):
        if (type(item) is not dict or not valid_id(item.get("id"))
                or type(item.get("seq")) is not int or type(item.get("at")) is not int):
            return refused("input")
        rid = item["id"]
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            row = self.row(RESERVATION + " AND r.id=?", gen, rid)
            if not row or dict(row) != item:
                return refused("stale")
            status = self.row("SELECT status FROM requests WHERE gen=? AND id=?", gen, rid)[0]
            if status != "unknown":
                return {"status": status}
            if abandon:
                if not self.db.execute(
                        "UPDATE sessions SET live=0,active=NULL,pending=NULL "
                        "WHERE gen=? AND handle=? AND live=1 AND pending=?",
                        (gen, row["session"], rid)).rowcount:
                    return refused("stale")
                self.db.execute("UPDATE requests SET status='abandoned' WHERE gen=? AND id=?",
                                (gen, rid))
                self.db.execute("DELETE FROM observations WHERE session=?", (row["session"],))
                self._emit(gen, "abandon", row["session"], rid)
                return {"status": "abandoned"}
            if self._confirm(gen, rid):
                self._emit(gen, "reconciled", row["session"], rid)
                return {"status": "confirmed"}
            return {"status": "unknown"}

    def _stop(self, phase):
        if self.crash == phase:
            self.crash = None
            raise Interrupted(phase)

    def _cancel(self, gen, session, rid):
        self.db.execute("UPDATE requests SET cancelled=1 WHERE gen=? AND id=?", (gen, rid))
        self.db.execute("UPDATE sessions SET active=NULL WHERE handle=?", (session,))
        self.db.execute("DELETE FROM observations WHERE session=?", (session,))

    def observe(self, gen, session, rid, seq, kind):
        """Trusted owner telemetry for an active send. No prompt or result authority."""
        if (not valid_id(rid) or not isinstance(session, str) or not isinstance(gen, str)
                or type(seq) is not int or not 1 <= seq < 2**63
                or kind not in ("turn_started", "turn_ended", "attention", "attention_cleared")):
            return False
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            if not self.row("SELECT 1 FROM sessions WHERE gen=? AND handle=? AND active=? "
                            "AND pending IS NULL AND live=1", gen, session, rid):
                return False
            last = self.row("SELECT * FROM observations WHERE session=? AND id=?", session, rid)
            if last and seq == last["seq"]:
                return kind == last["kind"]
            if seq != (last["seq"] + 1 if last else 1):
                return False
            turn = last["turn"] if last else "unknown"
            attention = last["attention"] if last else False
            if kind in ("turn_started", "turn_ended"):
                turn = "running" if kind == "turn_started" else "ended"
            else:
                attention = kind == "attention"
            self.db.execute("INSERT OR REPLACE INTO observations VALUES(?,?,?,?,?,?)",
                            (session, rid, seq, kind, turn, attention))
            self._emit(gen, kind, session, rid)
            return True

    def result(self, gen, session, rid, code):
        """A trusted fixture can repeat an accepted result, even after revocation."""
        if type(code) is not int or not 1 <= code <= 255:
            return False
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            row = self.row("SELECT * FROM requests WHERE gen=? AND session=? AND id=? "
                           "AND op='send' AND status='confirmed' AND cancelled=0", gen, session, rid)
            if not row:
                return False
            if row["result"] is not None:
                return row["result"] == code
            target = self.row("SELECT t.fenced FROM sessions s JOIN targets t "
                              "ON t.gen=s.gen AND t.handle=s.target "
                              "WHERE s.gen=? AND s.handle=? AND s.live=1 "
                              "AND s.pending IS NULL AND s.active=?", gen, session, rid)
            if not target or row["late_result"] is not None:
                return False
            if target["fenced"] or not self.active(gen):
                # The send was admitted earlier. Keep the first late code for
                # the operator without completing work or notifying a provider.
                self.db.execute("UPDATE requests SET late_result=? WHERE gen=? AND id=?",
                                (code, gen, rid))
                return False
            self.db.execute("UPDATE sessions SET active=NULL WHERE handle=?", (session,))
            self.db.execute("UPDATE requests SET result=? WHERE gen=? AND id=?", (code, gen, rid))
            self.db.execute("DELETE FROM observations WHERE session=?", (session,))
            self._emit(gen, "result", session, rid)
        return True

    def exit(self, gen, session):
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            current = self.row("SELECT active FROM sessions WHERE gen=? AND handle=? "
                               "AND live=1 AND pending IS NULL", gen, session)
            if not current:
                return False
            if current["active"]:
                self._cancel(gen, session, current["active"])
            self.db.execute("UPDATE sessions SET live=0 WHERE handle=?", (session,))
            self._emit(gen, "exit", session, current["active"])
        return True
