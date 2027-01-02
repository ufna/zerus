"""Trusted session operator. The package only receives the bounded call port.

One private installation directory, one issuer of new effects. Each machine
independently admits its own actions and stores the result evidence. Never give
a package access to this process, directory, CLI or owner credentials.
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
from urllib.parse import urlsplit
import uuid

if __package__:
    from . import channel, desktop, protocol, session_events, session_update
else:
    import channel
    import desktop
    import protocol
    import session_events
    import session_update


_ALLOW_NEW = object()


def _check(condition, reason):
    if not condition:
        raise ValueError(reason)


class _Closed(RuntimeError):
    """The owner refused registration after its authorization closed."""


class UnsupportedSettings(ValueError):
    """The selected owner cannot check one of the requested settings."""


class UnsupportedSchema(ValueError):
    """This operator journal must be opened by its matching desktop."""


class _OwnerCliFailure(RuntimeError):
    """The owning CLI returned a nonzero exit status."""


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


_SESSION_FIELDS = {"launch_id", "session_id", "run_id", "name", "conversation_id"}
RESULT_TEXT_BYTES = 384
DEFAULT_OPERATIONS = 128
MAX_OPERATIONS = 10000
SESSION_ENVELOPES = ("session.owner/1", "session.owner/1+result-text/1",
                     "session.owner/1+document/1", "session.owner/1+result-text/1+document/1")
SESSION_ENVELOPES += tuple(name + "+interrupt/1" for name in SESSION_ENVELOPES)


def _interrupt_capable(api):
    return all(type(api.get(key)) is int and api[key] == 1 for key in ("turn", "interrupt"))


def operation_limit(record):
    """A desktop grant request, never a substitute for an operator's approval."""
    value = record.get("operationLimit", str(DEFAULT_OPERATIONS))
    desktop._check(isinstance(value, str) and re.fullmatch("[1-9][0-9]{0,4}", value)
                   and int(value) <= MAX_OPERATIONS)
    return int(value)


def _session_limits(record):
    """Validate the entire session manifest for desktop and source approvals."""
    record = record.copy()
    if "documentBytes" in record:
        desktop._check(record.pop("documentBytes") == str(channel.DOCUMENT_BYTES))
    if "interrupt" in record:
        desktop._check(record.pop("interrupt") == "1")
    if "operationLimit" in record:
        operation_limit(record)
        del record["operationLimit"]
    reply_limit = 0
    if "resultTextBytes" in record:
        desktop._check(record.pop("resultTextBytes") == str(RESULT_TEXT_BYTES))
        reply_limit = RESULT_TEXT_BYTES
    return desktop.session_text_bytes(record), reply_limit


def _result_text(value):
    return (type(value) is str and value.isprintable() and value.strip() == value
            and 0 < len(value.encode()) <= RESULT_TEXT_BYTES)


def _compact(effect):
    # Keep the reservation prefix small. Every tick verifies the prefix.
    # The digest binds exact UTF-8 bytes including newlines.
    if "document" not in effect:
        return effect
    compact = effect.copy()
    compact["documentSha256"] = _hash(compact.pop("document").encode())
    return compact


def _session_request(q):
    """Keep the simulator contract unchanged. Only session sends carry documents."""
    if not isinstance(q, dict):
        return False
    lookup = q.get("op") == "receipt"
    effect = q.get("request") if lookup else q
    if "activity" in q:
        if not (lookup and isinstance(effect, dict) and effect.get("op") == "send"
                and type(q["activity"]) is int and q["activity"] == 1):
            return False
        q = q.copy()
        del q["activity"]
    if isinstance(effect, dict) and effect.get("op") == "send":
        clean = effect.copy()
        if "document" in clean and not channel.valid_document(clean.pop("document")):
            return False
        if "resultTextBytes" in clean and "resultDocumentBytes" in clean:
            return False
        for key, size in (("resultTextBytes", RESULT_TEXT_BYTES), ("resultDocumentBytes", channel.DOCUMENT_BYTES)):
            if key in clean:
                limit = clean.pop(key)
                if type(limit) is not int or limit != size:
                    return False
        q = dict(q, request=clean) if lookup else clean
    return protocol.valid_request(q, text_bytes=desktop.SESSION_TEXT_BYTES)


def _launch_effort(agent, level):
    # Keep in sync with the two launch adapters. The desktop additionally
    # narrows this set to the selected profile and model's own catalog.
    return agent in ("codex", "claude") and type(level) is str and (
        level in ("none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra")
        or agent == "codex" and level == "persistent")


def _server_root(value):
    # hgs already strips /v1 and trailing slashes. Never rewrite a reviewed
    # endpoint. Reject controls before urlsplit can silently discard them.
    if (type(value) is not str or len(value) > 512 or not value.isascii() or not value.isprintable()
            or not value.startswith(("http://", "https://")) or value.endswith(("/", "/v1"))
            or any(c in value for c in " ?#@\\%<>`")):
        return False
    try:
        url = urlsplit(value)
        return (bool(url.hostname) and url.port != 0 and not url.netloc.endswith(":")
                and not any(c in url.netloc for c in '"{}|^')
                and not any(part in (".", "..") for part in url.path.split("/")))
    except ValueError:
        return False


def _server_slot(slot):
    """Only a new local worker may use the owner's exact direct server and model."""
    server, model = slot["server"], slot.get("model")
    return (slot["agent"] in ("claude", "codex")
            and not {"account", "effort", "existing", "selected"}.intersection(slot)
            and type(server) is dict and set(server) == {"name", "root"}
            and type(server["name"]) is str and re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9._-]{0,63}", server["name"])
            and _server_root(server["root"])
            and type(model) is str and re.fullmatch(r"[a-zA-Z0-9._:/@+-]{1,120}", model)
            and not model.startswith(("-", "/")) and all(p not in ("", ".", "..") for p in model.split("/")))


def _session_identity(value, agent, *, first=False):
    conversation = value["conversation_id"]
    if first:
        if agent != "codex" or conversation != "":
            return False
    elif agent == "kimi":
        if not (type(conversation) is str and conversation.startswith("session_")
                and _id(conversation.removeprefix("session_"))):
            return False
    elif agent not in ("codex", "claude") or not _id(conversation):
        return False
    return (all(_id(value[k]) for k in ("launch_id", "session_id", "run_id"))
            and isinstance(value["name"], str) and value["name"].startswith(agent + "/")
            and value["name"].isprintable() and len(value["name"].encode()) <= 512
            and 1 <= value["name"].count("/") <= 2
            and all(part and part.strip() == part and ":" not in part and "." not in part
                    for part in value["name"].split("/")))


def _native_origin(value, agent, *, first=False):
    """The owner binds the original process both before and after SessionStart."""
    return (isinstance(value, dict) and set(value) == _SESSION_FIELDS | {"machine_id", "fingerprint"}
            and _id(value["machine_id"]) and isinstance(value["fingerprint"], str)
            and re.fullmatch("[0-9a-f]{64}", value["fingerprint"])
            and _session_identity(value, agent, first=first))


def _existing_slots(targets):
    """Only the trusted approval can bind a slot to an established conversation."""
    seen = set()
    for target in targets:
        for slot in target["slots"]:
            if "existing" not in slot:
                continue
            origin = slot["existing"]
            if not _native_origin(origin, slot["agent"]) or origin["machine_id"] != target["machine"]:
                return False
            # Two handles for one worker would defeat the single pending job rule.
            for field in ("launch_id", "session_id"):
                key = (target["machine"], field, origin[field])
                if key in seen:
                    return False
                seen.add(key)
    return True


def _result_origin(machine, original, proof):
    if original.get("conversation_id") != "":
        return set(proof) == {"status", "active", "value"}
    current = proof.get("origin")
    # A rename may change the route. Only a verified first result can
    # supply a new conversation and the corresponding native fingerprint.
    return (set(proof) == {"status", "active", "value", "origin"}
            and _native_origin(original, "codex", first=True) and _native_origin(current, "codex")
            and original["machine_id"] == machine
            and all(original[k] == current[k] for k in ("machine_id", "launch_id", "session_id", "run_id")))


def _scope(review):
    _check(set(review) - {"per_hour"} == {"package", "project", "sha256", "expires", "limit", "targets"}
           and protocol.valid_id(review["package"]) and _id(review["project"])
           and re.fullmatch("[0-9a-f]{64}", review["sha256"])
           and type(review["expires"]) is int and time.time() < review["expires"] <= time.time()+86400
           and type(review["limit"]) is int and 1 <= review["limit"] <= MAX_OPERATIONS
           and ("per_hour" not in review
                or type(review["per_hour"]) is int and 1 <= review["per_hour"] <= 10000)
           and isinstance(review["targets"], list) and 1 <= len(review["targets"]) <= channel.SESSION_TARGETS,
           "invalid approval")
    owners = {}
    targets = {}
    slots = 0
    for entry in review["targets"]:
        machine = entry["machine"]
        alias = entry.get("alias")
        _check(set(entry) <= {"machine", "alias", "slots"} and _id(machine)
               and (alias is None or re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", alias))
               and owners.setdefault(machine, alias) == alias and len(owners) <= 8
               and isinstance(entry["slots"], list) and 1 <= len(entry["slots"]) <= 8,
               "invalid destination")
        # The operator's recovery page covers every outstanding worker.
        slots += len(entry["slots"])
        _check(slots <= 64, "too many launch slots")
        for slot in entry["slots"]:
            pin = slot.get("expected_directory")
            _check(set(slot) <= {"agent", "folder", "model", "effort", "account",
                                 "expected_directory", "existing", "server", "interrupt"}
                   and ("interrupt" not in slot or slot["agent"] == "codex" and slot["interrupt"] is True)
                   and ("expected_directory" not in slot or
                        type(pin) is list and len(pin) == 2 and
                        all(type(n) is int and 0 <= n < 2**64 for n in pin))
                   and (slot["agent"] in ("codex", "claude") or slot["agent"] == "kimi" and "existing" in slot)
                   and isinstance(slot["folder"], str) and slot["folder"].startswith("/")
                   and not slot["folder"].startswith("//") and os.path.normpath(slot["folder"]) == slot["folder"]
                   and slot["folder"].isprintable() and len(slot["folder"].encode()) <= 4096, "invalid launch slot")
            if "server" in slot:
                _check(alias is None and _server_slot(slot), "invalid launch slot")
                continue
            _check(all(type(slot[k]) is str and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}", slot[k])
                       for k in ("account", "model") if k in slot)
                   and ("effort" not in slot or "existing" not in slot
                        and "model" in slot and "account" in slot and len(slot["model"]) <= 120
                        and _launch_effort(slot["agent"], slot["effort"])), "invalid launch slot")
        targets[protocol.opaque()] = entry
    _check(_existing_slots(review["targets"]), "invalid existing session")
    return targets, owners


def _approval(review, targets, generation, machine):
    # An owner sees only its own launch slots, never SSH routes or another
    # owner's credentials. The same opaque targets survive compatible updates.
    slots = [dict(spec, target=target, slot=n)
             for target, entry in targets.items() if entry["machine"] == machine
             for n, spec in enumerate(entry["slots"])]
    grant = {k: review[k] for k in ("package", "project", "sha256", "expires", "limit")}
    grant.update(key=_uuid(), generation=generation, owner=machine, slots=slots,
                 per_hour=review.get("per_hour", review["limit"]))
    # Leave space for the predecessor grant and key during rotation.
    _check(len(_bytes(grant)) <= 256 * 1024 - 128, "oversized owner approval")
    return _bytes(grant)


SCHEMA = """
CREATE TABLE installation(generation TEXT PRIMARY KEY, digest TEXT, expires INTEGER,
                          budget INTEGER, targets BLOB, state TEXT, program BLOB);
CREATE TABLE owners(machine TEXT PRIMARY KEY, alias TEXT, approval BLOB, grant_id TEXT,
                    attempted INTEGER NOT NULL DEFAULT 0, closed INTEGER NOT NULL DEFAULT 0,
                    pinned INTEGER NOT NULL DEFAULT 0);
CREATE TABLE effects(
 seq INTEGER PRIMARY KEY, id TEXT UNIQUE, op TEXT, body BLOB, request TEXT UNIQUE,
 target TEXT, slot INTEGER, handle TEXT, state TEXT, name TEXT, origin BLOB,
 wire BLOB, result INTEGER, stamp INTEGER, problem TEXT, delivery TEXT,
 generation TEXT, program_digest TEXT, wire_digest TEXT, result_text TEXT);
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


CONTROL = """CREATE TABLE IF NOT EXISTS control(
 seq INTEGER PRIMARY KEY, stamp INTEGER, action TEXT, generation TEXT, parent TEXT,
 program_digest TEXT, version INTEGER, budget INTEGER, expires INTEGER, outcome TEXT,
 package TEXT, project TEXT, scope_digest TEXT, request TEXT, input_digest TEXT)"""


def _check_schema(db):
    # A companion carries an independent SDK. It must not upgrade the
    # operator's journal or recreate a missing audit table. Older upgrades
    # can leave the same columns in a different order.
    columns = {
        "installation": "generation digest expires budget targets state program",
        "owners": "machine alias approval grant_id attempted closed pinned",
        "effects": ("seq id op body request target slot handle state name origin wire result stamp problem "
                    "delivery generation program_digest wire_digest result_text"),
        "control": ("seq stamp action generation parent program_digest version budget expires outcome "
                    "package project scope_digest request input_digest"),
    }
    if db.execute("PRAGMA user_version").fetchone()[0] != 0:
        raise UnsupportedSchema()
    for table, names in columns.items():
        if {row[1] for row in db.execute(f"PRAGMA table_info({table})")} != set(names.split()):
            raise UnsupportedSchema()


def _upgrade_audit(db):
    # Earlier operators never changed generations. No wire digest can be
    # recovered if an earlier remove already erased the envelope.
    def audited():
        return any(r[1] == "generation" for r in db.execute("PRAGMA table_info(effects)"))

    def pins():
        return any(r[1] == "pinned" for r in db.execute("PRAGMA table_info(owners)"))

    def notes():
        return any(r[1] == "result_text" for r in db.execute("PRAGMA table_info(effects)"))

    if audited() and pins() and notes():
        return
    with db:
        db.execute("BEGIN IMMEDIATE")
        if not pins():
            # Earlier operators could not enroll program-pinned grants.
            db.execute("ALTER TABLE owners ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0")
        if not notes():
            db.execute("ALTER TABLE effects ADD COLUMN result_text TEXT")
        if audited():
            return
        for column in ("generation", "program_digest", "wire_digest"):
            db.execute("ALTER TABLE effects ADD COLUMN " + column + " TEXT")
        db.execute("""UPDATE effects SET generation=(SELECT generation FROM installation),
                      program_digest=(SELECT digest FROM installation)""")
        for seq, wire in db.execute("SELECT seq,wire FROM effects WHERE wire IS NOT NULL"):
            db.execute("UPDATE effects SET wire_digest=? WHERE seq=?", (_hash(wire), seq))


def _decision(db, action, outcome, *, parent=None, version=None, request=None, digest=None):
    row = db.execute("SELECT * FROM installation").fetchone()
    raw = db.execute("SELECT approval FROM owners LIMIT 1").fetchone()[0]
    scope = json.loads(raw) if raw else {}
    db.execute("""INSERT INTO control(stamp,action,generation,parent,program_digest,version,
                        budget,expires,outcome,package,project,scope_digest,request,input_digest)
                        VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                    (int(time.time()), action, row["generation"], parent, row["digest"], version,
                     row["budget"], row["expires"], outcome, scope.get("package"), scope.get("project"),
                     _hash(row["targets"]), request, digest))


class _OwnerCLI:
    """The same bounded, verified route for initial selection and installed grants."""

    cli_timeout = 30
    _read_deadline = None

    def __init__(self, cli):
        self.cli = str(cli)
        _check(Path(cli).is_absolute(), "use an absolute CLI path")

    def _run(self, argv, stdin):
        timeout = self.cli_timeout
        if self._read_deadline is not None:
            timeout = min(timeout, self._read_deadline - time.monotonic())
            if timeout <= 0:
                raise TimeoutError("owner read deadline")
        result = subprocess.run(argv, input=stdin or b"", capture_output=True, timeout=timeout)
        if result.returncode == 1 and not result.stdout and result.stderr.strip() == b'{"status":"closed"}':
            raise _Closed("owner closed")
        if result.returncode:
            raise _OwnerCliFailure("owner CLI refused")
        if len(result.stdout) > 2**20:
            raise RuntimeError("owner CLI returned oversized output")
        return result.stdout

    @staticmethod
    def _response(raw):
        try:
            reply = json.loads(raw, object_pairs_hook=channel._unique)
        except (ValueError, RecursionError, channel.ProtocolError) as error:
            raise RuntimeError("invalid owner response") from error
        if not isinstance(reply, dict):
            raise RuntimeError("expected an owner response object")
        return reply

    def _query(self, machine, alias, args, data=None, *, plain=False):
        if args[:2] == ["extension", "provider"]:
            if alias:
                # Direct SSH skips ordinary @alias forwarding. Require the
                # same local caller proof before reaching the remote owner.
                if (args[2] in ("--describe", "authorize", "renew", "start", "send", "interrupt",
                                "origin", "events", "turn")
                        or args[2] == "expect" and data and "document" in json.loads(data)):
                    try:
                        proof = self._run([self.cli, "extension", "provider", "caller", "--json"], None)
                        if self._response(proof) != {"status": "verified"}:
                            raise RuntimeError("unverified local caller")
                    except (RuntimeError, ValueError, OSError, subprocess.SubprocessError):
                        if args[2] in protocol.EFFECTS:
                            return {"status": "refused"}  # No SSH process was started.
                        raise
                # The provider endpoint is local. The registered SSH host
                # key and machine ID must both match before it can read stdin.
                command = ('"$HOME/.local/bin/hgs" --expect-machine ' + machine +
                           ' version </dev/null >/dev/null && exec "$HOME/.local/bin/hgs" ' + shlex.join(args))
                argv = ["/usr/bin/ssh", "-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
                        "-oConnectTimeout=6", alias, command]
            else:
                argv = [self.cli, *args]
        else:
            _check(args == ["version"] or args[:1] == ["inspect"] or args[:2] == ["delivery", "receipt"],
                   "unsupported owner query")
            argv = [self.cli, *(["@"+alias] if alias else []), "--expect-machine", machine, *args]
        raw = self._run(argv, data)
        return raw.decode() if plain else self._response(raw)


class Host(_OwnerCLI):
    @staticmethod
    def message_limits(program):
        # Source-only operators can also install a headerless program. Keep
        # its existing allowance. Do not parse headers on open or revoke.
        if not program.startswith(desktop.HEADER.encode()):
            return 256, 0
        try:
            record = desktop._header(program.partition(b"\n")[0].decode())
            if {"resultTextBytes", "documentBytes", "maxTextBytes", "operationLimit", "interrupt"} & record.keys():
                return _session_limits(record)
            return 256, 0
        except (desktop.Failure, UnicodeError) as error:
            raise ValueError("invalid session header") from error

    @staticmethod
    def document_bytes(program):
        if program.startswith(desktop.HEADER.encode()):
            record = desktop._header(program.partition(b"\n")[0].decode())
            if record.get("documentBytes") == str(channel.DOCUMENT_BYTES):
                return channel.DOCUMENT_BYTES
        return 0

    @classmethod
    def session_envelope(cls, program):
        envelope = SESSION_ENVELOPES[bool(cls.message_limits(program)[1]) + 2 * bool(cls.document_bytes(program))]
        # Older pumps cannot settle interrupt reservations.
        return envelope + "+interrupt/1" if cls.interrupt_enabled(program) else envelope

    @staticmethod
    def interrupt_enabled(program):
        return (program.startswith(desktop.HEADER.encode())
                and desktop._header(program.partition(b"\n")[0].decode()).get("interrupt") == "1")

    @classmethod
    def text_bytes(cls, program):
        return cls.message_limits(program)[0]

    @classmethod
    def prepare(cls, root, program, review, *, cli):
        """Create a recoverable operator journal without contacting any owner."""
        root = Path(root).absolute()
        targets, owners = _scope(review)
        with Path(program).open("rb") as source:
            code = source.read(channel.SESSION_PROGRAM_BYTES + 1)
        _check(0 < len(code) <= channel.SESSION_PROGRAM_BYTES
               and _hash(code) == review["sha256"], "unapproved program")
        # A previous operator would otherwise register queued sends with
        # numeric tickets, permanently changing the intended reply format.
        envelope = cls.session_envelope(code)
        if any("interrupt" in slot for entry in targets.values() for slot in entry["slots"]):
            _check(cls.interrupt_enabled(code), "interrupt requires a matching session header")
        generation = _uuid()
        approvals = [(m, alias, _approval(review, targets, generation, m)) for m, alias in owners.items()]
        root.mkdir(mode=0o700)
        (root / "operator.db").touch(mode=0o600, exist_ok=False)
        with closing(_open(root)) as db, db:
            db.executescript(SCHEMA)
            db.execute(CONTROL)
            # The old operator reads dict(pairs) and launches the CLI directly.
            # A versioned envelope makes it refuse to open this installation.
            db.execute("INSERT INTO installation VALUES(?,?,?,?,?,'enrolling',?)",
                       (generation, review["sha256"], review["expires"], review["limit"],
                        _bytes([envelope, list(targets.items())]), code))
            db.executemany("INSERT INTO owners(machine,alias,approval) VALUES(?,?,?)", approvals)
            _decision(db, "install", "approved", version=1)
        # A caller may now durably record its intention to contact owners.
        for directory in (root, root.parent):
            fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)
        return cls(root, cli=cli)

    @classmethod
    def install(cls, root, program, review, *, cli):
        """Trusted caller has approved this exact review. Never called by a worker."""
        host = cls.prepare(root, program, review, cli=cli)
        try:
            host.enroll()
            return host
        except BaseException:
            host.close()
            raise

    def __init__(self, root, *, cli, upgrade=True):
        self.root = Path(root).absolute()
        super().__init__(cli)
        self.db = _open(self.root)
        try:
            if upgrade:
                _upgrade_audit(self.db)
                self.db.execute(CONTROL)
            else:
                _check_schema(self.db)
            row = self.db.execute("SELECT * FROM installation").fetchone()
            self.generation = row["generation"]
            raw = json.loads(row["targets"])
            scoped = len(raw) == 2 and raw[0] in SESSION_ENVELOPES
            self.targets = dict(raw[1] if scoped else raw)
            # Old installations approved only a result inbox. They can still
            # be inspected, revoked and removed, never silently promoted.
            # Zero-budget stores with no targets have no session port.
            self._legacy = not scoped and bool(self.targets or row["budget"])
            self.expires = row["expires"]
            self._until = time.monotonic() + (self.expires - time.time())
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

    def _call(self, machine, args, data=None, *, plain=False):
        owner = self.db.execute("SELECT alias FROM owners WHERE machine=?", (machine,)).fetchone()
        return self._query(machine, owner[0], args, data, plain=plain)

    def _provider(self, machine, op, data):
        if op in protocol.EFFECTS:
            # The original admitted action gets the full CLI timeout.
            self._read_deadline = None
        return self._call(machine, ["extension", "provider", op, "--json"], _bytes(data))

    def _owner(self, machine):
        row = self.db.execute("SELECT * FROM owners WHERE machine=?", (machine,)).fetchone()
        return dict(grant=row["grant_id"], key=json.loads(row["approval"])["key"])

    def _provisional_exit(self, machine, origin):
        # Codex has a launch, process run and session identity before it has
        # a conversation. Never adopt a conversation from this observation.
        snap = self._call(machine, ["inspect", origin["name"], "--skip-processes", "--after", str(2**63 - 1)])
        if (not isinstance(snap, dict) or snap.get("agent") != "codex" or origin["machine_id"] != machine
                or any(snap.get(k) != origin[k] for k in ("name", "launch_id", "session_id", "run_id"))):
            raise RuntimeError("unverified first worker")
        return snap.get("process_state") == "exited"

    def _event_page(self, machine, row, query):
        try:
            return self._provider(machine, "events", query)
        except _OwnerCliFailure:
            # A dead process can no longer prove its live origin. Only the
            # exact pinned run's observed exit is evidence, never a timeout.
            origin = query["origin"]
            if (self._activity(row) == "exited" if origin["conversation_id"]
                    else self._provisional_exit(machine, origin)):
                return None
            raise

    def _status(self):
        return self.db.execute("SELECT state FROM installation").fetchone()[0]

    def _grant(self, row, *, closing=False, before_authorize=None):
        data = json.loads(row["approval"])
        _check("slots" in data or closing, "result-only installation")
        if row["alias"] is None:
            self._call(row["machine"], ["version"], plain=True)
        if not closing:
            # An old CLI cannot fence an uncertain enrollment either. Discover
            # support before sending credentials or requiring a close receipt.
            description = self._call(row["machine"], ["extension", "provider", "--describe"])
            api = description.get("sessionAuthority")
            _check(isinstance(api, dict) and api.get("api") == "session.owner/1", "unsupported session owner")
            count = len({slot["target"] for slot in data["slots"]})
            capacity = api.get("maxTargets", 8)
            _check(type(capacity) is int and count <= capacity, "unsupported owner target count")
            attached = {slot["agent"] for slot in data["slots"] if "existing" in slot}
            if attached:
                # Owners predating per-agent discovery only support these two.
                agents = api.get("existingAgents", ["codex", "claude"])
                _check(api.get("existingSession") is True and type(agents) is list
                       and all(type(agent) is str for agent in agents) and attached.issubset(agents),
                       "unsupported existing session")
            program, = self.db.execute("SELECT program FROM installation").fetchone()
            if any("interrupt" in slot for slot in data["slots"]):
                if not self.interrupt_enabled(program) or not _interrupt_capable(api):
                    raise UnsupportedSettings("unsupported session interrupt")
            if self.document_bytes(program):
                if type(api.get("documentBytes")) is not int or api["documentBytes"] != channel.DOCUMENT_BYTES:
                    raise UnsupportedSettings("unsupported session documents")
            if self.message_limits(program)[1]:
                maximum = api.get("resultTextBytes")
                if type(maximum) is not int or maximum != RESULT_TEXT_BYTES:
                    raise UnsupportedSettings("unsupported result text")
            for setting, capability in (("server", "modelServer"), ("model", "observedModel"),
                                        ("effort", "observedEffort")):
                if api.get(capability) is not True and any(setting in slot for slot in data["slots"]):
                    raise UnsupportedSettings("unsupported " + setting + " check")
        with self.db:
            # A concurrent revoke writes closing before waiting for this
            # lease. Serialize each enrollment with that fence as well.
            state = "closing" if closing else "enrolling"
            admitted = self.db.execute("""UPDATE owners SET attempted=1 WHERE machine=? AND closed=0
                                       AND EXISTS(SELECT 1 FROM installation WHERE generation=? AND state=?)""",
                                       (row["machine"], self.generation, state))
            _check(admitted.rowcount == 1, "enrollment closed")
        if before_authorize is not None:
            before_authorize(row["machine"])
        reply = self._provider(row["machine"], "authorize" if "slots" in data else "grant", data)
        pinned = reply.get("pinned", False)
        _check(reply["owner"] == row["machine"] and reply["key"] == data["key"]
               and _id(reply["grant"]) and type(pinned) is bool, "wrong owner")
        with self.db:
            self.db.execute("UPDATE owners SET grant_id=?, pinned=? WHERE machine=?",
                            (reply["grant"], pinned, row["machine"]))

    def enroll(self, *, before_authorize=None):
        """Resume an interrupted enrollment only with its original, saved keys."""
        with self._lock():
            self._current()
            _check(self._status() == "enrolling", "enrollment closed")
            _check(not self._legacy, "result-only installation")
            for row in self.db.execute("SELECT * FROM owners WHERE grant_id IS NULL").fetchall():
                self._grant(row, before_authorize=before_authorize)
            with self.db:
                self.db.execute("UPDATE installation SET state='active' WHERE state='enrolling'")
            self._require()

    def active(self, generation):
        if generation != self.generation or self._legacy:
            return None
        row = self.db.execute("SELECT digest,expires,state FROM installation WHERE generation=?",
                              (generation,)).fetchone()
        if row and row["state"] == "active" and row["expires"] == self.expires:
            if time.time() < row["expires"] and time.monotonic() < self._until:
                return dict(digest=row["digest"])
            self.db.execute("UPDATE installation SET state='expired' WHERE state='active' AND generation=? AND expires=?",
                            (generation, self.expires))
            self.db.commit()
        return None

    def _has(self, table):
        return self.db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?",
                               (table,)).fetchone() is not None

    def _decision(self, action, outcome, **fields):
        _decision(self.db, action, outcome, **fields)

    def _transition(self, token, old, release):
        # Same commit as the checkpoint change. No outcome lookup will ever
        # invoke a different generation for one of these offers.
        if self._has("view_tickets"):
            self.db.execute("UPDATE view_tickets SET status='stale' WHERE activation=? AND status IS NULL",
                            (old["generation"],))
        self._decision("rollback" if release["rollback"] else "upgrade", "approved",
                       parent=old["generation"], version=release["candidate_version"])

    def control(self, after=0, limit=100):
        """Read a bounded private decision log, distinct from native effects."""
        _check(type(after) is int and after >= 0 and type(limit) is int and 1 <= limit <= 100,
               "invalid page")
        rows = self.db.execute("SELECT * FROM control WHERE seq>? ORDER BY seq LIMIT ?", (after, limit))
        return [dict(row) for row in rows]

    def program_pinned(self):
        """A single owner's restriction binds this installation to one program."""
        self._current()
        return self.db.execute("SELECT 1 FROM owners WHERE pinned!=0 LIMIT 1").fetchone() is not None

    def closed_action(self, request_id):
        """Read an original owner admission after revocation and before key removal."""
        with self._lock():
            self._current()
            _check(self._status() == "revoked" and _id(request_id), "unavailable action")
            row = self.db.execute("SELECT * FROM effects WHERE request=? AND generation=?",
                                  (request_id, self.generation)).fetchone()
            _check(row is not None, "unknown action")
            machine = self.targets[row["target"]]["machine"]
            return self._provider(machine, "action", self._lookup(machine, row))

    def _reviewed_send(self, effect_id, request, digest, generation):
        _check(protocol.valid_id(effect_id) and _id(request), "invalid request")

        active = self.active(generation)
        _check(active and not session_update.pending(self) and not self.unsettled(),
               "inactive or unsettled installation")
        row = self.db.execute("SELECT * FROM effects WHERE id=?", (effect_id,)).fetchone()
        _check(row and row["op"] == "send" and row["delivery"] == "submitted"
               and row["generation"] == generation and row["program_digest"] == active["digest"]
               and row["request"] == request and _hash(row["body"]) == digest
               and row["wire"] and _hash(row["wire"]) == row["wire_digest"], "wrong submitted send")
        body = json.loads(row["body"])
        _check(body["id"] == effect_id and body["op"] == "send" and body["session"] == row["handle"],
               "changed send")
        return row

    def current_turn(self, effect_id, request, digest, generation):
        """Trusted operator only. Read a point-in-time proof without pausing the pump."""
        with self._lock():
            row = self._reviewed_send(effect_id, request, digest, generation)
            if row["state"] != "confirmed" or row["result"] is not None:
                return None
            origin = json.loads(row["origin"])
            machine = self.targets[row["target"]]["machine"]
            if not _native_origin(origin, "codex") or origin["machine_id"] != machine:
                return None
            query = dict(self._lookup(machine, row), owner=machine, origin=origin,
                         target=row["target"], slot=row["slot"])
        description = self._call(machine, ["extension", "provider", "--describe"])
        api = description.get("sessionAuthority") if isinstance(description, dict) else None
        if not (isinstance(api, dict) and api.get("api") == "session.owner/1"
                and type(api.get("turn")) is int and api["turn"] == 1):
            return None
        proof = self._turn_proof(machine, query)
        if proof is None:
            return None
        with self._lock():
            return proof if self._reviewed_send(effect_id, request, digest, generation) == row else None

    def _turn_proof(self, machine, query):
        answer = self._provider(machine, "turn", query)
        proof = answer.get("turn") if isinstance(answer, dict) else None
        if not (isinstance(proof, str) and re.fullmatch("[0-9a-f]{64}", proof)
                and answer == dict(status="current", request=query["request"], turn=proof)):
            return None
        return proof

    def abandon_result(self, effect_id, request, digest, generation):
        """Trusted source operator only. Retire one submitted send's result inbox."""
        def reviewed():
            return self._reviewed_send(effect_id, request, digest, generation)

        with self._lock():
            row = reviewed()
            if row["state"] == "refused" and row["problem"] == "result_abandoned":
                return {"status": "abandoned"}
            _check(row["state"] == "confirmed", "unconfirmed send")
            if row["result"] is not None:
                return {"status": "confirmed"}
            machine = self.targets[row["target"]]["machine"]
            status = self._collect(row, machine, review=True)
            if status == "waiting":
                with self.db:
                    self.db.execute("BEGIN IMMEDIATE")
                    _check(reviewed() == row, "changed send")
                    self._decision("abandon_result", "approved", request=request, digest=digest)
                try:
                    reply = self._provider(machine, "abandon", self._lookup(machine, row))
                except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError):
                    reply = None
                if reply == {"status": "abandoned", "active": False} and reply["active"] is False:
                    self._record(row, "refused", problem="result_abandoned")
                    return {"status": "abandoned"}
                # The answer may have won the race, or the close reply was lost.
                # Only read the original receipt. Never issue a second command.
                self._require()
                status = self._collect(row, machine, review=True)
            _check(status in ("confirmed", "abandoned"), "unverified result closure")
            return {"status": status}

    def _require(self):
        _check(self.active(self.generation), "inactive installation")

    def _current(self):
        _check(self.db.execute("SELECT generation FROM installation").fetchone()[0] == self.generation,
               "stale installation")

    def _revoke_owners(self, state):
        # A disconnected owner must not delay the other owners' fences until
        # the next retry. Acknowledgements survive a partial pass.
        failure = None
        for row in self.db.execute("SELECT * FROM owners WHERE attempted=1 AND closed=0").fetchall():
            _check(self._status() == state, "interrupted transition")
            machine = row["machine"]
            try:
                data = json.loads(row["approval"])
                if row["grant_id"]:
                    reply = self._provider(machine, "revoke", self._owner(machine))
                elif "slots" in data:
                    # Enrollment may be in flight. Fence the original key on
                    # its owner even if the grant ID never reached us.
                    body = {k: data[k] for k in ("owner", "package", "project", "generation", "key")}
                    reply = self._provider(machine, "close", body)
                elif time.time() < data["expires"]:
                    # Earlier result-only operators did not have close.
                    self._grant(row, closing=True)
                    reply = self._provider(machine, "revoke", self._owner(machine))
                else:
                    reply = {"status": "revoked"}  # Expired legacy inbox.
                _check(reply == {"status": "revoked"}, "unverified revocation")
            except (RuntimeError, ValueError, OSError, subprocess.SubprocessError, KeyError, TypeError) as exc:
                failure = failure or exc
                continue
            with self.db:
                self.db.execute("UPDATE owners SET closed=1 WHERE machine=?", (machine,))
        if failure is not None:
            raise failure

    def revoke(self, *, attempted=()):
        # Fence the issuer before contacting each owner. Partial closure
        # stays pending and never permits another step.
        with self.db:
            self.db.execute("UPDATE installation SET state='closing' WHERE generation=? "
                            "AND state IN ('active','expired','enrolling','updating','renewing')", (self.generation,))
            if attempted:
                self._current()
                self.db.executemany("UPDATE owners SET attempted=1 WHERE machine=?",
                                    ((machine,) for machine in attempted))
        with self._lock(seconds=4):
            self._current()
            if self._status() in ("removed", "revoked"):
                return
            self._revoke_owners("closing")
            with self.db:
                self.db.execute("UPDATE installation SET state='revoked'")
                self._decision("revoke", "confirmed")

    def remove(self):
        """Uninstall the executable, retaining frozen user state and receipts."""
        self.revoke()
        with self._lock(), self.db:
            self._current()
            if self._status() == "removed":
                return
            self._decision("remove", "confirmed")
            self.db.execute("UPDATE installation SET state='removed',program=NULL")
            self.db.execute("UPDATE owners SET approval=NULL")
            self.db.execute("UPDATE effects SET wire=NULL,result_text=NULL")
            if self._has("session_documents"):
                self.db.execute("DELETE FROM session_documents")
            session_update.clear(self)

    @property
    def state_dir(self):
        return session_update.state_dir(self)

    def unsettled(self):
        for table in ("view_tickets", "notifications"):
            if self._has(table):
                if self.db.execute(f"SELECT 1 FROM {table} WHERE activation=? AND status='unknown' LIMIT 1",
                                   (self.generation,)).fetchone():
                    return True
        return False

    @contextmanager
    def _worker(self, *, read_only=False):
        # All guest calls share the generation lease and private checkpoint.
        self._require()
        _check(not session_update.pending(self), "updating")
        with tempfile.TemporaryDirectory() as tmp:
            fixture = Path(tmp)/"program.py"
            fixture.write_bytes(self.db.execute("SELECT program FROM installation").fetchone()[0])
            state = self.state_dir
            if read_only and not state.exists() and not state.is_symlink():
                # Polling before the first step must not initialize private state.
                state = Path(tmp) / "empty"
            with closing(channel.Worker(self, Path(tmp), self.generation, fixture, True,
                                        state_dir=state, read_only=read_only, session=True)) as worker:
                yield worker

    def step(self):
        with self._lock(seconds=1):
            _check(not self.unsettled(), "unresolved input")
            with self._worker() as worker:
                return worker.step(self, [], native=True)

    def notify(self, request, value, *, lookup_guest=_ALLOW_NEW):
        """Deliver verified input or look up a pinned prior decision.

        An explicit guest ID never authorizes fresh input, even if a row
        disappears after review. Only trusted operator code uses this port.
        """
        lookup = lookup_guest is not _ALLOW_NEW
        _check(not lookup or isinstance(lookup_guest, str) and re.fullmatch("[0-9a-f]{32}", lookup_guest),
               "invalid guest")
        _check(isinstance(request, str) and re.fullmatch("[0-9a-f]{32}", request)
               and isinstance(value, str) and value.isprintable() and 0 < len(value.encode()) <= 1024,
               "invalid notification")
        digest = _hash(value.encode())
        with self._lock():
            with self.db:
                self.db.execute("BEGIN IMMEDIATE")
                self._require()
                _check(not session_update.pending(self), "updating")
                if lookup:
                    _check(self._has("notifications"), "stale notification")
                else:
                    self.db.execute("""CREATE TABLE IF NOT EXISTS notifications(
                        request TEXT PRIMARY KEY, activation TEXT, digest TEXT, guest TEXT UNIQUE, status TEXT)""")
                    self.db.execute("CREATE UNIQUE INDEX IF NOT EXISTS notifying ON notifications(activation) "
                                    "WHERE status='unknown'")
                prior = self.db.execute("SELECT * FROM notifications WHERE request=?", (request,)).fetchone()
                if lookup:
                    _check(prior and prior["guest"] == lookup_guest and prior["activation"] == self.generation,
                           "stale notification")
                if prior:
                    _check(prior["digest"] == digest, "conflicting notification")
                    if prior["status"] != "unknown":
                        return {"status": prior["status"]}
                    _check(prior["activation"] == self.generation, "stale notification")
                    guest = prior["guest"]
                else:
                    self._decision("notify", "unknown", request=request, digest=digest)
                    guest = protocol.opaque()  # Never reuse a caller-supplied view command ID.
                    _check(not self.unsettled(), "unresolved input")
                    _check(self.db.execute("SELECT count(*) FROM notifications").fetchone()[0] < 10000,
                           "notification limit")
                    self.db.execute("INSERT INTO notifications VALUES(?,?,?,?,'unknown')",
                                    (request, self.generation, digest, guest))
            # After admission even a crash before invocation permits only an outcome lookup.
            with self._worker() as worker:
                if prior:
                    reply = worker.invoke(self, "outcome", {"request": guest})
                    if reply == {"status": "absent"}:
                        reply = {"status": "refused"}
                else:
                    try:
                        reply = worker.invoke(self, "notify", {"request": guest, "value": value})
                    except channel.UnsupportedMethod:
                        reply = {"status": "refused"}
            _check(set(reply) == {"status"} and reply["status"] in ("applied", "refused", "stale", "unknown"),
                   "invalid outcome")
            with self.db:
                if reply["status"] != "unknown":
                    self._decision("notify", reply["status"], request=request, digest=digest)
                    self.db.execute("UPDATE notifications SET status=? WHERE request=?", (reply["status"], request))
            return reply

    def connect(self, generation):
        def dispatch(q):
            if not self.active(generation):
                return protocol.refused("inactive")
            # A matching historical receipt still works after a downgrade.
            # Restrict new reservations under the current generation below.
            if not _session_request(q):
                return protocol.refused("invalid")
            if q["op"] == "targets":
                return {"targets": list(self.targets)}
            if q["op"] in ("events", "snapshot"):
                with self.db:
                    self.db.execute("BEGIN IMMEDIATE")
                    if not self.active(generation):
                        return protocol.refused("inactive")
                    if session_update.pending(self):
                        return protocol.refused("updating")
                    return session_events.read(self, q)
            if q["op"] not in ("start", "send", "interrupt", "receipt"):
                return protocol.refused("permission")
            effect = q.get("request", q)
            with self.db:
                self.db.execute("BEGIN IMMEDIATE")
                if not self.active(generation):
                    return protocol.refused("inactive")
                prior = self.db.execute("SELECT * FROM effects WHERE id=?", (effect["id"],)).fetchone()
                if prior:
                    if prior["body"] != _bytes(_compact(effect)):
                        return protocol.refused("conflict")
                    # A compatible replacement inherits the checkpoint and
                    # its exact historical receipts, including any result note.
                    if prior["state"] == "refused":
                        if prior["problem"] == "result_abandoned":
                            return protocol.refused("abandoned")
                        if prior["op"] == "send" and prior["delivery"] == "preflight":
                            return protocol.refused("precondition")
                        return protocol.refused("stale")
                    if prior["state"] != "confirmed":
                        return {"status": "unknown"}
                    if prior["op"] == "start":
                        return dict(status="confirmed", session=prior["handle"])
                    reply = dict(status="confirmed")
                    if prior["result"] is not None:
                        reply["result"] = prior["result"]
                        if "resultDocumentBytes" in effect:
                            try:
                                answer = self._document(prior["id"], "answer", prior["result_text"])
                            except RuntimeError:
                                return {"status": "unknown"}
                            if answer is not None:
                                reply.update(resultDocument=answer, resultDocumentSha256=prior["result_text"])
                        elif prior["result_text"] is not None:
                            if "resultTextBytes" not in effect or not _result_text(prior["result_text"]):
                                return {"status": "unknown"}
                            reply["resultText"] = prior["result_text"]
                    elif ("activity" in q and prior["delivery"] == "submitted"
                          and prior["generation"] == generation):
                        hint = self._observe(prior)
                        if hint:
                            reply["activity"] = hint
                    return reply
                docs = "document" in effect or "resultDocumentBytes" in effect
                if effect["op"] == "send" and (len(effect["text"].encode()) > 256 or "resultTextBytes" in effect or docs):
                    row = self.db.execute("SELECT digest,program FROM installation").fetchone()
                    if _hash(row["program"]) != row["digest"]:
                        return protocol.refused("invalid")
                    send_limit, result_limit = self.message_limits(row["program"])
                    if (len(effect["text"].encode()) > send_limit
                            or effect.get("resultTextBytes", 0) > result_limit
                            or docs and not self.document_bytes(row["program"])):
                        return protocol.refused("invalid")
                if q["op"] == "receipt":
                    return {"status": "absent"}
                if session_update.pending(self):
                    return protocol.refused("updating")
                return self._reserve(effect)
        return dispatch

    def _interrupt_send(self, effect):
        # A receipt, snapshot or handle alone grants no control. Only the
        # operator's exact, still pending send can identify a native turn.
        send = self.db.execute("""SELECT * FROM effects WHERE id=? AND handle=?
            AND generation=? AND program_digest=(SELECT digest FROM installation)
            AND op='send' AND state='confirmed' AND delivery='submitted' AND result IS NULL""",
                               (effect["expected"], effect["session"], self.generation)).fetchone()
        if (not send or not _id(send["request"]) or not send["origin"] or not send["wire"]
                or _hash(send["wire"]) != send["wire_digest"]):
            return None
        try:
            body = json.loads(send["body"], object_pairs_hook=channel._unique)
            origin = json.loads(send["origin"], object_pairs_hook=channel._unique)
        except (ValueError, TypeError, RecursionError, channel.ProtocolError):
            return None
        if (not isinstance(body, dict) or body.get("id") != send["id"]
                or body.get("op") != "send" or body.get("session") != send["handle"]
                or not _native_origin(origin, "codex") or origin["machine_id"] != self.targets[send["target"]]["machine"]):
            return None
        return send

    def _reserve(self, effect):
        if effect["op"] == "start":
            target = effect["target"]
            if target not in self.targets:
                return protocol.refused("target")
            slot = self.db.execute("SELECT count(*) FROM effects WHERE target=? AND op='start'",
                                   (target,)).fetchone()[0]
            if slot >= len(self.targets[target]["slots"]):
                return protocol.refused("limit")
            handle = protocol.opaque()
        elif effect["op"] == "interrupt":
            program, digest = self.db.execute("SELECT program,digest FROM installation").fetchone()
            if _hash(program) != digest or not self.interrupt_enabled(program):
                return protocol.refused("permission")
            send = self._interrupt_send(effect)
            if not send:
                return protocol.refused("stale")
            handle, target, slot = send["handle"], send["target"], send["slot"]
            spec = self.targets[target]["slots"][slot]
            if spec["agent"] != "codex" or spec.get("interrupt") is not True:
                return protocol.refused("permission")
            if self._has("session_interrupts") and self.db.execute(
                    "SELECT 1 FROM session_interrupts WHERE send=?", (send["id"],)).fetchone():
                return protocol.refused("stale")
        else:
            handle = effect["session"]
            text = effect["text"]
            if (not text.strip() or text.lstrip().startswith(("!", "/"))
                    or re.search(r"[\x00-\x08\x0b-\x1f\x7f-\x9f]", text)):
                return protocol.refused("text")
            launched = self.db.execute("SELECT * FROM effects WHERE handle=? AND op='start' AND state='confirmed'",
                                       (handle,)).fetchone()
            if not launched or launched["problem"] in ("first_not_offered", "result_abandoned"):
                return protocol.refused("session")
            if self.db.execute("SELECT 1 FROM effects WHERE handle=? AND op='send' AND result IS NULL AND state!='refused'",
                               (handle,)).fetchone():
                return protocol.refused("busy")
            if self.db.execute("""SELECT 1 FROM effects WHERE handle=? AND op='interrupt'
                                  AND state IN ('reserved','unknown')""", (handle,)).fetchone():
                return protocol.refused("busy")
            slot, target = launched["slot"], launched["target"]
        if not self.db.execute("UPDATE installation SET budget=budget-1 WHERE budget>0").rowcount:
            return protocol.refused("limit")
        self.db.execute("""INSERT INTO effects(id,op,body,request,target,slot,handle,state,stamp,
                                               generation,program_digest)
                           SELECT ?,?,?,?,?,?,?,'reserved',?,generation,digest FROM installation""",
                        (effect["id"], effect["op"], _bytes(_compact(effect)), _uuid(), target, slot, handle,
                         int(time.time())))
        if "document" in effect or "resultDocumentBytes" in effect:
            self.db.execute("""CREATE TABLE IF NOT EXISTS session_documents(
                effect TEXT PRIMARY KEY, assignment TEXT, answer TEXT)""")
            self.db.execute("INSERT INTO session_documents(effect,assignment) VALUES(?,?)",
                            (effect["id"], effect.get("document")))
        if effect["op"] == "interrupt":
            # Keep one immutable attempt per submitted send, even after a
            # refusal or a lost response. Persist only bounded identifiers.
            self.db.execute("""CREATE TABLE IF NOT EXISTS session_interrupts(
                send TEXT PRIMARY KEY, effect TEXT UNIQUE, request TEXT, digest TEXT)""")
            self.db.execute("INSERT INTO session_interrupts VALUES(?,?,?,?)",
                            (send["id"], effect["id"], send["request"], _hash(send["body"])))
        return {"status": "unknown"}

    def _document(self, effect, field, digest):
        if self._has("session_documents"):
            row = self.db.execute("SELECT assignment,answer FROM session_documents WHERE effect=?",
                                  (effect,)).fetchone()
            if row and field == "answer" and row[field] is None and digest is None:
                return None  # The worker deliberately returned only a number.
            if row and channel.valid_document(row[field]) and _hash(row[field].encode()) == digest:
                return row[field]
        raise RuntimeError("invalid " + field + " document")

    def _refuse_request(self, row, *, problem):
        """A trusted operator rejected this input before contacting the owner."""
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            self._require()
            # Only an explicit preflight decision can distinguish this case.
            # A stale session can also leave a refusal without a wire.
            fresh = self.db.execute("""SELECT * FROM effects WHERE seq=? AND generation=?
                AND op='send' AND state='reserved' AND delivery IS NULL AND result IS NULL
                AND name IS NULL AND origin IS NULL AND wire IS NULL AND wire_digest IS NULL
                AND problem IS NULL""", (row["seq"], self.generation)).fetchone()
            _check(fresh == row, "changed reservation")
            self.db.execute("UPDATE effects SET state='refused', delivery='preflight', problem=? WHERE seq=?",
                            (problem, row["seq"]))
            session_events.effect(self, row, "refused")

    def _record(self, row, state, *, promote=None, answer=None, **values):
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            # Serialize admission and result publication with revocation.
            self._require()
            if answer is not None:
                changed = self.db.execute("UPDATE session_documents SET answer=? WHERE effect=? AND answer IS NULL",
                                          (answer, row["id"]))
                _check(changed.rowcount == 1, "missing document reservation")
                values["result_text"] = _hash(answer.encode())
            if "wire" in values:
                values["wire_digest"] = _hash(values["wire"])
            values.setdefault("problem", None)
            fields = ", ".join(["state=?"] + [k+"=?" for k in values])
            changed = self.db.execute("UPDATE effects SET "+fields+" WHERE seq=? AND state=?",
                                      (state, *values.values(), row["seq"], row["state"]))
            _check(changed.rowcount == 1, "stale effect")
            session_events.effect(self, row, state, values.get("result"))
            retire = "result_abandoned" if values["problem"] == "result_abandoned" else None
            if (state == "refused" and values.get("delivery") == "not_offered"
                    and json.loads(row["origin"])["conversation_id"] == ""):
                # The owner already spent the one first-message allocation.
                retire = "first_not_offered"
            if retire:
                # Preserve the launch receipt. A submitted job whose result
                # was abandoned may still be running on the original handle.
                changed = self.db.execute("""UPDATE effects SET problem=?
                                           WHERE handle=? AND op='start' AND state='confirmed'""",
                                          (retire, row["handle"]))
                _check(changed.rowcount == 1, "stale session")
            if promote is not None:
                # Only the start handle advances. The first send keeps its
                # exact original empty conversation, route and native wire.
                changed = self.db.execute("""UPDATE effects SET origin=? WHERE op='start' AND state='confirmed'
                                           AND handle=? AND request=? AND origin=?""",
                                          (_bytes(promote), row["handle"], promote["launch_id"], row["origin"]))
                if changed.rowcount != 1:
                    raise RuntimeError("stale first message")

    def _action(self, machine, row):
        action = dict(self._lookup(machine, row), target=row["target"], slot=row["slot"])
        slot = self.targets[row["target"]]["slots"][row["slot"]]
        for field in ("model", "effort"):
            if field in slot:
                action["expected_" + field] = slot[field]
        return action

    def _defer(self, row, machine, slot, reply):
        # Only a direct owner response can prove the request never crossed
        # admission. A timeout or later lookup must remain an unknown effect.
        if ("existing" in slot or "server" in slot) and reply == dict(
                status="busy", owner=machine, request=row["request"]):
            self._record(dict(row, state="unknown"), "reserved", problem="owner_busy")
            return True
        return False

    def _launch(self, row, machine, slot):
        # The owner alone selects launch or attachment from its saved slot.
        self._require()
        self._record(row, "unknown")
        reply = self._provider(machine, "start", self._action(machine, row))
        if not self._defer(row, machine, slot, reply):
            self._started(dict(row, state="unknown"), machine, slot, reply)

    @staticmethod
    def _start_pins(row, machine, slot, reply):
        if "existing" in slot:
            # An attachment has its own receipt. A launch receipt or a name
            # hint can never substitute for the complete approved origin.
            origin = slot["existing"]
            if (_native_origin(origin, slot["agent"]) and origin["machine_id"] == machine
                    and reply == dict(status="attached", owner=machine, request=row["request"], origin=origin)):
                return origin
            return None
        name = reply.get("name")
        if (reply.get("status") == "started" and reply.get("owner") == machine
                and reply.get("request") == row["request"] and isinstance(name, str)
                and len(name) <= 512 and name.isprintable() and name.startswith(slot["agent"]+"/")
                and _id(reply.get("session_id")) and _id(reply.get("run_id"))):
            return dict(session_id=reply["session_id"], run_id=reply["run_id"])
        return None

    def _started(self, row, machine, slot, reply):
        if reply == {"status": "refused"}:
            self._record(row, "refused")
            return
        if reply in ({"status": "unknown"}, {"status": "absent"}):
            return
        pins = self._start_pins(row, machine, slot, reply)
        if not pins:
            raise RuntimeError("unknown launch")
        if "existing" in slot:
            self._record(row, "confirmed", name=pins["name"], origin=_bytes(pins))
            return
        # Pin the exact new run even before it has a conversation. A later
        # resume cannot inherit this grant while the original is bootstrapping.
        self._record(row, "launched", name=reply["name"], origin=_bytes(pins))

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
            # A launch UUID is a correlation hint. Only an owner receipt can
            # prove that this authority admitted the matching launch.
            reply = self._provider(target["machine"], "action", self._lookup(target["machine"], row))
            pins = self._start_pins(row, target["machine"], slot, reply)
            if "existing" in slot:
                _check(pins and pins["name"] == name and self._origin(target["machine"], name) == pins,
                       "wrong existing session")
                self._started(row, target["machine"], slot, reply)
                return
            _check(pins and reply["name"] == name, "wrong launch")
            origin = self._origin(target["machine"], name)
            _check(origin.get("launch_id") == row["request"]
                   and all(origin.get(k) == v for k, v in pins.items()), "wrong launch")
            self._record(row, "launched", name=name, origin=_bytes(pins))
            self._bind(dict(row, state="launched", name=name, origin=_bytes(pins)), target["machine"], slot)

    def _origin(self, machine, name):
        return self._call(machine, ["extension", "provider", "origin", name, "--json"])

    def _first_origin(self, machine, name, session):
        description = self._call(machine, ["extension", "provider", "--describe"])
        api = description.get("sessionAuthority")
        if not (isinstance(api, dict) and api.get("api") == "session.owner/1" and api.get("firstMessage") is True):
            raise RuntimeError("first message unsupported")
        return self._provider(machine, "first", dict(name=name, session_id=session))

    def _bind(self, row, machine, slot):
        # A fresh Codex can defer SessionStart until its first ordinary job.
        # Only native first-message readiness permits that one provisional pin.
        if "existing" in slot:
            raise RuntimeError("unexpected launch")
        snap = self._call(machine, ["inspect", row["name"], "--skip-processes", "--after", str(2**63-1)])
        first = snap.get("conversation_id") in ("", None)
        if first:
            if slot["agent"] != "codex" or snap.get("first_message_can_send") is not True:
                return
        elif not snap.get("conversation_id") or snap.get("activity") != "idle":
            return
        pins = json.loads(row["origin"])
        origin = (self._first_origin(machine, row["name"], pins["session_id"]) if first
                  else self._origin(machine, row["name"]))
        if (snap.get("cwd") != slot["folder"] or snap.get("agent") != slot["agent"]
                or (first and (not _native_origin(origin, "codex", first=True) or origin["name"] != row["name"]))
                or (not first and snap["conversation_id"] != origin.get("conversation_id"))
                or any(not _id(pins.get(k)) or origin.get(k) != pins[k] for k in ("session_id", "run_id"))
                or ("account" in slot and snap.get("account_id") != slot["account"])
                or origin.get("machine_id") != machine or origin.get("launch_id") != row["request"]
                or any(not snap.get(k) or snap[k] != origin.get(k)
                       for k in ("name", "launch_id", "session_id", "run_id"))):
            self._record(row, "refused")
            return
        missing = None
        for field in ("model", "effort"):
            if field in slot and snap.get(field) != slot[field]:
                if snap.get(field) not in (None, ""):
                    self._record(row, "refused", problem=field + "_unconfirmed")
                    return
                missing = missing or field
        if missing:
            # Only absent evidence may wait for the prompt's footer. Never
            # send a bootstrap input or relax a mismatch in either setting.
            if 0 <= time.time() - row["stamp"] < 60:
                return
            self._record(row, "refused", problem=missing + "_unconfirmed")
            return
        self._record(row, "confirmed", name=row["name"], origin=_bytes(origin))

    def _lookup(self, machine, row):
        return dict(self._owner(machine), request=row["request"], input_sha256=_hash(row["body"]))

    def _decline(self, row, machine):
        # A previous expect may have committed before losing its response.
        # Fence input first, even if abandoning the ticket also loses a reply.
        if row["state"] != "declining":
            self._record(row, "declining")
            row = dict(row, state="declining")
        lookup = self._lookup(machine, row)
        proof = self._provider(machine, "receipt", lookup)
        if proof == {"status": "waiting", "active": True} or (
                proof.get("status") == "closed" and proof.get("active") is False):
            proof = self._provider(machine, "abandon", lookup)
        if not (proof.get("status") == "absent" and type(proof.get("active")) is bool
                or (isinstance(proof, dict) and proof.get("status") == "abandoned"
                    and proof.get("active") is False)):
            raise RuntimeError("unverified ticket closure")
        self._record(row, "refused")

    def _send(self, row, machine, slot):
        start = self.db.execute("SELECT * FROM effects WHERE handle=? AND op='start'",
                                (row["handle"],)).fetchone()
        origin = json.loads(start["origin"])
        if "existing" in slot and slot["existing"] != origin:
            self._decline(row, machine)
            return
        name = origin["name"]
        first = origin["conversation_id"] == ""
        if first:
            snap = self._call(machine, ["inspect", name, "--skip-processes", "--after", str(2**63-1)])
            same = (_native_origin(origin, "codex", first=True) and slot["agent"] == "codex"
                    and snap.get("conversation_id") in ("", None) and snap.get("agent") == "codex"
                    and snap.get("cwd") == slot["folder"] and snap.get("name") == name
                    and snap.get("launch_id") == origin["launch_id"] == start["request"])
            ready = snap.get("first_message_can_send") is True
        else:
            snap = self._call(machine, ["inspect", name, "--summary"])
            same = snap.get("conversation_id") == origin["conversation_id"]
            ready = snap.get("activity") == "idle"
        if (not same or any(snap.get(k) != origin[k] for k in ("run_id", "session_id"))
                or any(snap.get(field) != slot[k] for k, field in
                       (("account", "account_id"), ("model", "model"), ("effort", "effort")) if k in slot)):
            self._decline(row, machine)
            return
        if not ready:
            return
        current = self._first_origin(machine, name, origin["session_id"]) if first else self._origin(machine, name)
        if origin != current:
            self._decline(row, machine)
            return
        self._require()
        effect = json.loads(row["body"])
        lookup = dict(self._lookup(machine, row), origin=origin)
        with_text = "resultTextBytes" in effect
        if with_text:
            lookup["result_text_bytes"] = RESULT_TEXT_BYTES
        if "documentSha256" in effect:
            lookup["document"] = self._document(row["id"], "assignment", effect["documentSha256"])
        if "resultDocumentBytes" in effect:
            lookup["result_document_bytes"] = channel.DOCUMENT_BYTES
        try:
            registration = self._provider(machine, "expect", lookup)
        except _Closed:
            self._decline(row, machine)
            return
        ticket = registration.get("ticket")
        if not _id(ticket):
            raise RuntimeError("invalid result ticket")
        text = effect["text"]
        hint = ""
        if "document" in lookup:
            if registration.get("document_sha256") != effect["documentSha256"]:
                raise RuntimeError("unverified assignment document")
            text += ('\nRead the assignment first with hgs extension provider assignment --json '
                     'and stdin {"ticket":"' + ticket + '"}. Check document_sha256 is ' +
                     effect["documentSha256"] + '.')
        if "result_document_bytes" in lookup:
            size = registration.get("result_document_bytes")
            if type(size) is not int or size != channel.DOCUMENT_BYTES:
                raise RuntimeError("unverified result document support")
            hint = ('You may add a "document" field of 1 to 65536 UTF-8 bytes. The extension can save '
                    'and share it. Omit the ticket, secrets and private data. ')
        if with_text:
            limit = registration.get("result_text_bytes")
            if type(limit) is not int or limit != RESULT_TEXT_BYTES:
                raise RuntimeError("unverified result text support")
            hint = ('You may add a "text" field with one short plain line. This extension can save it and share it with other agents '
                    '(1 to 384 UTF-8 bytes, no surrounding whitespace). Omit secrets and private data. ')
        wire = _bytes(dict(request_id=row["request"], expected_run_id=origin["run_id"],
                           expected_conversation_id=origin["conversation_id"], only_when_idle=not first,
                           text=text + "\n\nZerus result ticket " + ticket +
                           "\nReturn exactly one integer by running hgs extension provider result --json "
                           'with stdin {"ticket":"' + ticket + '","value":N} replacing N with your answer. ' + hint +
                           "Stop after confirmation. No other operations. Do not send a chat result."))
        # A deferred send already registered its ticket. Requiring identical
        # bytes prevents even an owner-side ticket change from redirecting it.
        if row["wire"] is not None and row["wire"] != wire:
            raise RuntimeError("changed deferred send")
        # A crash from this point on permits reads only.
        self._require()
        self._record(row, "unknown", wire=wire, name=name, origin=start["origin"])
        receipt = self._provider(machine, "send", dict(self._action(machine, row), origin=origin, wire=wire.decode()))
        if self._defer(row, machine, slot, receipt):
            return
        if receipt == {"status": "refused"}:
            self._decline(dict(row, state="unknown"), machine)
            return
        if (isinstance(receipt, dict) and receipt.get("status") == "submitted"
                and receipt.get("request_id") == row["request"] and receipt.get("digest") == _hash(wire)
                and receipt.get("transport") == "terminal"
                and all(receipt.get(k) == origin[k] for k in ("name", "run_id", "conversation_id"))):
            self._record(dict(row, state="unknown"), "confirmed", delivery="submitted")

    def _interrupt_source(self, row):
        try:
            effect = json.loads(row["body"], object_pairs_hook=channel._unique)
        except (ValueError, TypeError, RecursionError, channel.ProtocolError):
            return None
        if (row["generation"] != self.generation or not self._has("session_interrupts")
                or not _session_request(effect) or effect.get("op") != "interrupt"
                or effect["id"] != row["id"] or effect["session"] != row["handle"]):
            return None
        send = self._interrupt_send(effect)
        if not send or any(send[k] != row[k] for k in ("target", "slot", "program_digest")):
            return None
        slot = self.targets[row["target"]]["slots"][row["slot"]]
        if (slot.get("interrupt") is not True or slot["agent"] != "codex"
                or "existing" in slot and slot["existing"] != json.loads(send["origin"])):
            return None
        if self.db.execute("""SELECT 1 FROM session_interrupts
                              WHERE send=? AND effect=? AND request=? AND digest=?""",
                           (send["id"], row["id"], send["request"], _hash(send["body"]))).fetchone():
            return send

    def _interrupt_proof(self, row, timeout):
        # A concurrent receipt, abandonment or pump can win during this
        # observation. Take the lease again before recording any admission.
        with self._lock(seconds=1):
            self._require()
            if self.db.execute("SELECT * FROM effects WHERE seq=?", (row["seq"],)).fetchone() != row:
                return None
            send = self._interrupt_source(row)
            if not send:
                return None
            machine = self.targets[send["target"]]["machine"]
            query = dict(self._lookup(machine, send), owner=machine, origin=json.loads(send["origin"]),
                         target=send["target"], slot=send["slot"])
        self._read_deadline = None if timeout is None else time.monotonic() + timeout
        try:
            proof = self._turn_proof(machine, query)
            return (send, proof) if proof else None
        except (RuntimeError, OSError, subprocess.SubprocessError):
            return None  # No effect attempted. Avoid a delayed request on reconnect.
        finally:
            self._read_deadline = None

    def _interrupt(self, row, machine, observed):
        if row["state"] == "reserved":
            if not observed or self._interrupt_source(row) != observed[0]:
                self._record(row, "refused", problem="unproven")
                return
            send, proof = observed
            wire = _bytes(dict(send=send["request"], input_sha256=_hash(send["body"]), turn=proof))
            fresh = dict(wire=wire, name=send["name"], origin=send["origin"])
            self._record(row, "unknown", **fresh)
            row = dict(row, state="unknown", wire_digest=_hash(wire), **fresh)
            reply = self._provider(machine, "interrupt", dict(
                self._action(machine, row), origin=json.loads(send["origin"]), wire=wire.decode()))
            if reply == dict(status="busy", owner=machine, request=row["request"]):
                self._record(row, "refused", problem="owner_busy")
                return
        else:
            # The original turn can have ended since submission. Even if
            # the owner sees no admission, never repeat the action.
            reply = self._provider(machine, "action", self._lookup(machine, row))
        if reply == {"status": "refused"}:
            self._record(row, "refused")
        elif row["wire"] and _hash(row["wire"]) == row["wire_digest"]:
            wire = json.loads(row["wire"])
            if reply == dict(status="submitted", owner=machine, request=row["request"],
                             send=wire["send"], turn=wire["turn"]):
                # Submission proves neither cancellation nor completion.
                # Keep the original result inbox independent.
                self._record(row, "confirmed", delivery="submitted")

    def _recover(self, row, machine, slot):
        # A lost refusal precedes native delivery. Recover it from the exact
        # owner record and retire the ticket without issuing another send.
        # All other cases still require native evidence for delivery.
        if self._provider(machine, "action", self._lookup(machine, row)) == {"status": "refused"}:
            self._decline(row, machine)
            return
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

    def _collect(self, row, machine, *, review=False):
        proof = self._provider(machine, "receipt", self._lookup(machine, row))
        if isinstance(proof, dict) and proof.get("status") == "abandoned":
            # Only a submitted send can be retired this way. A late value
            # documents an answer after closure and can never win the result.
            if (set(proof) == {"status", "active", "late"} and proof["active"] is False
                    and (proof["late"] is None or type(proof["late"]) is int and 0 <= proof["late"] < 2**32)):
                if (row["state"] != "confirmed" or row["delivery"] != "submitted"
                        or row["generation"] != self.generation):
                    return
                self._record(row, "refused", problem="result_abandoned")
                return "abandoned"
        elif isinstance(proof, dict) and proof.get("active") is False:
            # Revocation invalidates the result. It cannot prove a prior
            # uncertain message was never delivered.
            if not review and row["state"] != "unknown":
                self._record(row, "refused")
            return
        if proof == {"active": True, "status": "waiting"} and proof["active"] is True:
            return "waiting"
        note = answer = None
        if (isinstance(proof, dict) and channel.valid_document(proof.get("document"))
                and "resultDocumentBytes" in json.loads(row["body"])
                and proof.get("document_sha256") == _hash(proof["document"].encode())):
            proof = proof.copy()
            answer = proof.pop("document")
            proof.pop("document_sha256")
        if (isinstance(proof, dict) and "text" in proof and _result_text(proof["text"])
                and "resultTextBytes" in json.loads(row["body"])):
            proof = proof.copy()
            note = proof.pop("text")
        original = json.loads(row["origin"]) if row["origin"] else {}
        if not (isinstance(proof, dict) and proof.get("active") is True
                and proof.get("status") == "confirmed" and type(proof.get("value")) is int
                and 0 <= proof["value"] < 2**32 and _result_origin(machine, original, proof)):
            # Missing registration or damaged owner evidence proves neither
            # success nor refusal. Retain the pending row for read-only checks.
            if not review:
                self._record(row, row["state"], problem="invalid_receipt")
            return
        # The owner authenticated the original worker at submission. A rename
        # or exit afterwards must not strand that exact accepted receipt.
        self._require()
        self._record(row, "confirmed", result=proof["value"], delivery=row["delivery"] or "unknown",
                     promote=proof.get("origin"), result_text=note, answer=answer)
        return "confirmed"

    def _observe(self, row):
        """One subscription per granted handle. Never invoke a CLI on the guest's clock."""
        self.db.execute("""CREATE TABLE IF NOT EXISTS observation(
            handle TEXT PRIMARY KEY, seq INTEGER, state TEXT, since INTEGER, sampled INTEGER)""")
        self.db.execute("""INSERT INTO observation VALUES(?,?,NULL,0,0)
            ON CONFLICT(handle) DO UPDATE SET seq=excluded.seq,state=NULL,since=0,sampled=0
            WHERE seq!=excluded.seq""", (row["handle"], row["seq"]))
        hint = self.db.execute("SELECT state,since,sampled FROM observation WHERE handle=?",
                               (row["handle"],)).fetchone()
        if (hint["state"] in ("working", "idle", "needs_attention", "exited", "unreadable")
                and type(hint["since"]) is int and type(hint["sampled"]) is int
                and 0 < hint["since"] <= hint["sampled"] <= time.time() <= hint["sampled"] + 120):
            return dict(hint)

    def _activity(self, row):
        target = self.targets[row["target"]]
        slot = target["slots"][row["slot"]]
        origin = json.loads(row["origin"])
        if origin.get("machine_id") != target["machine"]:
            return "unreadable"
        if slot["agent"] == "codex" and origin.get("conversation_id") == "":
            # The first delivery deliberately has no conversation pin until
            # the owner accepts the result. It cannot provide an activity hint.
            return None
        if not origin.get("conversation_id"):
            return "unreadable"
        # _call pins the owning computer. Inspect only the bounded projection
        # and do not follow a renamed, replaced or retuned session.
        args = ["inspect", origin["name"], "--summary"]
        try:
            snap = self._call(target["machine"], [*args, "--work-count"])
        except _OwnerCliFailure:
            # Older CLIs lack the flag. Keep the same deadline and identity
            # checks. A bare idle turn without job evidence still yields no hint.
            snap = self._call(target["machine"], args)
        if (not isinstance(snap, dict) or type(snap.get("schema")) is not int
                or snap["schema"] != 1 or snap.get("agent") != slot["agent"]
                or any(snap.get(k) != origin[k] for k in ("name", "session_id", "run_id", "conversation_id"))
                or any(snap.get(field) != slot[k] for k, field in
                       (("account", "account_id"), ("model", "model"), ("effort", "effort")) if k in slot)):
            return "unreadable"
        if snap.get("process_state") == "exited":
            return "exited"
        if snap.get("runtime_state") != "live" or snap.get("process_state") != "running":
            return "unreadable"
        # A native chooser keeps the turn busy. Its phase is the only
        # evidence of the wait in the content-free inspection.
        if snap.get("activity") == "busy" and snap.get("phase") in ("input", "approval"):
            return "needs_attention"
        if snap.get("activity") == "idle":
            # A native turn can end while owned jobs are still running.
            # Older and compact inspections may have no process sample.
            work = snap.get("process_work")
            count = work.get("count") if isinstance(work, dict) else None
            if type(count) is int and 0 <= count < 2**64:
                return "working" if count else "idle"
            return None
        return {"busy": "working", "attention": "needs_attention"}.get(snap.get("activity"), "unreadable")

    def _sample(self, waiting, deadline):
        def pending(row):
            return self.db.execute("""SELECT * FROM effects WHERE seq=? AND generation=?
                AND op='send' AND state='confirmed' AND delivery='submitted' AND result IS NULL""",
                                   (row["seq"], self.generation)).fetchone() == row

        # A failed poll consumes its turn without extending the freshness
        # of an earlier observation. Keep one attempt per granted handle.
        for _ in range(4):
            if not waiting or time.monotonic() >= deadline:
                return
            with self._lock(), self.db:
                self.db.execute("BEGIN IMMEDIATE")
                if not self.active(self.generation) or session_update.pending(self):
                    return
                self.db.execute("""CREATE TABLE IF NOT EXISTS observation_poll(
                    handle TEXT PRIMARY KEY, seq INTEGER, attempted INTEGER, token TEXT)""")
                now = int(time.time())
                sample = self.db.execute(f"""SELECT o.*,coalesce(p.attempted,o.sampled) AS checked
                    FROM observation o LEFT JOIN observation_poll p ON p.handle=o.handle AND p.seq=o.seq
                    WHERE o.seq IN ({','.join('?' for _ in waiting)}) AND (checked<=? OR checked>?)
                    ORDER BY checked,o.seq LIMIT 1""", (*waiting, now-10, now)).fetchone()
                if sample is None:
                    return
                row = waiting.pop(sample["seq"])
                if row["handle"] != sample["handle"] or not pending(row):
                    continue
                token = _uuid()
                self.db.execute("INSERT OR REPLACE INTO observation_poll VALUES(?,?,?,?)",
                                (row["handle"], row["seq"], now, token))

            # No directory lease or SQLite transaction during the owner read.
            self._read_deadline = deadline
            try:
                state = self._activity(row)
            except (RuntimeError, OSError, subprocess.SubprocessError):
                if (sample["state"] in ("working", "idle", "needs_attention", "exited")
                        and 0 <= time.time() - sample["sampled"] <= 120):
                    continue
                state = "unreadable"
            except (ValueError, KeyError, TypeError):
                state = "unreadable"
            finally:
                self._read_deadline = None
            now = int(time.time())
            since = sample["since"] if (state == sample["state"] and
                                        0 <= now - sample["sampled"] <= 120) else now
            with self._lock(), self.db:
                self.db.execute("BEGIN IMMEDIATE")
                if not self.active(self.generation) or session_update.pending(self):
                    return
                if pending(row):
                    self.db.execute("""UPDATE observation SET state=?,since=?,sampled=?
                        WHERE handle=? AND seq=? AND EXISTS(SELECT 1 FROM observation_poll p
                        WHERE p.handle=observation.handle AND p.seq=observation.seq AND p.token=?)""",
                                    (state, since, now, row["handle"], row["seq"], token))

    def pump(self, *, read_timeout=None, read_budget=None):
        """One external effect at most. Keep slow session IO out of the guest step."""
        budget_end = None if read_budget is None else time.monotonic() + read_budget
        sample_budget = 3 if read_timeout is None else min(3, read_timeout)
        with self._lock(seconds=1):
            self._require()
            observing = self._has("observation")
            # At most 64 slots. Each has one pending start or send plus
            # at most one interrupt. Never hide later rows behind old sends.
            rows = self.db.execute("""SELECT * FROM effects WHERE op='start' AND state IN ('launched','reserved','unknown')
                                      UNION ALL SELECT * FROM effects WHERE op='send' AND result IS NULL
                                      AND state!='refused'
                                      UNION ALL SELECT * FROM effects WHERE op='interrupt'
                                      AND state IN ('reserved','unknown') ORDER BY seq LIMIT 128""").fetchall()
        if rows and read_budget is not None:
            share = read_budget / len(rows)
            read_timeout = share if read_timeout is None else min(read_timeout, share)
        # Yield to the display between owner calls. Another pump may have
        # consumed the row while the lease was released.
        waiting = {}
        for row in rows:
            observed = None
            if row["op"] == "interrupt" and row["state"] == "reserved":
                observed = self._interrupt_proof(row, read_timeout)
            with self._lock(seconds=1):
                self._require()
                current = self.db.execute("SELECT * FROM effects WHERE seq=?", (row["seq"],)).fetchone()
                if current != row:
                    continue
                target = self.targets[row["target"]]
                slot, machine = target["slots"][row["slot"]], target["machine"]
                if read_timeout is not None:
                    self._read_deadline = time.monotonic() + read_timeout
                try:
                    self._require()
                    if row["op"] == "interrupt":
                        self._interrupt(row, machine, observed)
                    elif row["state"] == "reserved":
                        if row["op"] == "start":
                            self._launch(row, machine, slot)
                        else:
                            self._send(row, machine, slot)
                    elif row["op"] == "start":
                        if row["state"] == "unknown":
                            reply = self._provider(machine, "action", self._lookup(machine, row))
                            self._started(row, machine, slot, reply)
                        else:
                            self._bind(row, machine, slot)
                    elif row["state"] == "declining":
                        self._decline(row, machine)
                    elif row["state"] == "unknown":
                        self._recover(row, machine, slot)
                    elif self._collect(row, machine) == "waiting" and observing:
                        waiting[row["seq"]] = row
                except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError):
                    with self.db:
                        self.db.execute("UPDATE effects SET problem='unavailable' WHERE seq=?", (row["seq"],))
                finally:
                    self._read_deadline = None
                if row["state"] == "reserved":
                    state = self.db.execute("SELECT state FROM effects WHERE seq=?", (row["seq"],)).fetchone()
                    if state[0] != "reserved" and (state[0] != "refused" or read_timeout is not None):
                        break

        if waiting or session_events.enabled(self):
            # Spend only the remaining read budget after receipts and dispatch.
            deadline = time.monotonic() + sample_budget
            try:
                if budget_end is not None:
                    deadline = min(deadline, budget_end)
                if waiting:
                    self._sample(waiting, deadline)
                if session_events.enabled(self):
                    session_events.pump(self, deadline)
            except BlockingIOError:
                pass  # Give a concurrent view, update or revocation priority.

    def audit(self, after=0, limit=100):
        """Privileged, bounded operator history. Never expose result tickets or account details."""
        _check(type(after) is int and after >= 0 and type(limit) is int and 1 <= limit <= 100,
               "invalid page")
        rows = self.db.execute("SELECT * FROM effects WHERE seq>? ORDER BY seq LIMIT ?", (after, limit))
        return [dict(seq=r["seq"], id=r["id"], op=r["op"], request=r["request"],
                     state=r["state"], result=r["result"], name=r["name"], stamp=r["stamp"],
                     problem=r["problem"], delivery=r["delivery"],
                     machine=self.targets[r["target"]]["machine"], digest=_hash(r["body"]),
                     generation=r["generation"], program_digest=r["program_digest"],
                     wire_digest=r["wire_digest"]) for r in rows]
