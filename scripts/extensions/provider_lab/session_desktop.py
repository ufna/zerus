"""Local installation of reviewed session/1 programs on Linux and macOS.

The existing display registry owns the four slots. Every session approval has
a distinct operator journal. Only the native supervisor may advance one.
"""

from contextlib import closing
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
    from . import channel, desktop, session_views, views
    from .desktop import Failure, _check
    from .protocol import opaque
    from .session_host import Host, _id
else:
    import channel
    import desktop
    import session_views
    import views
    from desktop import Failure, _check
    from protocol import opaque
    from session_host import Host, _id


# Older desktops cannot execute these records as display-only packages.
TABLE = """CREATE TABLE IF NOT EXISTS session_packages(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, installation TEXT UNIQUE NOT NULL,
    digest TEXT NOT NULL, program BLOB NOT NULL CHECK(length(program)<=65536),
    targets INTEGER NOT NULL CHECK(targets BETWEEN 1 AND 4), owner_generation TEXT)"""
PHASES = {"active": "active", "closing": "closing", "enrolling": "enrolling",
          "expired": "expired", "revoked": "ended", "removed": "ended"}


def _header(source):
    line = source.partition("\n")[0]
    _check(line.startswith(desktop.HEADER) and "\r" not in line.removesuffix("\r"))
    return desktop._object(line[len(desktop.HEADER):])


def _manifest(source):
    record = _header(source)
    _check(set(record) == {"api", "id", "name", "targets"}
           and record["api"] == "provider.session/1" and desktop._package(record["id"])
           and record["targets"] in ("1", "2", "3", "4"))
    # The display registry admits exactly two labels and up to 64 bytes.
    # Apply the owner's additional package_identity rules before approval.
    labels = record["id"].split(".")
    _check(labels[0] not in ("studio", "zerus", "review") and
           all(re.fullmatch(r"[a-z][a-z0-9-]{0,39}", part) and not part.endswith("-") for part in labels))
    name = record["name"]
    _check(isinstance(name, str) and 1 <= len(name) <= 64 and name.strip() == name and name.isprintable())
    return record["id"], name


def _folder(scope):
    _check(type(scope) is dict and set(scope) == {"folder", "device", "inode"})
    path = Path(scope["folder"])
    _check(path.is_absolute() and path.resolve(strict=True) == path and str(path) == scope["folder"])
    info = path.lstat()
    _check(stat.S_ISDIR(info.st_mode) and scope["device"] == str(info.st_dev)
           and scope["inode"] == str(info.st_ino), "stale")
    return [info.st_dev, info.st_ino]


def _local(cli):
    _check(Path(cli).is_absolute(), "unavailable")
    owner = subprocess.run([cli, "extension", "provider", "access", "--json"], input=b'{"limit":1}',
                           capture_output=True, timeout=6)
    _check(not owner.returncode and len(owner.stdout) <= 16384, "unavailable")
    machine = json.loads(owner.stdout)["owner"]
    _check(_id(machine), "unavailable")
    return machine


def _verify(host, row):
    info = host.db.execute("SELECT digest,expires,state FROM installation").fetchone()
    _check(_id(host.generation) and host.generation == row["owner_generation"] and info["digest"] == row["digest"]
           and info["state"] in PHASES and len(host.targets) == row["targets"]
           and all("alias" not in target for target in host.targets.values()), "store")
    state = info["state"]
    if state in ("enrolling", "active"):
        owner, = host.db.execute("SELECT machine,alias,approval FROM owners LIMIT 2")
        grant = json.loads(owner["approval"])
        slots, original = [], None
        for key, target in host.targets.items():
            spec, = target["slots"]
            _check(set(spec) == {"folder", "agent", "expected_directory"} and spec["agent"] == "codex"
                   and target["machine"] == owner["machine"] and owner["alias"] is None
                   and (original is None or spec == original), "store")
            original = spec
            slots.append(dict(spec, target=key, slot=0))
        _check(grant["package"] == row["id"] and grant["project"] == str(uuid.UUID(hex=row["installation"]))
               and grant["sha256"] == row["digest"] and grant["generation"] == host.generation
               and grant["owner"] == owner["machine"] and grant["slots"] == slots
               and grant["expires"] == info["expires"] and grant["limit"] == grant["per_hour"] == 128, "store")
    if state == "active" and not host.active(host.generation):
        state = host._status()
    return PHASES[state], info["expires"]


def _root(root, row):
    _check(desktop._hex(row["installation"]), "store")
    return root / ("sessions-" + row["installation"])


def _entry(root, cli, row, *, inventory=False):
    phase, expires = "ready", None
    try:
        source = row["program"].decode()
        _check(sha256(row["program"]).hexdigest() == row["digest"] and
               _manifest(source) == (row["id"], row["name"]) and
               _header(source)["targets"] == str(row["targets"]), "store")
        if row["owner_generation"] is not None:
            with closing(Host(_root(root, row), cli=cli)) as host:
                phase, expires = _verify(host, row)
    except (Failure, OSError, sqlite3.Error, ValueError, KeyError, TypeError, IndexError, RecursionError):
        if not inventory:
            raise Failure("store") from None
        # A damaged operator must not hide another installation's stop button.
        phase = "unavailable"
    # UI pins change on every state transition. The operator owns its
    # separate UUID, which is not an identifier chosen by the renderer.
    pin = sha256((row["installation"] + "/" + phase).encode()).hexdigest()[:32]
    return dict(id=row["id"], name=row["name"], digest=row["digest"], generation=pin,
                enabled=phase == "active", session=dict(targets=row["targets"], phase=phase, expires=expires))


def _enroll(root, db, cli, row, scope, machine):
    pin = _folder(scope)
    # Allocate a fresh journal on every pre-contact attempt. A crash before
    # the registry commit can leave an inert file, never a live grant.
    installation = opaque()
    target = dict(machine=machine, slots=[dict(agent="codex", folder=scope["folder"],
                                              expected_directory=pin)])
    review = dict(package=row["id"], project=str(uuid.UUID(hex=installation)),
                  sha256=row["digest"], limit=128, expires=int(time.time()) + 86400,
                  targets=[target] * row["targets"])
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
        # Never contact an owner before a reopenable registration. Losing
        # the response cannot authorize a second grant under a fresh key.
        changed = db.execute("UPDATE session_packages SET owner_generation=?,installation=? "
                             "WHERE installation=? AND owner_generation IS NULL",
                             (host.generation, installation, row["installation"]))
        _check(changed.rowcount == 1, "stale")


def _records(db):
    if not db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='session_packages'").fetchone():
        return {}
    result = {}
    for row in db.execute("SELECT * FROM session_packages ORDER BY id LIMIT 5"):
        _check(len(result) < 4 and type(row["program"]) is bytes and len(row["program"]) <= 65536
               and desktop._hex(row["installation"]) and desktop._hex(row["digest"], 64)
               and desktop._package(row["id"]), "store")
        result[row["id"]] = row
    return result


def _tick(host):
    # The issuer lock serializes ticks across overlapping desktop processes.
    # Pump may observe work from before a crash. It never replays delivery.
    fd = os.open(host.root / "tick.lock", os.O_CREAT | os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        host.pump()
        step = host.step()
        return {"idle": step.get("idle") is True}
    finally:
        os.close(fd)


def dispatch(root, req, *, cli):
    op = req.get("op")
    if op == "probe":
        return desktop.dispatch(root, req)
    display = op == "display"
    body = req.get("request") if display else req
    _check(type(body) is dict)
    if display:
        _check(set(req) == {"op", "request"} and len(json.dumps(body).encode()) <= channel.MAX_BYTES)
    if op == "add":
        _check(set(req) == {"op", "source"} and isinstance(req["source"], str))
        header = _header(req["source"])
    machine = _local(cli) if op == "enable" and "scope" in req else None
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
                package, name, source = desktop._validate(req["source"], _manifest)
                with db:
                    db.execute(TABLE)
                    db.execute("INSERT INTO session_packages VALUES(?,?,?,?,?,?,NULL)",
                               (package, name, opaque(), sha256(source).hexdigest(),
                                source, int(header["targets"])))
                sessions = _records(db)
            else:
                base.add(*desktop._validate(req["source"]))
        if op == "add" or body == {"op": "list"}:
            items = base.catalog()["providers"] + [_entry(root, cli, r, inventory=True) for r in sessions.values()]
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
                    [_entry(root, cli, r, inventory=True) for r in sessions.values()], key=lambda x: x["id"])}
        entry = _entry(root, cli, row)
        phase = entry["session"]["phase"]
        if display:
            _check(phase == "active", "unavailable")
        else:
            fields = {"op", "id", "generation"}
            if op == "enable":
                fields.update(("scope", "digest"))
            _check(set(req) == fields)
            _check(entry["generation"] == req["generation"], "stale")
            if op == "enable":
                _check(phase == "ready" and req["digest"] == row["digest"], "stale")
                _enroll(root, db, cli, row, req["scope"], machine)
                row = db.execute("SELECT * FROM session_packages WHERE id=?", (name,)).fetchone()
            elif op == "remove":
                _check(phase in ("ready", "ended"), "stale")
                if phase == "ended":
                    with closing(Host(_root(root, row), cli=cli)) as host:
                        host.remove()
                with db:
                    db.execute("DELETE FROM session_packages WHERE installation=?", (row["installation"],))
            elif op == "disable":
                _check(phase in ("active", "enrolling", "expired", "closing"), "stale")
            else:
                _check(op == "tick" and phase == "active", "stale")
    # Neither a slow owner nor module work may monopolize the manager.
    if op != "remove":
        with closing(Host(_root(root, row), cli=cli)) as host:
            _verify(host, row)
            if display:
                project = str(uuid.UUID(hex=row["installation"]))
                return session_views.SessionViews.installed(host, name, project).request(body)
            if op == "tick":
                host.desktop_limits = True
                return _tick(host)
            if op == "enable":
                host.enroll()
            else:
                host.revoke()
    return dispatch(root, {"op": "list"}, cli=cli)


def main():
    cli = sys.argv.pop(2)
    desktop.main(lambda root, req: dispatch(root, req, cli=cli))
