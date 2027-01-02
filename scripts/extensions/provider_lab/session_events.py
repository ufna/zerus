"""Private, bounded session feed. A guest cursor never reaches a native journal."""

import json
import secrets
import subprocess
import time

if __package__:
    from . import session_update
else:
    import session_update


WINDOW = 512
PAGE = 16
NATIVE = ("turn_started", "turn_ended", "attention", "attention_cleared", "exit")


def enabled(host):
    return host._has("event_stream") and host.db.execute(
        "SELECT 1 FROM event_stream WHERE generation=?", (host.generation,)).fetchone() is not None


def _enable(host):
    db = host.db
    if not host._has("event_stream"):
        # Subscription is optional. Persist a single cursor per installation.
        db.execute("""CREATE TABLE event_stream(generation TEXT NOT NULL,
                      cursor INTEGER NOT NULL, floor INTEGER NOT NULL)""")
        db.execute("""CREATE TABLE session_events(seq INTEGER PRIMARY KEY, kind TEXT NOT NULL,
                      session TEXT, id TEXT)""")
        db.execute("""CREATE TABLE event_sources(handle TEXT PRIMARY KEY, cursor INTEGER,
                      checked INTEGER NOT NULL, token TEXT, status TEXT, last TEXT,
                      uncovered INTEGER NOT NULL DEFAULT 0)""")
        db.execute("INSERT INTO event_stream VALUES(?,0,0)", (host.generation,))
    elif not enabled(host):
        # A successor never reads a predecessor's events. Leave a hole so
        # its restored checkpoint cannot mistake an old cursor for a fresh one.
        _gap(db)
        db.execute("DELETE FROM event_sources")
        db.execute("UPDATE event_stream SET generation=?", (host.generation,))


def _gap(db):
    db.execute("DELETE FROM session_events")
    db.execute("UPDATE event_stream SET floor=cursor+1,cursor=cursor+1")


def _write(db, changes):
    cursor, floor = db.execute("SELECT cursor,floor FROM event_stream").fetchone()
    records = []
    for kind, handle, effect in changes:
        cursor += 1
        records.append((cursor, kind, handle, effect))
    if records:
        floor = max(floor, cursor - WINDOW)
        db.executemany("INSERT INTO session_events VALUES(?,?,?,?)", records)
        db.execute("UPDATE event_stream SET cursor=?,floor=?", (cursor, floor))
        db.execute("DELETE FROM session_events WHERE seq<=?", (floor,))


def effect(host, row, state, result=None):
    """Called in the same transaction as the original effect and its receipt."""
    if state == row["state"] and result is None:
        return  # Updating a diagnostic cannot create another delivery event.
    if state == "unknown" and row["op"] == "send" and enabled(host):
        # Do not delay a reviewed send for an optional observation. A baseline
        # acquired later may have skipped this turn, even if its own reply was
        # in flight when this transaction committed. Report the gap on catch-up.
        host.db.execute("""INSERT INTO event_sources(handle,checked,uncovered) VALUES(?,0,1)
            ON CONFLICT(handle) DO UPDATE SET uncovered=1 WHERE cursor IS NULL""", (row["handle"],))
        return
    if state not in ("confirmed", "refused") or not enabled(host):
        return
    if state == "refused":
        kind = "refused"
    elif result is not None:
        kind = "result"
    else:
        kind = row["op"]
    # A refused start has never given the guest a session handle.
    handle = None if row["op"] == "start" and state == "refused" else row["handle"]
    _write(host.db, [(kind, handle, row["id"])])


def read(host, request):
    """Read the high-water mark and corresponding rows in one host transaction."""
    _enable(host)
    db = host.db
    cursor, floor = db.execute("SELECT cursor,floor FROM event_stream").fetchone()
    if request["op"] == "events":
        after = request["after"]
        if after < floor or after > cursor:
            return {"gap": True}
        rows = db.execute("SELECT * FROM session_events WHERE seq>? ORDER BY seq LIMIT ?",
                          (after, PAGE)).fetchall()
        return dict(events=[dict(r) for r in rows], gap=False, cursor=rows[-1]["seq"] if rows else after)
    # The source operator permits 64 total slots. Include unresolved sends
    # even before submission. Only the exact receipt can settle those.
    rows = db.execute("""SELECT s.handle,q.id AS active,s.problem,p.status,p.last FROM effects s INDEXED BY one_start
        LEFT JOIN effects q ON q.handle=s.handle AND q.op='send' AND q.result IS NULL AND q.state!='refused'
        LEFT JOIN event_sources p ON p.handle=s.handle
        WHERE s.op='start' AND s.state='confirmed' ORDER BY s.seq LIMIT 64""")
    sessions = []
    for row in rows:
        status = "retired" if row["problem"] in ("result_abandoned", "first_not_offered") else row["status"]
        sessions.append(dict(handle=row["handle"], active=row["active"], source=status or "pending",
                             last=row["last"]))
    return dict(cursor=cursor, sessions=sessions)


def _page(reply, after):
    """Reject the entire read on a malformed owner reply, including unknown fields."""
    if not isinstance(reply, dict) or set(reply) != {"cursor", "gap", "events"}:
        raise ValueError("invalid event page")
    cursor, gap, events = reply["cursor"], reply["gap"], reply["events"]
    if (type(cursor) is not int or not 0 <= cursor < 2**63 or type(gap) is not bool
            or type(events) is not list or len(events) > 64 or (gap or after is None) and events
            or after is not None and not gap and cursor < after):
        raise ValueError("invalid event cursor")
    last = after
    for event in events:
        if (not isinstance(event, dict) or set(event) != {"seq", "kind"}
                or type(event["seq"]) is not int or not last < event["seq"] <= cursor
                or event["kind"] not in NATIVE):
            raise ValueError("invalid lifecycle event")
        last = event["seq"]
    return cursor, gap, [event["kind"] for event in events]


def _take(host, now):
    # At most 64 starts per installation. Give a slow owner its turn in the
    # rotation without holding the operator lease during any SSH or CLI call.
    db = host.db
    row = db.execute("""SELECT s.handle,s.target,s.slot,s.origin,p.cursor,p.status,p.last
        FROM effects s INDEXED BY one_start LEFT JOIN event_sources p ON p.handle=s.handle
        WHERE s.op='start' AND s.state='confirmed'
        AND coalesce(s.problem,'') NOT IN ('result_abandoned','first_not_offered')
        AND coalesce(p.status,'')!='exited'
        AND (p.checked IS NULL OR p.checked>? OR p.checked<=? -
             CASE p.status WHEN 'unsupported' THEN 60000 ELSE 2000 END)
        ORDER BY p.checked,s.seq LIMIT 1""", (now, now)).fetchone()
    if row is None:
        return None
    token = secrets.token_hex(16)
    db.execute("""INSERT INTO event_sources(handle,checked,token) VALUES(?,?,?)
                ON CONFLICT(handle) DO UPDATE SET checked=excluded.checked,token=excluded.token""",
               (row["handle"], now, token))
    machine = host.targets[row["target"]]["machine"]
    query = dict(host._owner(machine), owner=machine, origin=json.loads(row["origin"]),
                 target=row["target"], slot=row["slot"], after=row["cursor"])
    return row, token, machine, query


def _poll(host, row, machine, query):
    after = row["cursor"]
    if after is None:
        description = host._call(machine, ["extension", "provider", "--describe"])
        authority = description.get("sessionAuthority")
        if (not isinstance(authority, dict) or authority.get("api") != "session.owner/1"
                or type(authority.get("events")) is not int or authority["events"] != 1):
            return "unsupported", after, False, []
    elif not query["origin"]["conversation_id"]:
        # A first Codex conversation must be proven by the original result.
        if host._provisional_exit(machine, query["origin"]):
            return "exited", after, False, ["exit"]
        return "pending", after, False, []
    page = host._event_page(machine, row, query)
    if page is None:
        return "exited", after, False, ["exit"]
    cursor, gap, kinds = _page(page, after)
    source = "pending" if not query["origin"]["conversation_id"] else "available"
    return source, cursor, gap, kinds


def pump(host, deadline):
    for _ in range(4):
        if time.monotonic() >= deadline:
            return
        with host._lock(), host.db:
            host.db.execute("BEGIN IMMEDIATE")
            if not host.active(host.generation) or not enabled(host) or session_update.pending(host):
                return
            item = _take(host, int(time.time() * 1000))
            if not item:
                return
        row, token, machine, query = item
        host._read_deadline = deadline
        try:
            status, cursor, gap, kinds = _poll(host, row, machine, query)
        except (RuntimeError, ValueError, OSError, subprocess.SubprocessError):
            status, cursor, gap, kinds = "unavailable", row["cursor"], False, []
        finally:
            host._read_deadline = None
        with host._lock(), host.db:
            db = host.db
            db.execute("BEGIN IMMEDIATE")
            if not host.active(host.generation) or not enabled(host) or session_update.pending(host):
                return
            if cursor is not None and row["cursor"] is None:
                # The send may have happened while the native read was outside
                # the lease. Check the current record in this same transaction.
                gap = gap or db.execute("""SELECT 1 FROM event_sources
                    WHERE handle=? AND token=? AND uncovered=1""", (row["handle"], token)).fetchone() is not None
            last = kinds[-1] if kinds else None if gap else row["last"]
            updated = db.execute("""UPDATE event_sources SET cursor=?,status=?,last=?,token=NULL,
                uncovered=CASE WHEN ? IS NULL THEN uncovered ELSE 0 END
                WHERE handle=? AND token=? AND EXISTS(
                 SELECT 1 FROM effects s WHERE s.handle=event_sources.handle AND s.op='start'
                 AND s.state='confirmed' AND s.origin=?
                 AND coalesce(s.problem,'') NOT IN ('result_abandoned','first_not_offered'))""",
                (cursor, status, last, cursor, row["handle"], token, row["origin"]))
            if updated.rowcount:
                if gap:
                    _gap(db)
                _write(db, [(kind, row["handle"], None) for kind in kinds])
