"""Extend a live installation's time without changing any grant or budget.

The scheduler stays fenced until every owner confirms the same deadline.
"""

from hashlib import sha256
import json
import subprocess
import time
import uuid

if __package__:
    from .desktop import Failure, _check
    from .session_host import _bytes, _id, _interrupt_capable
else:
    from desktop import Failure, _check
    from session_host import _bytes, _id, _interrupt_capable


_TABLE = """CREATE TABLE IF NOT EXISTS renewals(
    seq INTEGER PRIMARY KEY, approved INTEGER NOT NULL,
    previous INTEGER UNIQUE NOT NULL, expires INTEGER UNIQUE NOT NULL,
    requests BLOB NOT NULL, acknowledged BLOB NOT NULL, scope TEXT NOT NULL,
    applied INTEGER)"""


def _scope(host, owners, previous, expires, requests):
    # No key appears in the renewal journal. Placements and approvals
    # are checked separately against the registration.
    pins = [[r["machine"], r["grant_id"], sha256(r["approval"]).hexdigest()] for r in owners]
    return sha256(_bytes([host.generation, pins, previous, expires, requests])).hexdigest()


def latest(host):
    if host._has("renewals"):
        return host.db.execute("SELECT * FROM renewals ORDER BY seq DESC LIMIT 1").fetchone()


def verify(host, owners, initial, info):
    """Check only the current decision and its immediate predecessor."""
    item = latest(host)
    if not item:
        _check(initial == info["expires"] and info["state"] != "renewing", "store")
        return
    before, after = item["previous"], item["expires"]
    requests, done = json.loads(item["requests"]), json.loads(item["acknowledged"])
    _check(isinstance(requests, dict) and list(requests) == [r["machine"] for r in owners]
           and all(_id(value) for value in requests.values())
           and isinstance(done, list) and done == sorted(set(done)) and set(done) <= requests.keys()
           and initial <= before < after <= item["approved"] + 86400 and item["approved"] < before
           and _scope(host, owners, before, after, requests) == item["scope"], "store")
    if item["seq"] == 1:
        _check(before == initial, "store")
    else:
        _check(host.db.execute("SELECT 1 FROM renewals WHERE seq=? AND expires=? AND applied IS NOT NULL",
                               (item["seq"] - 1, before)).fetchone(), "store")
    if item["applied"] is not None:
        _check(info["state"] != "renewing" and info["expires"] == after
               and len(done) == len(requests) and item["applied"] < before, "store")
    else:
        _check(info["state"] in ("renewing", "closing", "revoked") and info["expires"] == before, "store")


def _live(host, previous):
    return host.expires == previous and time.time() < previous and time.monotonic() < host._until


def _proposal(owner, previous, expires, requests):
    return dict(grant=owner["grant_id"], request=requests[owner["machine"]], expires=expires,
                approval=dict(json.loads(owner["approval"]), expires=previous))


def _begin(host, owners, previous, expires, window):
    # Read-only checks use the same trusted owner and approval as enrollment.
    # No extension is applied until the request IDs and decision are durable.
    requests = {r["machine"]: str(uuid.uuid4()) for r in owners}
    program, = host.db.execute("SELECT program FROM installation").fetchone()
    documents = host.document_bytes(program)
    host.cli_timeout = 6
    for owner in owners:
        description = host._call(owner["machine"], ["extension", "provider", "--describe"])
        api = description.get("sessionAuthority")
        _check(isinstance(api, dict) and api.get("api") == "session.owner/1" and api.get("renew") is True,
               "settings_unsupported")
        if documents:
            _check(type(api.get("documentBytes")) is int and api["documentBytes"] == documents,
                   "settings_unsupported")
        body = _proposal(owner, previous, expires, requests)
        if any("interrupt" in slot for slot in body["approval"]["slots"]):
            _check(_interrupt_capable(api), "settings_unsupported")
        if any("server" in slot for slot in body["approval"]["slots"]):
            _check(api.get("modelServer") is True and api.get("observedModel") is True, "settings_unsupported")
        _check(len(_bytes(body)) <= 262144, "stale")
        eligible = host._provider(owner["machine"], "renew", dict(body, check=True))
        _check(eligible == dict(status="eligible", grant=body["grant"], request=body["request"],
                                expires=expires), "stale")
    with window, host.db:
        host.db.execute("BEGIN IMMEDIATE")
        approved = int(time.time())
        _check(_live(host, previous) and expires <= approved + 86400, "stale")
        changed = host.db.execute("UPDATE installation SET state='renewing' WHERE generation=? "
                                  "AND expires=? AND state='active'", (host.generation, previous))
        _check(changed.rowcount == 1, "stale")
        host.db.execute(_TABLE)
        host.db.execute("""INSERT INTO renewals(approved,previous,expires,requests,acknowledged,scope)
                         VALUES(?,?,?,?,?,?)""", (approved, previous, expires, _bytes(requests), _bytes([]),
                                                  _scope(host, owners, previous, expires, requests)))
        if host._has("view_tickets"):
            host.db.execute("UPDATE view_tickets SET status='stale' WHERE activation=? AND status IS NULL",
                            (host.generation,))


def _fence(host):
    # Disable can still close all original grants after a lost reply.
    host.db.execute("UPDATE installation SET state='closing' WHERE generation=? AND expires=? "
                    "AND state='renewing'", (host.generation, host.expires))


def expired(host):
    """Latch an observed lapse even when some owners received the later deadline."""
    if _live(host, host.expires):
        return False
    with host.db:
        _fence(host)
    return True


def extend(host, owners, req, phase, window):
    """Called under the operator lease. No registry or SQLite lock spans owner I/O."""
    previous, expires = req["previous"], req["expires"]
    _check(type(previous) is int and type(expires) is int
           and _live(host, previous) and previous < expires <= int(time.time()) + 86400, "stale")
    if phase == "active":
        try:
            _begin(host, owners, previous, expires, window)
        except (RuntimeError, ValueError, subprocess.SubprocessError) as error:
            raise Failure("stale" if isinstance(error, ValueError) else "unavailable") from error
    host.cli_timeout = 9
    item = latest(host)
    _check(item and (item["previous"], item["expires"], item["applied"]) == (previous, expires, None), "stale")
    requests = json.loads(item["requests"])
    done = set(json.loads(item["acknowledged"]))
    for owner in owners:
        machine = owner["machine"]
        if machine in done:
            continue
        if host._status() != "renewing" or not _live(host, previous):
            with host.db:
                _fence(host)
            return
        body = _proposal(owner, previous, expires, requests)
        try:
            answer = host._provider(machine, "renew", body)
        except (RuntimeError, ValueError, OSError, subprocess.SubprocessError):
            return  # The same immutable decision can be resumed from Settings.
        if answer == {"status": "closed"}:
            with host.db:
                _fence(host)
            return
        if answer != dict(status="renewed", grant=body["grant"], request=body["request"], expires=expires):
            return
        done.add(machine)
        with host.db:
            host.db.execute("UPDATE renewals SET acknowledged=? WHERE seq=?", (_bytes(sorted(done)), item["seq"]))
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        applied = int(time.time())
        if not _live(host, previous):
            _fence(host)
            return
        changed = host.db.execute("UPDATE installation SET state='active',expires=? WHERE state='renewing' "
                                  "AND generation=? AND expires=?", (expires, host.generation, previous))
        _check(changed.rowcount == 1, "stale")
        host.db.execute("UPDATE renewals SET applied=? WHERE seq=?", (applied, item["seq"]))
