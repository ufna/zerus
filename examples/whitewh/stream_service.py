"""Supervise one reviewed, time-limited WhiteWh Free stream on Linux."""

from contextlib import closing, ExitStack
import json
import os
from pathlib import Path
import re
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import intake
    from control import require
finally:
    sys.path.pop(0)


TABLE = """CREATE TABLE IF NOT EXISTS whitewh_stream(
    slot INTEGER PRIMARY KEY CHECK(slot=1), generation TEXT, scope TEXT,
    deadline INTEGER, revision INTEGER, intent TEXT, state TEXT, progress BLOB, stamp INTEGER)"""
LIVE = ("running", "paused")
MAX_PROGRESS = 16384


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("plan", "serve", "status", "pause", "resume", "stop", "recover"):
        cmd = actions.add_parser(action, allow_abbrev=False)
        cmd.add_argument("--operator", required=True)
        cmd.add_argument("--generation", required=True)
        if action in ("plan", "serve"):
            cmd.add_argument("--until", type=int, required=True)
        if action != "plan":
            cmd.add_argument("--scope", required=action != "status")
        if action in ("pause", "resume", "stop"):
            cmd.add_argument("--revision", type=int, required=True)
    return parser.parse_args(argv)


def current(db, generation):
    # A previous generation can have died while its last row still said
    # running. Only the two live leases can block a new installation.
    if db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='whitewh_stream'").fetchone():
        row = db.execute("""SELECT scope,deadline,revision,intent,state,stamp,
                                   substr(CAST(progress AS BLOB),1,?) AS progress
                            FROM whitewh_stream WHERE slot=1 AND generation=?""",
                         (MAX_PROGRESS + 1, generation)).fetchone()
        require(not row or len(row["progress"]) <= MAX_PROGRESS, "oversize_progress")
        return row


def proposal(host, args):
    """Review the existing grant and its open Free phase without taking a UI offer."""
    require(host.generation == args.generation, "wrong_generation")
    saved = control.operator(host)
    grant = host.db.execute("SELECT program,digest,expires FROM installation").fetchone()
    require(time.time() < args.until <= min(grant["expires"], time.time() + 86400), "invalid_deadline")
    prior = current(host.db, host.generation)
    require(not prior or prior["state"] in ("finished", "interrupted"), "check_previous_service")
    code = grant["program"]
    require(control.recognized(code) and control.digest(code) == grant["digest"], "changed_installation")
    path = host.state_dir / "checkpoint"
    require(path.resolve() == path and path.with_name("checkpoint.initialized").is_file(), "missing_plan")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        meta = intake.checked_team(db, code)
        number = intake.latest_plan(meta)
        phase = meta["phases"][number - 1]
        require(phase.get("free") and phase["released"] and not phase.get("closed")
                and not meta["paused"] and not meta["error"], "need_open_free_phase")
    store = (host.root / "operator.db").lstat()
    scope = dict(api="whitewh.stream/1", operator=str(host.root), generation=host.generation,
                 database=[store.st_dev, store.st_ino],
                 sessionScope=saved["scope_sha"], installation=saved["binding"],
                 team=meta["name"], phase=number, work="all-approved", until=args.until,
                 previous=prior["scope"] if prior else None)
    return dict(scope=scope, scopeSha256=control.digest(control.encode(scope)))


def lease(root, *, create=False):
    # Distinguish a live service from a different watch or run that obtained
    # the operator coordinator after an interruption. Never address a PID.
    path = root / "stream.lease"
    if create:
        os.close(os.open(path, os.O_CREAT | os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600))
    control.session_host._private(path)
    require(path.is_file() and path.stat().st_size == 0, "invalid_lease")
    return control.coordinator(path)


def live(root):
    try:
        with lease(root):
            return False
    except control.Refused as error:
        if str(error) == "coordinator_busy":
            return True
        raise


def checkpoint(host, scope, state, report):
    data = control.encode(report)
    require(len(data) <= MAX_PROGRESS, "oversize_progress")
    with host.db:
        changed = host.db.execute("""UPDATE whitewh_stream SET state=?,progress=?,stamp=?
                                     WHERE slot=1 AND generation=? AND scope=? AND state IN ('running','paused')""",
                                  (state, data, int(time.time()), host.generation, scope))
        require(changed.rowcount == 1, "changed_service")


class Service:
    def __init__(self, args, stack):
        self.args = args
        self.stack = stack
        # Charge validation and any delay acquiring the leases to this run.
        self.end = time.monotonic() + (args.until - time.time())

    def admit(self, host):
        # control.execute already holds the same coordinator as run/watch.
        with host._lock(seconds=1), host.db:
            host.db.execute("BEGIN IMMEDIATE")
            proposal_now = proposal(host, self.args)
            require(proposal_now["scopeSha256"] == self.args.scope, "different_proposal")
            self.pin = self.stack.enter_context(lease(host.root, create=True))
            deadline = min(self.end, time.monotonic() + (self.args.until - time.time()))
            require(time.monotonic() < deadline, "invalid_deadline")
            host.db.execute(TABLE)
            host.db.execute("""INSERT OR REPLACE INTO whitewh_stream
                               VALUES(1,?,?,?,0,'run','running',?,?)""",
                            (host.generation, self.args.scope, self.args.until, b'{}', int(time.time())))
            host._decision("stream", "admitted", digest=self.args.scope)
        return deadline

    def poll(self, host, report):
        if time.time() >= self.args.until:
            return "deadline"
        require(os.path.samestat((host.root / "stream.lease").lstat(), self.pin), "changed_service")
        row = current(host.db, host.generation)
        require(row and row["scope"] == self.args.scope and row["state"] in LIVE, "changed_service")
        if row["intent"] == "stop":
            return "stop"
        state = "paused" if row["intent"] == "pause" else "running"
        if state != row["state"] or control.encode(report) != row["progress"]:
            checkpoint(host, self.args.scope, state, report)
        return row["intent"]

    def finish(self, host, report):
        checkpoint(host, self.args.scope, "finished", report)


def manage(root, args, db):
    """Short, independent controls. Recovery can only retire a dead run."""
    with ExitStack() as stack, db:
        db.execute("BEGIN" if args.action == "status" else "BEGIN IMMEDIATE")
        generation, = db.execute("SELECT generation FROM installation").fetchone()
        require(generation == args.generation, "wrong_generation")
        row = current(db, generation)
        if not row and args.action == "status":
            return dict(status="absent", generation=generation)
        require(row and (args.scope is None or row["scope"] == args.scope), "wrong_service")
        if args.action == "recover":
            stack.enter_context(control.coordinator(root / "operator.db"))
            stack.enter_context(lease(root))
            if row["state"] in LIVE:
                db.execute("UPDATE whitewh_stream SET state='interrupted',stamp=? WHERE slot=1",
                           (int(time.time()),))
                control.session_host._decision(db, "stream", "interrupted", digest=row["scope"])
        elif args.action != "status":
            require(row["state"] in LIVE and row["intent"] != "stop" and live(root), "not_running")
            require(args.revision == row["revision"], "stale_revision")
            if args.action == "resume":
                require(row["state"] == "paused" and row["intent"] == "pause", "not_paused")
            if args.action == "pause":
                require(row["state"] == "running" and row["intent"] == "run", "not_running")
            intent = "run" if args.action == "resume" else args.action
            db.execute("UPDATE whitewh_stream SET intent=?,revision=revision+1 WHERE slot=1", (intent,))
            control.session_host._decision(db, "stream", args.action, digest=row["scope"])
        row = current(db, generation)
        state = row["state"]
        if state in LIVE and not live(root):
            state = "unknown"
        return dict(status=state, generation=generation, scopeSha256=row["scope"],
                    until=row["deadline"], revision=row["revision"], requested=row["intent"],
                    updated=row["stamp"], progress=json.loads(row["progress"]))


def execute(args):
    require(sys.platform == "linux", "linux_required")
    if getattr(args, "scope", None) is not None:
        require(re.fullmatch("[0-9a-f]{64}", args.scope), "invalid_scope")
    if args.action == "serve":
        seconds = args.until - int(time.time())
        require(1 <= seconds <= 86400, "invalid_deadline")
        watch = control.parse(["watch", "--operator", args.operator, "--generation", args.generation,
                               "--seconds", str(seconds), "--until-done"])
        with ExitStack() as stack:
            return dict(control.execute(watch, supervisor=Service(args, stack)), scopeSha256=args.scope)
    root = control.canonical(args.operator)
    control.private(root.parent)
    control.operator_database(root)
    if args.action == "plan":
        with closing(control.OperatorHost(root, cli="/usr/bin/false")) as host, host._lock(seconds=1):
            return proposal(host, args)
    with closing(control.session_host._open(root)) as db:
        return manage(root, args, db)


def main(argv=None):
    try:
        data = control.encode(execute(parse(argv)))
        require(len(data) <= control.LIMIT, "oversize_output")
        print(data.decode("ascii"))
        return 0
    except Exception as error:
        code = str(error) if isinstance(error, control.Refused) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
