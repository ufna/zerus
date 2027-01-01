"""Foundry's trusted desktop companion. Never import the installed provider."""

from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import sqlite3
import stat
import sys
import time


HERE = Path(__file__).resolve().parent
MAX_ATTEMPTS = 4
EXHAUSTED = f"All {MAX_ATTEMPTS} attempts were refused. Inspect the operator journal."
sys.path.insert(0, str(HERE))
try:
    from provider_lab import channel, desktop, session_desktop, session_update
finally:
    sys.path.pop(0)


def _plan(host):
    # The batch has one small state row. Avoid loading the source tasks,
    # reading operator history or invoking a worker to initialize a draft.
    path = host.state_dir / "checkpoint"
    if session_update.pending(host) or path.parent.is_symlink():
        raise ValueError()
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > channel.DESKTOP_FILE_LIMIT
            or not stat.S_ISREG(path.with_name("checkpoint.initialized").lstat().st_mode)):
        raise ValueError()
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        if db.execute("PRAGMA user_version").fetchone()[0] not in (1, 2):
            raise ValueError()
        (raw,), = db.execute("SELECT substr(CAST(state AS BLOB), 1, 131073) FROM plan LIMIT 2")
    if len(raw) > 131072:
        raise ValueError()
    plan = json.loads(raw, object_pairs_hook=channel._unique)
    if (plan["status"] not in ("draft", "active", "build", "blocked", "done")
            or type(plan["completed"]) is not int or not 0 <= plan["completed"] <= 30
            or plan["total"] is not None and (type(plan["total"]) is not int or not 24 <= plan["total"] <= 294)
            or "evidence" in plan and not desktop._hex(plan["evidence"], 64)):
        raise ValueError()
    return plan


def _evidence(name):
    path = Path(name)
    if (not name.isprintable() or len(name.encode()) > 1024 or not path.is_absolute()
            or str(path.resolve(strict=True)) != name):
        raise ValueError()
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= 16 * 1024 * 1024:
        raise ValueError()
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_NOCTTY)
    with os.fdopen(fd, "rb") as file:
        if not os.path.samestat(info, os.fstat(fd)):
            raise ValueError()
        data = file.read(info.st_size + 1)
        if len(data) != info.st_size or os.fstat(fd).st_ctime_ns != info.st_ctime_ns:
            raise ValueError()
    return sha256(data).hexdigest()


def _status(plan, unsettled):
    count = plan["total"] if plan["total"] is not None else "pending"
    text = f"Batch {plan['status']}. Accepted {plan['completed']} of 30 jobs. Inventory {count}."
    if "evidence" in plan:
        text += " Recorded evidence SHA-256 " + plan["evidence"] + "."
    elif plan["status"] == "build":
        text += " Waiting for build verification."
    if unsettled:
        text += " An input is unresolved. For an interrupted build verification, choose Recover confirmation."
    return dict(status="done", message=text)


def _admission(host, plan, request):
    # Admission commits both a notification and its control decision before
    # entering the worker. A missing row on its own cannot prove absence.
    # Omit the claim if we cannot check the full audit in one bounded page.
    if host.db.in_transaction:
        return "unavailable"
    with host._lock():
        if host.unsettled() or _plan(host) != plan:
            return "unavailable"
        if host._has("notifications") and host.db.execute(
                "SELECT 1 FROM notifications WHERE request=? LIMIT 1", (request,)).fetchone():
            return "recorded"
        audit = host.control(limit=100)
        if any(row["action"] == "notify" and row["request"] == request for row in audit):
            return "recorded"
        return "absent" if len(audit) < 100 else "partial"


def _unknown():
    return dict(status="unknown", message="Delivery is uncertain. Check batch status and use Recover confirmation.")


def _digest(data):
    return sha256(json.dumps(data, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def _expires(host):
    """Read the effective deadline under the same lease as this proposal."""
    host._require()
    return host.expires


def _deadline(expires):
    return dict(label="Approval expires", value=time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(expires)))


def _pin(record):
    return _digest(["foundry.attest/1", record])


def _payload(record):
    return record["ticket"] + " " + record["evidence"]


def _saved(host, key):
    if host._has("foundry_confirmations"):
        row = host.db.execute("SELECT activation,ticket,evidence,approval,attempt FROM foundry_confirmations "
                              "WHERE request=?", (key,)).fetchone()
        if row:
            return dict(row)


def _matches(record, note):
    return (record and record["activation"] == note["activation"] and desktop._hex(note["guest"])
            and _pin(record)[:32] == note["request"]
            and sha256(_payload(record).encode()).hexdigest() == note["digest"])


def _attempt(host, plan, approval, digest):
    # Only a final refusal for the same approval, value and build ticket
    # makes another attempt available. Every attempt gets a separate review.
    for number in range(1, MAX_ATTEMPTS + 1):
        record = dict(activation=host.generation, ticket=plan["ticket"], evidence=digest,
                      approval=approval, attempt=number)
        pin = _pin(record)
        note = host._has("notifications") and host.db.execute(
            "SELECT * FROM notifications WHERE request=?", (pin[:32],)).fetchone()
        if not (note and note["status"] == "refused" and _matches(record, note)
                and _saved(host, pin[:32]) == record):
            return pin, record
    return None, None


def _remember(host, plan, pin, record, expires):
    # Save just the approved identity and digest. The evidence file can be
    # moved or deleted before a later outcome lookup.
    with host._lock(), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        if (_expires(host) != expires or host.unsettled() or _plan(host) != plan
                or _attempt(host, plan, record["approval"], record["evidence"]) != (pin, record)):
            raise ValueError()
        host.db.execute("""CREATE TABLE IF NOT EXISTS foundry_confirmations(
            request TEXT PRIMARY KEY, activation TEXT, ticket TEXT, evidence TEXT, approval TEXT, attempt INTEGER)""")
        host.db.execute("""INSERT OR IGNORE INTO foundry_confirmations
                           VALUES(:request,:activation,:ticket,:evidence,:approval,:attempt)""",
                        dict(record, request=pin[:32]))
        if _saved(host, pin[:32]) != record:
            raise ValueError()


def _recover(host, request):
    if request["values"] != {}:
        raise ValueError()
    with host._lock():
        expires = _expires(host)
        plan = _plan(host)
        notes = host._has("notifications") and host.db.execute(
            "SELECT * FROM notifications WHERE activation=? AND status='unknown' LIMIT 2",
            (host.generation,)).fetchall()
        if not notes or len(notes) != 1:
            return dict(status="refused", message="There is no pending Foundry confirmation. Check batch status.")
        note = notes[0]
        record = _saved(host, note["request"])
        if (not record or record["ticket"] != plan.get("ticket") or plan["completed"] != 15
                or not desktop._hex(record["ticket"]) or not desktop._hex(record["evidence"], 64)
                or not desktop._hex(record["approval"], 64) or record["attempt"] not in range(1, MAX_ATTEMPTS + 1)
                or not _matches(record, note)):
            raise ValueError()
        committed = plan["status"] == "active" and plan.get("evidence") == record["evidence"] \
            and plan.get("verification") == note["guest"]
        if not committed and (plan["status"] != "build" or "evidence" in plan or "verification" in plan):
            raise ValueError()
        rows = [
            dict(label="Action", value="Look up the original confirmation. Only its recorded outcome can be used."),
            dict(label="Batch", value=f"15 of 30 jobs accepted, {plan['total']} pieces"),
            dict(label="Confirmation attempt", value=str(record["attempt"])),
            dict(label="Evidence SHA-256", value=record["evidence"]),
            dict(label="Batch record", value="Evidence saved" if committed else "Waiting for verification"),
            _deadline(expires),
        ]
        pin = _digest([dict(request, expect=None), record, dict(note), plan["revision"], expires, rows])
        if request["expect"] is None:
            return dict(status="review", scopeSha256=pin, review=rows, lookupOnly=True)
        if request["expect"] != pin:
            return dict(status="refused", message="The pending confirmation changed. Check batch status.")
    # The SDK checks the exact original guest, request, activation and digest
    # again inside its writer transaction. A missing row cannot start work.
    host.settle_timeout = 100
    try:
        status = host.notify(note["request"], _payload(record), lookup_guest=note["guest"])["status"]
    except (Exception, KeyboardInterrupt):
        return _unknown()
    if status == "applied" and committed:
        return dict(status="done", message="The original confirmation was recorded. The batch can continue.")
    if status == "refused" and not committed:
        if record["attempt"] == MAX_ATTEMPTS:
            return dict(status="done", message=EXHAUSTED)
        return dict(status="done", message="The original confirmation was not applied. Review the build again.")
    return _unknown()


def handle(request):
    if (set(request) != {"version", "registry", "provider", "generation", "digest", "operation", "values", "expect"}
            or type(request["version"]) is not int or request["version"] != 1
            or request["provider"] != "example.foundry"
            or not desktop._hex(request["generation"])
            or request["digest"] != sha256((HERE / "foundry.py").read_bytes()).hexdigest()
            or request["expect"] is not None and not desktop._hex(request["expect"], 64)):
        raise ValueError()
    with session_desktop.local_tool(Path(request["registry"]), request["provider"],
                                    request["digest"], generation=request["generation"]) as host:
        if request["operation"] == "recover":
            return _recover(host, request)
        with host._lock():
            plan = _plan(host)
            if request["operation"] == "status" and request["values"] == {} and request["expect"] is None:
                return _status(plan, host.unsettled())
            if request["operation"] != "attest" or set(request["values"]) != {"evidence"}:
                raise ValueError()
            if (plan["status"] != "build" or plan["completed"] != 15 or plan["total"] is None
                    or not desktop._hex(plan["ticket"]) or "evidence" in plan or host.unsettled()):
                return dict(status="refused", message="Check batch status. No build is ready for verification.")

        name = request["values"]["evidence"]
        digest = _evidence(name)
        rows = [
            dict(label="Confirmation", value="I independently verified a successful build for this batch."),
            dict(label="Batch", value=f"15 of 30 jobs accepted, {plan['total']} pieces"),
            dict(label="Evidence file", value=name),
            dict(label="Evidence SHA-256", value=digest),
            dict(label="Effect", value="Record this digest and allow the remaining jobs to run."),
        ]
        approval = _digest([dict(request, expect=None), plan["revision"], rows])
        with host._lock():
            expires = _expires(host)
            pin, record = _attempt(host, plan, approval, digest)
        if record is None:
            return dict(status="refused", message=EXHAUSTED)
        rows.append(dict(label="Confirmation attempt", value=f"{record['attempt']} of {MAX_ATTEMPTS}"))
        rows.append(_deadline(expires))
        # Renewing time requires fresh consent. Keep the notification and
        # attempt identities unchanged, including those from earlier kits.
        scope = _digest(["foundry.review/1", pin, expires])
        notification = pin[:32]
        if request["expect"] is None:
            reply = dict(status="review", scopeSha256=scope, review=rows)
            if _admission(host, plan, notification) == "absent":
                reply["unapplied"] = True
            return reply
        if request["expect"] != scope:
            return dict(status="refused", message="The batch, evidence or deadline changed. Review the current inputs.")
        if _admission(host, plan, notification) in ("recorded", "unavailable"):
            return _unknown()
        _remember(host, plan, pin, record, expires)
        # Foundry rechecks the ticket in the transaction recording the digest.
        # A lost reply never permits a new delivery for this confirmation.
        host.settle_timeout = 100
        try:
            outcome = host.notify(notification, _payload(record))["status"]
        except (Exception, KeyboardInterrupt) as error:
            outcome = "unknown"
            if session_desktop._tool_busy(error):
                try:
                    if _admission(host, plan, notification) == "absent":
                        return dict(status="refused", message="Foundry was busy. No verification was submitted.")
                except (Exception, KeyboardInterrupt):
                    pass  # An unavailable proof leaves delivery uncertain.
        if outcome == "applied":
            return dict(status="done", message="Foundry recorded the verified build and resumed the batch.")
        if outcome == "refused" and record["attempt"] == MAX_ATTEMPTS:
            return dict(status="refused", message=EXHAUSTED)
        if outcome in ("refused", "stale"):
            return dict(status="refused", message="Foundry declined this verification. Check batch status.")
        return _unknown()


if __name__ == "__main__":
    os.umask(0o077)
    try:
        raw = sys.stdin.buffer.read(65537)
        if len(raw) > 65536:
            raise ValueError()
        reply = handle(json.loads(raw, object_pairs_hook=channel._unique))
    except (Exception, KeyboardInterrupt) as error:
        message = "Check the active Foundry installation, its batch and the selected file."
        if isinstance(error, desktop.Failure):
            if str(error) == "busy":
                message = "Foundry is busy. Wait for the current operation to finish, then review again."
            elif str(error) == "unsupported":
                message = "The desktop installation is incompatible with this kit. Use a matching Foundry kit."
        reply = dict(status="refused", message=message)
    print(json.dumps(reply, separators=(",", ":")))
