"""Trusted session operator. The package only receives the bounded call port.

One private installation directory, one issuer of new effects. Remote machines
own the agent and result evidence. Never give a package access to this process,
directory, CLI or owner credentials. Only the operator can install or revoke.
"""
from contextlib import closing, contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import sqlite3
import stat
import subprocess
import tempfile
import time
import uuid

if __package__:
    from . import channel, lab
else:
    import channel
    import lab


def _check(condition, reason):
    if not condition:
        raise ValueError(reason)


def _uuid():
    return str(uuid.uuid4())


def _id(value):
    if not isinstance(value, str):
        return False
    try:
        parsed = uuid.UUID(value)
    except ValueError:
        return False
    return parsed.int != 0 and str(parsed) == value


def _bytes(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def _hash(data):
    return hashlib.sha256(data).hexdigest()


def _scope(review):
    _check(set(review) == {"package", "project", "sha256", "expires", "limit", "targets"}
           and lab.valid_id(review["package"]) and _id(review["project"])
           and re.fullmatch("[0-9a-f]{64}", review["sha256"])
           and type(review["expires"]) is int and time.time() < review["expires"] <= time.time()+86400
           and type(review["limit"]) is int and 1 <= review["limit"] <= 10000
           and isinstance(review["targets"], list) and 1 <= len(review["targets"]) <= 8,
           "invalid approval")
    owners = {}
    targets = {}
    for entry in review["targets"]:
        machine = entry["machine"]
        alias = entry.get("alias")
        _check(set(entry) <= {"machine", "alias", "slots"} and _id(machine)
               and (alias is None or re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", alias))
               and owners.setdefault(machine, alias) == alias
               and isinstance(entry["slots"], list) and 1 <= len(entry["slots"]) <= 8,
               "invalid destination")
        for slot in entry["slots"]:
            _check(set(slot) <= {"agent", "folder", "model", "account"}
                   and slot["agent"] in ("codex", "claude")
                   and Path(slot["folder"]).is_absolute() and ".." not in Path(slot["folder"]).parts
                   and slot["folder"].isprintable()
                   and all(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}", slot[k])
                           for k in ("account", "model") if k in slot), "invalid launch slot")
        targets[lab.opaque()] = entry
    return targets, owners


SCHEMA = """
CREATE TABLE installation(generation TEXT PRIMARY KEY, digest TEXT, expires INTEGER,
                          budget INTEGER, targets BLOB, state TEXT, program BLOB);
CREATE TABLE owners(machine TEXT PRIMARY KEY, alias TEXT, approval BLOB, grant_id TEXT,
                    attempted INTEGER NOT NULL DEFAULT 0, closed INTEGER NOT NULL DEFAULT 0);
CREATE TABLE effects(
 seq INTEGER PRIMARY KEY, id TEXT UNIQUE, op TEXT, body BLOB, request TEXT UNIQUE,
 target TEXT, slot INTEGER, handle TEXT, state TEXT, name TEXT, origin BLOB,
 wire BLOB, result INTEGER, stamp INTEGER, problem TEXT, delivery TEXT);
CREATE UNIQUE INDEX one_start ON effects(handle) WHERE op='start';
CREATE UNIQUE INDEX one_slot ON effects(target,slot) WHERE op='start';
CREATE UNIQUE INDEX one_pending ON effects(handle) WHERE op='send' AND result IS NULL AND state!='refused';
CREATE INDEX queued ON effects(state,seq);
CREATE INDEX waiting ON effects(seq) WHERE op='send' AND result IS NULL AND state!='refused';
"""


def _private(path):
    info = path.lstat()
    _check(info.st_uid == os.geteuid() and not info.st_mode & 0o077 and
           (stat.S_ISDIR(info.st_mode) if path.is_dir() else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1), "private operator storage required")


def _open(root):
    _private(root)
    path = root / "operator.db"
    _private(path)
    db = sqlite3.connect(path.as_uri() + "?mode=rw", uri=True, timeout=2)
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA trusted_schema=OFF")
    db.execute("PRAGMA synchronous=FULL")
    return db


class Host:
    @classmethod
    def install(cls, root, program, review, *, cli):
        """Trusted caller has approved this exact review. Never called by a worker."""
        root = Path(root).absolute()
        targets, owners = _scope(review)
        with Path(program).open("rb") as source:
            code = source.read(65537)
        _check(0 < len(code) <= 65536 and _hash(code) == review["sha256"], "unapproved program")
        root.mkdir(mode=0o700)
        (root / "operator.db").touch(mode=0o600, exist_ok=False)
        generation = _uuid()
        with closing(_open(root)) as db, db:
            db.executescript(SCHEMA)
            db.execute("INSERT INTO installation VALUES(?,?,?,?,?,'enrolling',?)",
                       (generation, review["sha256"], review["expires"], review["limit"],
                        _bytes(list(targets.items())), code))
            for machine, alias in owners.items():
                grant = {k: review[k] for k in ("package", "project", "sha256", "expires", "limit")}
                grant.update(key=_uuid(), generation=generation)
                db.execute("INSERT INTO owners(machine,alias,approval) VALUES(?,?,?)",
                           (machine, alias, _bytes(grant)))
        host = cls(root, cli=cli)
        try:
            host.enroll()
            return host
        except BaseException:
            host.close()
            raise

    def __init__(self, root, *, cli):
        self.root = Path(root).absolute()
        self.cli = str(cli)
        _check(Path(cli).is_absolute(), "use an absolute CLI path")
        self.db = _open(self.root)
        try:
            row = self.db.execute("SELECT * FROM installation").fetchone()
            self.generation = row["generation"]
            self.targets = dict(json.loads(row["targets"]))
            self._until = time.monotonic() + (row["expires"] - time.time())
        except BaseException:
            self.db.close()
            raise

    def close(self):
        self.db.close()

    @contextmanager
    def _lock(self, seconds=0):
        fd = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            deadline = time.monotonic() + seconds
            while True:
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise
                    time.sleep(.05)
            yield
        finally:
            os.close(fd)

    def _run(self, argv, stdin):
        result = subprocess.run(argv, input=stdin or b"", capture_output=True, timeout=30)
        if result.returncode or len(result.stdout) > 2**20:
            raise RuntimeError("owner CLI refused or returned oversized output")
        return result.stdout

    def _call(self, machine, args, data=None, *, plain=False):
        owner = self.db.execute("SELECT alias FROM owners WHERE machine=?", (machine,)).fetchone()
        alias = owner[0]
        if args[:2] == ["extension", "provider"]:
            if alias:
                # The inbox is a local CLI command. The registered SSH host
                # key and machine ID must both match before it can read stdin.
                command = ('"$HOME/.local/bin/hgs" --expect-machine ' + machine +
                           ' version </dev/null >/dev/null && exec "$HOME/.local/bin/hgs" ' + shlex.join(args))
                argv = ["/usr/bin/ssh", "-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
                        "-oConnectTimeout=6", alias, command]
            else:
                argv = [self.cli, *args]
        else:
            argv = [self.cli, *(["@"+alias] if alias else []), "--expect-machine", machine, *args]
        raw = self._run(argv, data)
        if plain:
            return raw.decode()
        reply = json.loads(raw)
        if not isinstance(reply, dict):
            raise RuntimeError("expected an owner response object")
        return reply

    def _provider(self, machine, op, data):
        return self._call(machine, ["extension", "provider", op, "--json"], _bytes(data))

    def _owner(self, machine):
        row = self.db.execute("SELECT * FROM owners WHERE machine=?", (machine,)).fetchone()
        return dict(grant=row["grant_id"], key=json.loads(row["approval"])["key"])

    def _status(self):
        return self.db.execute("SELECT state FROM installation").fetchone()[0]

    def _grant(self, row):
        data = json.loads(row["approval"])
        if row["alias"] is None:
            self._call(row["machine"], ["version"], plain=True)
        with self.db:
            self.db.execute("UPDATE owners SET attempted=1 WHERE machine=?", (row["machine"],))
        reply = self._provider(row["machine"], "grant", data)
        _check(reply["owner"] == row["machine"] and reply["key"] == data["key"]
               and _id(reply["grant"]), "wrong result owner")
        with self.db:
            self.db.execute("UPDATE owners SET grant_id=? WHERE machine=?", (reply["grant"], row["machine"]))

    def enroll(self):
        """Resume an interrupted enrollment only with its original, saved keys."""
        with self._lock():
            _check(self._status() == "enrolling", "enrollment closed")
            for row in self.db.execute("SELECT * FROM owners WHERE grant_id IS NULL").fetchall():
                self._grant(row)
            with self.db:
                self.db.execute("UPDATE installation SET state='active' WHERE state='enrolling'")
            self._require()

    def active(self, generation):
        row = self.db.execute("SELECT digest,expires,state FROM installation WHERE generation=?",
                              (generation,)).fetchone()
        if row and row["state"] == "active":
            if time.time() < row["expires"] and time.monotonic() < self._until:
                return dict(digest=row["digest"])
            self.db.execute("UPDATE installation SET state='expired' WHERE state='active'")
            self.db.commit()
        return None

    def _require(self):
        _check(self.active(self.generation), "inactive installation")

    def revoke(self):
        # Fence the only sender first. A disconnected result owner leaves
        # closure pending. Never grant another step during reconciliation.
        with self.db:
            self.db.execute("UPDATE installation SET state='closing' WHERE state IN ('active','expired','enrolling')")
        with self._lock(seconds=4):
            if self._status() in ("removed", "revoked"):
                return
            for row in self.db.execute("SELECT * FROM owners WHERE attempted=1 AND closed=0").fetchall():
                machine = row["machine"]
                if not row["grant_id"]:
                    if time.time() >= json.loads(row["approval"])["expires"]:
                        with self.db:
                            self.db.execute("UPDATE owners SET closed=1 WHERE machine=?", (machine,))
                        continue
                    self._grant(row)
                _check(self._provider(machine, "revoke", self._owner(machine)) == {"status": "revoked"},
                       "unverified revocation")
                with self.db:
                    self.db.execute("UPDATE owners SET closed=1 WHERE machine=?", (machine,))
            with self.db:
                self.db.execute("UPDATE installation SET state='revoked'")

    def remove(self):
        """Uninstall the executable, retaining frozen user state and receipts."""
        self.revoke()
        with self._lock(), self.db:
            self.db.execute("UPDATE installation SET state='removed',program=NULL")
            self.db.execute("UPDATE owners SET approval=NULL")
            self.db.execute("UPDATE effects SET wire=NULL")

    def step(self):
        with self._lock(), tempfile.TemporaryDirectory() as tmp:
            self._require()
            fixture = Path(tmp)/"program.py"
            fixture.write_bytes(self.db.execute("SELECT program FROM installation").fetchone()[0])
            with closing(channel.Worker(self, Path(tmp), self.generation, fixture, True,
                                        state_dir=self.root / "data")) as worker:
                return worker.step(self, [], native=True)

    def connect(self, generation):
        def dispatch(q):
            if not self.active(generation):
                return lab.refused("inactive")
            if not lab.valid_request(q):
                return lab.refused("invalid")
            if q["op"] == "targets":
                return {"targets": list(self.targets)}
            if q["op"] not in ("start", "send", "receipt"):
                return lab.refused("permission")
            effect = q.get("request", q)
            with self.db:
                self.db.execute("BEGIN IMMEDIATE")
                if not self.active(generation):
                    return lab.refused("inactive")
                prior = self.db.execute("SELECT * FROM effects WHERE id=?", (effect["id"],)).fetchone()
                if prior:
                    if prior["body"] != _bytes(effect):
                        return lab.refused("conflict")
                    if prior["state"] == "refused":
                        return lab.refused("stale")
                    if prior["state"] != "confirmed":
                        return {"status": "unknown"}
                    if prior["op"] == "start":
                        return dict(status="confirmed", session=prior["handle"])
                    reply = dict(status="confirmed")
                    if prior["result"] is not None:
                        reply["result"] = prior["result"]
                    return reply
                if q["op"] == "receipt":
                    return {"status": "absent"}
                return self._reserve(effect)
        return dispatch

    def _reserve(self, effect):
        if effect["op"] == "start":
            target = effect["target"]
            if target not in self.targets:
                return lab.refused("target")
            slot = self.db.execute("SELECT count(*) FROM effects WHERE target=? AND op='start'",
                                   (target,)).fetchone()[0]
            if slot >= len(self.targets[target]["slots"]):
                return lab.refused("limit")
            handle = lab.opaque()
        else:
            handle = effect["session"]
            text = effect["text"]
            if (not text.strip() or text.lstrip().startswith(("!", "/"))
                    or re.search(r"[\x00-\x08\x0b-\x1f\x7f-\x9f]", text)):
                return lab.refused("text")
            launched = self.db.execute("SELECT * FROM effects WHERE handle=? AND op='start' AND state='confirmed'",
                                       (handle,)).fetchone()
            if not launched:
                return lab.refused("session")
            if self.db.execute("SELECT 1 FROM effects WHERE handle=? AND op='send' AND result IS NULL AND state!='refused'",
                               (handle,)).fetchone():
                return lab.refused("busy")
            slot, target = launched["slot"], launched["target"]
        if not self.db.execute("UPDATE installation SET budget=budget-1 WHERE budget>0").rowcount:
            return lab.refused("limit")
        self.db.execute("""INSERT INTO effects(id,op,body,request,target,slot,handle,state,stamp)
                           VALUES(?,?,?,?,?,?,?,'reserved',?)""",
                        (effect["id"], effect["op"], _bytes(effect), _uuid(), target, slot, handle,
                         int(time.time())))
        return {"status": "unknown"}

    def _record(self, row, state, **values):
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            # Serialize admission and result publication with revocation.
            self._require()
            values.setdefault("problem", None)
            fields = ", ".join(["state=?"] + [k+"=?" for k in values])
            changed = self.db.execute("UPDATE effects SET "+fields+" WHERE seq=? AND state=?",
                                      (state, *values.values(), row["seq"], row["state"]))
            _check(changed.rowcount == 1, "stale effect")

    def _launch(self, row, machine, slot):
        args = [slot["agent"], slot["folder"], "--new", "-n", "ext-"+row["request"][:12],
                "-d", "--launch-id", row["request"]]
        if "account" in slot:
            args += ["--account", slot["account"]]
        if "model" in slot:
            args += ["--", "--model", slot["model"]]
        self._require()
        self._record(row, "unknown")
        output = self._call(machine, args, plain=True)
        names = [s[len("hgs: started "):] for s in output.splitlines() if s.startswith("hgs: started ")]
        if len(names) != 1 or not names[0].startswith(slot["agent"]+"/"):
            raise RuntimeError("unknown launch")
        self._record(dict(row, state="unknown"), "launched", name=names[0])

    def recover_start(self, effect_id, name):
        """A lost spawn response never authorizes relaunch. Check one operator hint."""
        with self._lock():
            self._require()
            row = self.db.execute("SELECT * FROM effects WHERE id=? AND op='start' AND state='unknown'",
                                  (effect_id,)).fetchone()
            _check(row is not None, "no uncertain start")
            target = self.targets[row["target"]]
            slot = target["slots"][row["slot"]]
            _check(name.startswith(slot["agent"]+"/"), "wrong agent")
            origin = self._origin(target["machine"], name)
            _check(origin["launch_id"] == row["request"], "wrong launch")
            self._bind(dict(row, name=name), target["machine"], slot)

    def _origin(self, machine, name):
        return self._call(machine, ["extension", "provider", "origin", name, "--json"])

    def _bind(self, row, machine, slot):
        # A trust prompt or a first-turn bootstrap belongs to the operator.
        snap = self._call(machine, ["inspect", row["name"], "--skip-processes", "--after", str(2**63-1)])
        if not snap.get("conversation_id") or snap.get("activity") != "idle":
            return
        origin = self._origin(machine, row["name"])
        if (snap.get("cwd") != slot["folder"] or snap.get("agent") != slot["agent"]
                or any(snap.get(field) != slot[k] for k, field in
                       (("account", "account_id"), ("model", "model")) if k in slot)
                or origin.get("machine_id") != machine or origin.get("launch_id") != row["request"]
                or any(not snap.get(k) or snap[k] != origin.get(k)
                       for k in ("name", "launch_id", "session_id", "run_id", "conversation_id"))):
            self._record(row, "refused")
            return
        self._record(row, "confirmed", name=row["name"], origin=_bytes(origin))

    def _lookup(self, machine, row):
        return dict(self._owner(machine), request=row["request"], input_sha256=_hash(row["body"]))

    def _send(self, row, machine, slot):
        start = self.db.execute("SELECT * FROM effects WHERE handle=? AND op='start'",
                                (row["handle"],)).fetchone()
        origin = json.loads(start["origin"])
        name = origin["name"]
        snap = self._call(machine, ["inspect", name, "--summary"])
        if (any(snap.get(k) != origin[k] for k in ("run_id", "conversation_id", "session_id"))
                or any(snap.get(field) != slot[k] for k, field in
                       (("account", "account_id"), ("model", "model")) if k in slot)):
            self._record(row, "refused")
            return
        if snap.get("activity") != "idle":
            return
        if origin != self._origin(machine, name):
            self._record(row, "refused")
            return
        self._require()
        ticket = self._provider(machine, "expect", dict(self._lookup(machine, row), origin=origin)).get("ticket")
        if not _id(ticket):
            raise RuntimeError("invalid result ticket")
        text = json.loads(row["body"])["text"]
        wire = _bytes(dict(request_id=row["request"], expected_run_id=origin["run_id"],
                           expected_conversation_id=origin["conversation_id"], only_when_idle=True,
                           text=text + "\n\nZerus result ticket " + ticket +
                           "\nReturn exactly one integer by running hgs extension provider result --json "
                           'with stdin {"ticket":"' + ticket + '","value":N} replacing N with your answer. '
                           "Stop after confirmation. No other operations. Do not send a chat result."))
        # This transaction, under the exclusive operator lease, spends the
        # only right to launch this send. A crash from now on permits reads only.
        self._require()
        self._record(row, "unknown", wire=wire, name=name, origin=start["origin"])
        receipt = self._call(machine, ["send", name, "--delivery-outcome-v2", "--json"], wire)
        if (isinstance(receipt, dict) and receipt.get("status") == "submitted"
                and receipt.get("request_id") == row["request"] and receipt.get("digest") == _hash(wire)
                and receipt.get("transport") == "terminal"
                and all(receipt.get(k) == origin[k] for k in ("name", "run_id", "conversation_id"))):
            self._record(dict(row, state="unknown"), "confirmed", delivery="submitted")

    def _recover(self, row, machine, slot):
        original = json.loads(row["origin"])
        data = dict(schema=2, request_id=_uuid(), message_request_id=row["request"],
                    expected_machine_id=machine, expected_session_id=original["session_id"],
                    expected_run_id=original["run_id"], expected_conversation_id=original["conversation_id"],
                    provider=slot["agent"], native_digest=_hash(row["wire"]))
        evidence = self._call(machine, ["delivery", "receipt", row["name"], "--json"], _bytes(data))
        expected = {key.removeprefix("expected_"): value for key, value in data.items()}
        expected.update(name=row["name"])
        if not all(evidence.get(key) == value for key, value in expected.items()):
            return
        if evidence.get("status") == "submitted" and evidence.get("proof") == "original_receipt":
            self._record(row, "confirmed", delivery="submitted")
        elif evidence.get("status") == "not_offered" and evidence.get("proof") == "native_input_lock":
            self._provider(machine, "abandon", self._lookup(machine, row))
            self._record(row, "refused", delivery="not_offered")
        elif evidence.get("status") == "unknown":
            # An independently authenticated answer may settle the job. Keep
            # the delivery evidence unknown and never reissue the input.
            self._collect(row, machine)

    def _collect(self, row, machine):
        proof = self._provider(machine, "receipt", self._lookup(machine, row))
        if isinstance(proof, dict) and proof.get("active") is False:
            self._record(row, "refused")
            return
        if proof == {"active": True, "status": "waiting"}:
            return
        if not (isinstance(proof, dict) and proof.get("active") is True
                and proof.get("status") == "confirmed" and type(proof.get("value")) is int
                and 0 <= proof["value"] < 2**32):
            # Missing registration or damaged owner evidence proves neither
            # success nor refusal. Retain the pending row for read-only checks.
            self._record(row, row["state"], problem="invalid_receipt")
            return
        # The owner authenticated the original worker at submission. A rename
        # or exit afterwards must not strand that exact accepted receipt.
        self._require()
        self._record(row, "confirmed", result=proof["value"], delivery=row["delivery"] or "unknown")

    def pump(self):
        """One external effect at most. Keep slow session IO out of the guest step."""
        with self._lock():
            self._require()
            rows = self.db.execute("""SELECT * FROM effects WHERE op='start' AND state IN ('launched','reserved')
                                      UNION ALL SELECT * FROM effects WHERE op='send' AND result IS NULL
                                      AND state!='refused' ORDER BY seq LIMIT 64""").fetchall()
            # At most one outstanding item per slot and at most 64 slots.
            for row in rows:
                target = self.targets[row["target"]]
                slot, machine = target["slots"][row["slot"]], target["machine"]
                try:
                    self._require()
                    if row["state"] == "reserved":
                        if row["op"] == "start":
                            self._launch(row, machine, slot)
                        else:
                            self._send(row, machine, slot)
                    elif row["op"] == "start":
                        self._bind(row, machine, slot)
                    elif row["state"] == "unknown":
                        self._recover(row, machine, slot)
                    else:
                        self._collect(row, machine)
                except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError):
                    with self.db:
                        self.db.execute("UPDATE effects SET problem='unavailable' WHERE seq=?", (row["seq"],))
                if row["state"] == "reserved":
                    state = self.db.execute("SELECT state FROM effects WHERE seq=?", (row["seq"],)).fetchone()
                    if state[0] not in ("reserved", "refused"):
                        break

    def audit(self, after=0, limit=100):
        """Privileged, bounded operator history. Never expose result tickets or account details."""
        _check(type(after) is int and after >= 0 and type(limit) is int and 1 <= limit <= 100,
               "invalid page")
        rows = self.db.execute("SELECT * FROM effects WHERE seq>? ORDER BY seq LIMIT ?", (after, limit))
        return [dict(seq=r["seq"], id=r["id"], op=r["op"], request=r["request"],
                     state=r["state"], result=r["result"], name=r["name"], stamp=r["stamp"],
                     problem=r["problem"], delivery=r["delivery"],
                     machine=self.targets[r["target"]]["machine"], digest=_hash(r["body"]),
                     wire_digest=_hash(r["wire"]) if r["wire"] else None) for r in rows]
