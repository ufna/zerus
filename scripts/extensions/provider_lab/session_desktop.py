"""Local installation of reviewed session/1 programs on Linux and macOS.

The existing display registry owns the four slots. Every session approval has
a distinct operator journal. Only the native supervisor may advance one.
"""

from contextlib import closing, contextmanager, ExitStack
import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import uuid

if __package__:
    from . import channel, desktop, session_renewal, session_views, views
    from .desktop import Failure, _check
    from .protocol import opaque
    from .session_host import (DEFAULT_OPERATIONS, Host, UnsupportedSchema, UnsupportedSettings, operation_limit,
                               _OwnerCLI, _SESSION_FIELDS, _bytes,
                               _existing_slots, _id, _launch_effort, _server_slot, _session_identity, _session_limits)
else:
    import channel
    import desktop
    import session_renewal
    import session_views
    import views
    from desktop import Failure, _check
    from protocol import opaque
    from session_host import (DEFAULT_OPERATIONS, Host, UnsupportedSchema, UnsupportedSettings, operation_limit,
                              _OwnerCLI, _SESSION_FIELDS, _bytes,
                              _existing_slots, _id, _launch_effort, _server_slot, _session_identity, _session_limits)


MAX_OWNERS = 4


def _table(program_bytes, targets):
    return f"""CREATE TABLE IF NOT EXISTS session_packages(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, installation TEXT UNIQUE NOT NULL,
    digest TEXT NOT NULL, program BLOB NOT NULL CHECK(length(program)<={program_bytes}),
    targets INTEGER NOT NULL CHECK(targets BETWEEN 1 AND {targets}), owner_generation TEXT)"""


# The shared display registry keeps its existing schema and version.
TABLE = _table(channel.SESSION_PROGRAM_BYTES, channel.SESSION_TARGETS)
PHASES = {"active": "active", "renewing": "renewing", "closing": "closing", "enrolling": "enrolling",
          "expired": "expired", "revoked": "ended", "removed": "ended"}


def _legacy_schema(db, sql, error):
    # SQLite stores CREATE TABLE without IF NOT EXISTS. Both supported
    # schemas expose the same columns and differ only in their limits.
    def normalized(statement):
        return "".join(statement.replace("IF NOT EXISTS ", "").split()).lower()

    if normalized(sql) == normalized(TABLE):
        return False
    _check(normalized(sql) == normalized(_table(65536, 4))
           and not db.execute("""SELECT 1 FROM sqlite_schema WHERE tbl_name='session_packages'
                                 AND type IN ('trigger','index') AND sql IS NOT NULL LIMIT 1""").fetchone(),
           error)
    return True


def _upgrade_registry(db):
    # Only the desktop can rebuild the exact old table. Keep the installation
    # and its separate reservations unchanged under the registry lock.
    with db:
        db.execute("BEGIN IMMEDIATE")
        db.execute("ALTER TABLE session_packages RENAME TO previous_session_packages")
        db.execute(TABLE)
        db.execute("""INSERT INTO session_packages
                      SELECT id,name,installation,digest,program,targets,owner_generation
                      FROM previous_session_packages""")
        db.execute("DROP TABLE previous_session_packages")


def _manifest(source):
    record = desktop._header(source)
    _session_limits(record)
    return record["id"], record["name"]


def _limit(row):
    return operation_limit(desktop._header(row["program"].partition(b"\n")[0].decode()))


def _folder(scope):
    _check(type(scope) is dict and set(scope) == {"folder", "device", "inode"}
           and type(scope["folder"]) is str)
    path = Path(scope["folder"])
    _check(path.is_absolute() and path.resolve(strict=True) == path and str(path) == scope["folder"])
    info = path.lstat()
    _check(stat.S_ISDIR(info.st_mode) and scope["device"] == str(info.st_dev)
           and scope["inode"] == str(info.st_ino), "stale")
    return [info.st_dev, info.st_ino]


def _targets(scope, machine, count):
    """Translate the reviewed destinations to ordered, single-use slots."""
    _check(type(scope) is dict and type(count) is int and 1 <= count <= channel.SESSION_TARGETS)
    if "targets" not in scope:
        pin = _folder(scope)
        return [dict(machine=machine, slots=[dict(agent="codex", folder=scope["folder"],
                                                 expected_directory=pin)]) for _ in range(count)]
    _check(set(scope) == {"targets"} and type(scope["targets"]) is list and len(scope["targets"]) == count)
    targets, owners, aliases, folders = [], {}, {}, {}
    for item in scope["targets"]:
        _check(type(item) is dict
               and (item.get("agent") in ("claude", "codex") or item.get("agent") == "kimi" and "selected" in item)
               and type(item.get("computer")) is str and type(item.get("folder")) is str)
        # Native approval binds this choice to this one fresh slot. The
        # owner only receives the resolved directory, never the UI flag.
        individual = "separateFolder" in item
        if individual:
            _check(item["separateFolder"] is True and "selected" not in item)
            item = {key: value for key, value in item.items() if key != "separateFolder"}
        alias, folder = item["computer"], item["folder"]
        spec = dict(agent=item["agent"], folder=folder)
        if "account" in item:
            _check(type(item["account"]) is str and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}", item["account"]))
            spec["account"] = item["account"]
        if "server" in item:
            _check(not alias and _server_slot(item))
            spec.update(server=item["server"], model=item["model"])
        elif "model" in item:
            _check("account" in spec and "selected" not in item and type(item["model"]) is str
                   and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,119}", item["model"]))
            spec["model"] = item["model"]
        if "effort" in item:
            _check("model" in spec and _launch_effort(spec["agent"], item["effort"]))
            spec["effort"] = item["effort"]
        if "selected" in item:
            selected = item["selected"]
            _check(type(selected) is dict and set(selected) == _SESSION_FIELDS
                   and _session_identity(selected, spec["agent"]), "destination")
            spec["selected"] = selected
        if not alias:
            local = {k: v for k, v in item.items()
                     if k not in ("computer", "agent", "account", "model", "effort", "selected", "server")}
            spec["expected_directory"] = _folder(local)
            target = dict(machine=machine, slots=[spec])
        else:
            # Native resolves the registered computer. Only that owner can
            # inspect its directory and pin it during authorization.
            _check(set(item) - {"account", "model", "effort", "selected"} == {"agent", "computer", "machine", "folder"}
                   and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", alias)
                   and _id(item["machine"]) and item["machine"] != machine
                   and aliases.setdefault(alias.lower(), item["machine"]) == item["machine"]
                   and folder.startswith("/") and folder.isprintable() and len(folder.encode()) <= 1024
                   and all(p and p == p.strip() and p not in (".", "..") for p in folder.split("/")[1:]))
            target = dict(machine=item["machine"], alias=alias, slots=[spec])
        _check(owners.setdefault(target["machine"], alias) == alias and len(owners) <= MAX_OWNERS)
        # Only unmarked new sessions use the shared folder per computer.
        if "selected" not in spec and not individual:
            directory = (folder, spec.get("expected_directory"))
            _check(folders.setdefault(target["machine"], directory) == directory)
        targets.append(target)
    return targets


def _resolve(targets, cli):
    """The native selection pins the visible session. Only its owner supplies a process proof."""
    owner = _OwnerCLI(cli)
    owner._read_deadline = time.monotonic() + 12
    resolved = []
    for target in targets:
        slot, = target["slots"]
        if "selected" in slot:
            selected = slot["selected"]
            try:
                origin = owner._query(target["machine"], target.get("alias"),
                                      ["extension", "provider", "origin", selected["name"], "--json"])
            except (RuntimeError, ValueError, OSError, subprocess.SubprocessError) as error:
                raise Failure("destination") from error
            _check(all(origin.get(k) == v for k, v in selected.items()), "destination")
            # Keep the original refusal constraints intact on any failure.
            approved = dict(slot, existing=origin)
            del approved["selected"]
            target = dict(target, slots=[approved])
        resolved.append(target)
    _check(_existing_slots(resolved), "destination")
    return resolved


def _local(cli):
    _check(Path(cli).is_absolute(), "unavailable")
    owner = subprocess.run([cli, "extension", "provider", "access", "--json"], input=b'{"limit":1}',
                           capture_output=True, timeout=6)
    _check(not owner.returncode and len(owner.stdout) <= 16384, "unavailable")
    machine = json.loads(owner.stdout)["owner"]
    _check(_id(machine), "unavailable")
    return machine


def _owners(host):
    rows = host.db.execute("SELECT * FROM owners ORDER BY machine LIMIT ?", (MAX_OWNERS + 1,)).fetchall()
    _check(len(rows) <= MAX_OWNERS, "store")
    return rows


def _registration(host, owners):
    # Pin the ordered slots, routes and every original grant in the separate
    # registry. Old desktops only accept a bare generation UUID and will
    # therefore refuse to drive a customized installation.
    grants = [[r["machine"], r["alias"], sha256(r["approval"]).hexdigest()] for r in owners]
    return host.generation + "/" + sha256(_bytes([list(host.targets.items()), grants])).hexdigest()


def _verified(host, row):
    limit = _limit(row)
    info, = host.db.execute("""SELECT *, (SELECT count(*) FROM (SELECT 1 FROM effects LIMIT ?)) AS spent
                                FROM installation LIMIT 2""", (limit + 1,))
    state = info["state"]
    _check(_id(host.generation) and host.generation == info["generation"] and info["digest"] == row["digest"]
           and state in PHASES and len(host.targets) == row["targets"]
           and info["targets"] == _bytes([Host.session_envelope(row["program"]), list(host.targets.items())])
           and info["program"] == (None if state == "removed" else row["program"])
           and 0 <= info["budget"] == limit - info["spent"], "store")
    project = str(uuid.UUID(hex=row["installation"]))
    original, = host.control(limit=1)
    _check(original["action"] == "install" and original["outcome"] == "approved" and original["version"] == 1
           and original["generation"] == host.generation and original["program_digest"] == row["digest"]
           and original["package"] == row["id"] and original["project"] == project
           and original["scope_digest"] == sha256(info["targets"]).hexdigest()
           and original["budget"] == limit, "store")
    owners = _owners(host)
    custom = row["owner_generation"] != host.generation
    if state == "removed":
        # A crash can leave the registry row after erasing all credentials.
        # Only the final registry deletion is still possible.
        _check((not custom or re.fullmatch(host.generation + "/[a-f0-9]{64}", row["owner_generation"]))
               and all(r["approval"] is None for r in owners), "store")
        return state, info["expires"], None
    session_renewal.verify(host, owners, original["expires"], info)
    if custom:
        _check(row["owner_generation"] == _registration(host, owners), "store")
    else:
        _check(len(owners) == 1 and owners[0]["alias"] is None, "store")
    routes = {r["machine"]: r["alias"] for r in owners}
    _check(_existing_slots(host.targets.values()), "store")
    interrupt = Host.interrupt_enabled(row["program"])
    slots, placements = {}, []
    for key, target in host.targets.items():
        spec, = target["slots"]
        machine = target["machine"]
        _check(_id(machine) and routes[machine] == target.get("alias"), "store")
        if interrupt and spec["agent"] == "codex":
            _check(custom and spec.get("interrupt") is True, "store")
        else:
            _check("interrupt" not in spec, "store")
        if not custom:
            _check(set(target) == {"machine", "slots"} and set(spec) == {"folder", "agent", "expected_directory"}
                   and spec["agent"] == "codex" and target == next(iter(host.targets.values())), "store")
        slots.setdefault(machine, []).append(dict(spec, target=key, slot=0))
        placement = dict(agent=spec["agent"], computer=routes[machine] or "")
        if "existing" in spec:
            placement["name"] = spec["existing"]["name"]
        placements.append(placement)
    _check(slots.keys() == routes.keys(), "store")
    for owner in owners:
        machine = owner["machine"]
        key = json.loads(owner["approval"])["key"]
        grant = dict(package=row["id"], project=project, sha256=row["digest"], generation=host.generation,
                     owner=machine, slots=slots[machine], expires=original["expires"], limit=limit, per_hour=limit, key=key)
        _check(_id(key) and owner["approval"] == _bytes(grant)
               and (owner["grant_id"] is None or _id(owner["grant_id"]) and owner["attempted"])
               and 0 <= owner["closed"] <= owner["attempted"] <= 1
               and (state in ("closing", "revoked") or not owner["closed"])
               and (state != "revoked" or owner["closed"] == owner["attempted"])
               and (state not in ("active", "renewing", "expired") or owner["grant_id"]), "store")
    return state, info["expires"], placements if custom else None


def _verify(host, row):
    with host.db:
        host.db.execute("BEGIN")
        state, expires, placements = _verified(host, row)
    _check(expires == host.expires, "stale")
    if state == "active" and not host.active(host.generation):
        state = host._status()
    if state == "renewing" and session_renewal.expired(host):
        state = "closing"
    return PHASES[state], expires, placements


def _root(root, row):
    _check(desktop._hex(row["installation"]), "store")
    return root / ("sessions-" + row["installation"])


def _note_contact(root, row, machine):
    # Called after feature discovery, before an owner can receive a key.
    # A stale operator may no longer know which approvals require closure.
    with desktop._store(root, False) as db, db:
        saved = db.execute("SELECT contacted FROM session_reservations WHERE installation=? AND closing=0",
                           (row["installation"],)).fetchone()
        _check(saved, "stale")
        owners = sorted(set(json.loads(saved[0])) | {machine})
        _check(len(owners) <= MAX_OWNERS, "store")
        db.execute("UPDATE session_reservations SET contacted=? WHERE installation=?",
                   (_bytes(owners), row["installation"]))


def _progress(db, row):
    if db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='session_reservations'").fetchone():
        return db.execute("SELECT * FROM session_reservations WHERE installation=?",
                          (row["installation"],)).fetchone()
    return None


def _reservations(db, host, row, *, advance=False):
    """Keep the last issued prefix outside the operator's restorable journal."""
    saved = _progress(db, row)
    if not saved or saved["closing"]:
        return False
    spent, limit = saved["spent"], _limit(row)
    if not 0 <= spent <= limit:
        return False
    # Keep the canonical JSON array used by old checkpoints. Bound memory
    # independently of the approved budget, including at the prefix boundary.
    cursor = host.db.execute("""SELECT seq,id,op,request,target,slot,handle,body
                                FROM effects ORDER BY seq LIMIT ?""", (limit + 1,))
    digest = sha256(b"[")
    count = 0
    for stop in (spent, limit + 1):
        while count < stop:
            batch = cursor.fetchmany(min(64, stop - count))
            if not batch:
                break
            if count:
                digest.update(b",")
            digest.update(_bytes([[*r[:-1], sha256(r[-1]).hexdigest()] for r in batch])[1:-1])
            count += len(batch)
        if stop == spent:
            prefix = digest.copy()
            prefix.update(b"]")
            if count != spent or prefix.digest() != saved["digest"]:
                return False
    if count > limit:
        return False
    if advance and count != spent:
        digest.update(b"]")
        with db:
            db.execute("UPDATE session_reservations SET spent=?,digest=? WHERE installation=?",
                       (count, digest.digest(), row["installation"]))
    return True


def _entry(root, cli, row, db, *, inventory=False, ticking=False):
    phase, expires, placements = "ready", None, None
    interrupt = False
    result_limit = 0
    document_limit = 0
    limit = DEFAULT_OPERATIONS
    try:
        header = desktop._header(row["program"].decode())
        _check(sha256(row["program"]).hexdigest() == row["digest"] and
               (header["id"], header["name"]) == (row["id"], row["name"]) and
               header["targets"] == str(row["targets"]), "store")
        _, result_limit = _session_limits(header)
        interrupt = Host.interrupt_enabled(row["program"])
        document_limit = Host.document_bytes(row["program"])
        limit = operation_limit(header)
        if row["owner_generation"] is not None:
            with closing(Host(_root(root, row), cli=cli)) as host:
                phase, expires, placements = _verify(host, row)
                if phase == "renewing":
                    pending = session_renewal.latest(host)["expires"]
                # A tick must check and advance the same prefix under tick.lock
                # immediately before pumping. Avoid reading it twice per tick.
                if not ticking and phase in ("active", "renewing") and placements and not _reservations(db, host, row):
                    # Preserve the route to revoke, never restore spent authority.
                    phase = "closing"
    except (Failure, OSError, sqlite3.Error, ValueError, KeyError, TypeError, IndexError, RecursionError):
        if not inventory:
            raise Failure("store") from None
        # A damaged operator must not hide another installation's stop button.
        phase = "unavailable"
    # UI pins change on every state transition. The operator owns its
    # separate UUID, which is not an identifier chosen by the renderer.
    pin = _display_generation(row, phase)
    session = dict(targets=row["targets"], phase=phase, expires=expires)
    if limit != DEFAULT_OPERATIONS:
        session["operationLimit"] = limit
    if phase == "renewing":
        session["renewUntil"] = pending
    if result_limit:
        session["resultTextBytes"] = result_limit
    if document_limit:
        session["documentBytes"] = document_limit
    if interrupt:
        session["interrupt"] = 1
    if placements is not None:
        session["placements"] = placements
    return dict(id=row["id"], name=row["name"], digest=row["digest"], generation=pin,
                enabled=phase == "active", session=session)


def _enroll(root, db, cli, row, scope, targets):
    # Allocate a fresh journal on every pre-contact attempt. A crash before
    # the registry commit can leave an inert file, never a live grant.
    installation = opaque()
    # Derive the right from the reviewed program. The renderer cannot add
    # rights to a target. Pin the full registration even for one folder.
    interrupt = Host.interrupt_enabled(row["program"])
    if interrupt:
        for target in targets:
            slot, = target["slots"]
            if slot["agent"] == "codex":
                slot["interrupt"] = True
    review = dict(package=row["id"], project=str(uuid.UUID(hex=installation)),
                  sha256=row["digest"], limit=_limit(row), expires=int(time.time()) + 86400,
                  targets=targets)
    # Preview checks run only after user approval. They have no live port
    # and cannot publish a checkpoint or command.
    try:
        display = desktop._Program(row["digest"], session_preview=True)
        result, _ = display.invoke(row["program"], {}, "view", {"surface": "page", "selection": None})
        views.validate(result)
    except channel.ProtocolError as exc:
        raise Failure("invalid") from exc
    with tempfile.TemporaryDirectory() as work:
        source = Path(work) / "copy.py"
        source.write_bytes(row["program"])
        host = Host.prepare(_root(root, {"installation": installation}), source, review, cli=cli)
    with closing(host), db:
        (host.root / "tools.lock").touch(mode=0o600, exist_ok=False)
        # Never issue an approval before a reopenable registration. Losing
        # the response cannot authorize a second grant under a fresh key.
        _check(list(host.targets.values()) == targets, "store")
        custom = "targets" in scope or interrupt
        registration = _registration(host, _owners(host)) if custom else host.generation
        if custom:
            db.execute("""CREATE TABLE IF NOT EXISTS session_reservations(
                       installation TEXT PRIMARY KEY, spent INTEGER NOT NULL, digest BLOB NOT NULL,
                       contacted BLOB NOT NULL, closing INTEGER NOT NULL)""")
            db.execute("INSERT INTO session_reservations VALUES(?,0,?,?,0)",
                       (installation, sha256(_bytes([])).digest(), _bytes([])))
        changed = db.execute("UPDATE session_packages SET owner_generation=?,installation=? "
                             "WHERE installation=? AND owner_generation IS NULL",
                             (registration, installation, row["installation"]))
        _check(changed.rowcount == 1, "stale")


def _display_generation(record, phase):
    return sha256((record["installation"] + "/" + phase).encode()).hexdigest()[:32]


def _records(db, *, upgrade=True):
    schema = db.execute("SELECT sql FROM sqlite_schema WHERE type='table' AND name='session_packages'").fetchone()
    if not schema:
        return {}
    legacy = _legacy_schema(db, schema[0], "store" if upgrade else "unsupported")
    result = {}
    for row in db.execute("SELECT * FROM session_packages ORDER BY id LIMIT 5"):
        _check(len(result) < 4 and type(row["program"]) is bytes
               and len(row["program"]) <= channel.SESSION_PROGRAM_BYTES
               and type(row["targets"]) is int and 1 <= row["targets"] <= channel.SESSION_TARGETS
               and desktop._hex(row["installation"]) and desktop._hex(row["digest"], 64)
               and desktop._package(row["id"]), "store")
        result[row["id"]] = row
    if legacy and upgrade:
        _upgrade_registry(db)
    return result


def _tool_record(root, name, host=None):
    # A kit carries its own SDK version. It may read a compatible registry
    # but must never migrate the desktop's data.
    with desktop._store(root, False, read_only=True) as db:
        record = _records(db, upgrade=False).get(name) if db is not None else None
        _check(record is not None, "stale")
        if host is not None:
            _check(record == host.record, "stale")
            phase, _, placements = _verify(host, record)
            _check(phase == "active" and (not placements or _reservations(db, host, record)), "stale")
        return record


def _tool_busy(error):
    # Python 3.9 lacks sqlite_errorcode. Only the standard lock failures
    # permit another admission attempt.
    return (isinstance(error, BlockingIOError)
            or isinstance(error, Failure) and str(error) == "busy"
            or isinstance(error, sqlite3.OperationalError)
            and str(error) in ("database is locked", "database table is locked"))


def _wait_for_tool_lock(error, deadline):
    if not _tool_busy(error):
        raise error
    remaining = deadline - time.monotonic()
    _check(remaining > 0, "busy")
    time.sleep(min(.05, remaining))


class _ToolJournal(Host):
    """Local trusted operator code only. Never hand this object to a module."""

    desktop_limits = True

    def __init__(self, root, record, deadline):
        self.registry = root
        self.record = record
        self.settle_timeout = 0
        try:
            super().__init__(_root(root, record), cli="/usr/bin/false", upgrade=False)
        except UnsupportedSchema:
            raise Failure("unsupported") from None
        self.review_wait = max(0, deadline - time.monotonic())

    def _no_owner(self, *args, **kwargs):
        raise Failure("unsupported")

    # A companion has no scheduling, session or grant-management role.
    _run = connect = enroll = step = pump = revoke = remove = _no_owner
    recover_start = abandon_result = current_turn = _no_owner

    @contextmanager
    def _lock(self, seconds=0):
        # A reviewed job may need to record its receipt behind a desktop
        # tick. Only retry lease acquisition, never the action under it.
        settling = bool(self.settle_timeout)
        wait = min(100, max(seconds, self.settle_timeout)) if settling else self.review_wait
        until = time.monotonic() + wait
        with ExitStack() as lease:
            try:
                while True:
                    try:
                        lease.enter_context(super()._lock(seconds=max(0, until-time.monotonic())))
                        _tool_record(self.registry, self.record["id"], self)
                        break
                    except (Failure, BlockingIOError, sqlite3.OperationalError) as err:
                        lease.close()
                        _wait_for_tool_lock(err, until)
            finally:
                # Time spent computing the proposal, inside or outside the
                # lease, never reduces the remaining lock wait.
                if not settling:
                    self.review_wait = max(0, until - time.monotonic())
            yield


@contextmanager
def _tool_use(host, mode):
    # Hold a shared lock even between measurements, when no writer lease
    # should be held. Old installations create the lock on first use.
    path = host.root / "tools.lock"
    fd = os.open(path, os.O_CREAT | os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_NOCTTY, 0o600)
    try:
        desktop._private(os.fstat(fd), stat.S_ISREG)
        try:
            fcntl.flock(fd, mode | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Failure("busy") from None
        yield
    finally:
        os.close(fd)


@contextmanager
def local_tool(root, name, digest, *, generation=None):
    """Bind a trusted, same-user SDK tool to an installed journal.

    This is not a request operation. The reviewed tool must bind its own
    proposed action to the returned generation and obtain separate consent.
    Desktop companions pass the public generation seen in the active list.
    Older terminal callers still bind their proposals to the private journal.
    Only the desktop drives ticks. The module receives ordinary notifications.
    """
    _check(isinstance(root, Path) and root.is_absolute() and root.resolve(strict=True) == root
           and desktop._package(name) and desktop._hex(digest, 64), "invalid")
    # Share one pre-approval budget across registry lookup, the initial
    # lease and proposal reads. No consumer code runs in this loop.
    deadline = time.monotonic() + 35
    while True:
        try:
            record = _tool_record(root, name)
            _check(record["digest"] == digest and record["owner_generation"]
                   and (generation is None or generation == _display_generation(record, "active"))
                   and sha256(record["program"]).hexdigest() == digest
                   and _manifest(record["program"].decode()) == (name, record["name"]), "stale")
            host = _ToolJournal(root, record, deadline)
            break
        except (Failure, BlockingIOError, sqlite3.OperationalError) as err:
            _wait_for_tool_lock(err, deadline)
    with closing(host), _tool_use(host, fcntl.LOCK_SH):
        with host._lock():
            host._require()
        yield host


def _tick(host, root, row):
    # The issuer lock serializes ticks across overlapping desktop processes.
    # Pump may observe work from before a crash. It never replays delivery.
    fd = os.open(host.root / "tick.lock", os.O_CREAT | os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if row["owner_generation"] != host.generation:
            # Only pump can contact an owner. Checkpoint every reservation
            # before that call and release the registry before any SSH I/O.
            with desktop._store(root, False) as db:
                _check(db is not None and _reservations(db, host, row, advance=True), "stale")
        # Share the previous 40 s read allowance among pending rows. Leave
        # room in the native 95 s window for one action and the guest step.
        host.pump(read_timeout=10, read_budget=40)
        step = host.step()
        return {"idle": step.get("idle") is True}
    finally:
        os.close(fd)


@contextmanager
def _idle_action(root, row):
    # The caller holds the registry lock. A detached child can still be
    # recording a result even if the desktop that launched it has exited.
    key = sha256(row["id"].encode()).hexdigest()
    receipt = root / f"local-action-{key}.json"
    with ExitStack() as locks:
        try:
            info = receipt.lstat()
        except FileNotFoundError:
            info = None
        if info is not None:
            desktop._private(info, stat.S_ISREG)
            fd = os.open(receipt, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_NOCTTY)
            locks.callback(os.close, fd)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise Failure("busy") from None
            held = os.fstat(fd)
            desktop._private(held, stat.S_ISREG)
            _check(held.st_size <= 16384, "store")
            _check(os.path.samestat(info, held) and os.path.samestat(receipt.lstat(), held), "stale")
        yield (receipt, info) if info is not None else None


@contextmanager
def _renewal_window(root, row, host):
    # Revalidate after discovery. A native review holds the trust file,
    # its child holds the receipt. Don't invalidate a running measurement.
    with desktop._store(root, False) as db:
        _check(db is not None and _records(db).get(row["id"]) == row, "stale")
        if "/" in row["owner_generation"]:
            _check(_reservations(db, host, row, advance=True), "stale")
        pin = _display_generation(row, "active")
        with ExitStack() as locks:
            try:
                fd = os.open(root / f"local-tool-{pin}.json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_NOCTTY)
            except FileNotFoundError:
                pass
            else:
                locks.callback(os.close, fd)
                desktop._private(os.fstat(fd), stat.S_ISREG)
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    raise Failure("busy") from None
            with _idle_action(root, row), _tool_use(host, fcntl.LOCK_EX):
                yield


def _remove_session(root, cli, db, row, phase):
    pin = _display_generation(row, "active")
    with _idle_action(root, row) as receipt:
        if phase == "ended":
            with closing(Host(_root(root, row), cli=cli)) as host:
                host.remove()
        if receipt is not None:
            path, info = receipt
            _check(os.path.samestat(path.lstat(), info), "stale")
            path.unlink()
        (root / f"local-tool-{pin}.json").unlink(missing_ok=True)
        with db:
            if "/" in (row["owner_generation"] or "") and _progress(db, row):
                db.execute("DELETE FROM session_reservations WHERE installation=?", (row["installation"],))
            db.execute("DELETE FROM session_packages WHERE installation=?", (row["installation"],))


def dispatch(root, req, *, cli):
    op = req.get("op")
    contacted = ()
    if op == "probe":
        return desktop.dispatch(root, req)
    display = op == "display"
    body = req.get("request") if display else req
    _check(type(body) is dict)
    if display:
        desktop._check_display(req)
    if op == "add":
        _check(set(req) == {"op", "source"} and isinstance(req["source"], str))
        header = desktop._header(req["source"])
        _check(desktop._package(header.get("id")))
    with desktop._store(root, op == "add") as db:
        if db is None:
            if body == {"op": "list"}:
                return {"providers": []}
            raise Failure("stale")
        base = desktop.Registry(db)
        sessions = _records(db)
        _check(not sessions.keys() & base.records.keys(), "duplicate")
        if op == "add":
            _check(len(sessions) + len(base.records) < 4, "limit")
            _check(header.get("id") not in sessions and header.get("id") not in base.records, "duplicate")
            if header.get("api") == "provider.session/1":
                package, name, source = desktop._validate(req["source"], _manifest, session=True)
                with db:
                    db.execute(TABLE)
                    db.execute("INSERT INTO session_packages VALUES(?,?,?,?,?,?,NULL)",
                               (package, name, opaque(), sha256(source).hexdigest(),
                                source, int(header["targets"])))
                sessions = _records(db)
            else:
                base.add(*desktop._validate(req["source"]))
        if op == "add" or body == {"op": "list"}:
            items = base.catalog()["providers"] + [_entry(root, cli, r, db, inventory=True) for r in sessions.values()]
            if display:
                return {"providers": [v["id"] for v in items if v["enabled"]]}
            return {"providers": sorted(items, key=lambda x: x["id"])}
        name = body.get("provider" if display else "id")
        _check(desktop._package(name))
        row = sessions.get(name)
        if row is None:
            _check(op != "tick", "stale")
            if display:
                if body.get("op") == "groups":
                    return {"status": "unsupported"}
                return base.display(body)
            _check(op in ("enable", "disable", "remove") and "scope" not in req
                   and set(req) == ({"op", "id", "generation", "digest"} if op == "enable"
                                    else {"op", "id", "generation"}))
            base.change(req)
            return {"providers": sorted(base.catalog()["providers"] +
                    [_entry(root, cli, r, db, inventory=True) for r in sessions.values()], key=lambda x: x["id"])}
        entry = _entry(root, cli, row, db, ticking=op == "tick")
        phase = entry["session"]["phase"]
        if display:
            _check(phase == "active", "unavailable")
        else:
            fields = {"op", "id", "generation"}
            if op == "renew":
                fields.update(("previous", "expires", "digest"))
                # The management channel does not carry JSON numbers.
                req = req.copy()
                for key in ("previous", "expires"):
                    _check(type(req.get(key)) is str and re.fullmatch("[1-9][0-9]{0,11}", req[key]))
                    req[key] = int(req[key])
            if op == "enable":
                fields.update(("scope", "digest"))
                # Only a native review for this exact source can opt in.
                # Earlier desktops never acknowledge a result text limit.
                if "resultTextBytes" in entry["session"]:
                    fields.add("resultTextBytes")
                    _check(req.get("resultTextBytes") == str(entry["session"]["resultTextBytes"]))
            if op in ("enable", "renew") and "documentBytes" in entry["session"]:
                fields.add("documentBytes")
                _check(req.get("documentBytes") == str(entry["session"]["documentBytes"]))
            if op in ("enable", "renew") and "operationLimit" in entry["session"]:
                fields.add("operationLimit")
                _check(req.get("operationLimit") == str(entry["session"]["operationLimit"]))
            if op in ("enable", "renew") and "interrupt" in entry["session"]:
                fields.add("interrupt")
                _check(req.get("interrupt") == "1")
            _check(set(req) == fields)
            _check(entry["generation"] == req["generation"], "stale")
            if op == "enable":
                _check(phase == "ready" and req["digest"] == row["digest"], "stale")
            elif op == "renew":
                _check(phase in ("active", "renewing") and row["digest"] == req["digest"]
                       and entry["session"]["expires"] == req["previous"], "stale")
            elif op == "remove":
                _check(phase in ("ready", "ended"), "stale")
                _remove_session(root, cli, db, row, phase)
            elif op == "disable":
                _check(phase in ("active", "renewing", "enrolling", "expired", "closing"), "stale")
                if "/" in row["owner_generation"]:
                    saved = _progress(db, row)
                    if saved:
                        with db:
                            db.execute("UPDATE session_reservations SET closing=1 WHERE installation=?",
                                       (row["installation"],))
                        contacted = json.loads(saved["contacted"])
                    else:
                        contacted = None  # Lost evidence. Close every original key.
            else:
                _check(op == "tick" and phase == "active", "stale")
    # Neither a slow owner nor module work may monopolize the manager.
    if op == "enable":
        targets = _targets(req["scope"], _local(cli), row["targets"])
        targets = _resolve(targets, cli)
        with desktop._store(root, False) as db:
            # Recheck the approved installation after any remote lookups.
            _check(db is not None and _records(db).get(name) == row, "stale")
            _enroll(root, db, cli, row, req["scope"], targets)
            row = db.execute("SELECT * FROM session_packages WHERE id=?", (name,)).fetchone()
    if op != "remove":
        with closing(Host(_root(root, row), cli=cli)) as host:
            _verify(host, row)
            if display:
                project = str(uuid.UUID(hex=row["installation"]))
                return session_views.SessionViews.installed(host, name, project).request(body)
            if op == "tick":
                host.desktop_limits = True
                return _tick(host, root, row)
            if op == "renew":
                with host._lock(seconds=4):
                    # An earlier review may have completed or been revoked
                    # while the user was reading the native dialog.
                    _check(_verify(host, row)[0] == phase, "stale")
                    if phase == "active":
                        # Spare a running tool the wait for remote preflight.
                        # Reacquire these locks at the actual transition.
                        with _renewal_window(root, row, host):
                            pass
                    session_renewal.extend(host, _owners(host), req, phase, _renewal_window(root, row, host))
            elif op == "enable":
                contact = None
                if "/" in row["owner_generation"]:
                    host.cli_timeout = 9
                    contact = lambda machine: _note_contact(root, row, machine)
                try:
                    host.enroll(before_authorize=contact)
                except UnsupportedSettings as error:
                    raise Failure("settings_unsupported") from error
            else:
                # Keep all four revocations inside the native 95 s window.
                # One stalled SSH route must not starve a later owner.
                host.cli_timeout = 15
                host.revoke(attempted=contacted if contacted is not None else [r["machine"] for r in _owners(host)])
    return dispatch(root, {"op": "list"}, cli=cli)


def main():
    cli = sys.argv.pop(2)
    desktop.main(lambda root, req: dispatch(root, req, cli=cli), session_installs=True)
