"""Ask a single local Lead for a private plan. No team work is authorized here."""

from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import secrets
import stat
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import configure
    import control
    from control import Refused, canonical, digest, encode, private, require
finally:
    sys.path.pop(0)


@contextmanager
def directory(slot):
    """Anchor all exchanges in the original, private planning directory."""
    path = canonical(slot["folder"])
    private(path)
    control.outside_checkout(path / "brief-1.txt")
    fd = os.open(path, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        require(slot.get("expected_directory") == [info.st_dev, info.st_ino], "changed_folder")
        yield fd
    finally:
        os.close(fd)


def read_at(fd, name, limit):
    def info():
        return os.stat(name, dir_fd=fd, follow_symlinks=False)

    with open(name, "rb", opener=lambda n, f: os.open(
            n, f | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=fd)) as file:
        st = os.fstat(file.fileno())
        require(stat.S_ISREG(st.st_mode) and st.st_uid == os.geteuid() and st.st_nlink == 1
                and not st.st_mode & 0o077 and 0 < st.st_size <= limit, "unsafe_file")
        raw, end = file.read(limit + 1), info()
        require(st.st_size == len(raw) and os.path.samestat(st, end)
                and st.st_ctime_ns == end.st_ctime_ns, "changed_file")
        return raw


def preserve(fd, name, raw):
    """Create once. A changed or incomplete file cannot be resumed by overwriting it."""
    try:
        out = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=fd)
    except FileExistsError:
        require(read_at(fd, name, len(raw)) == raw, "conflicting_file")
    else:
        with os.fdopen(out, "wb") as file:
            file.write(raw)
            file.flush()
            os.fsync(file.fileno())
    os.fsync(fd)


def expect_empty(fd, number):
    try:
        os.stat(f"proposal-{number}.json", dir_fd=fd, follow_symlinks=False)
    except FileNotFoundError:
        return
    raise Refused("occupied_proposal")


def request(host, slot, number, brief):
    raw = control.read(canonical(brief), control.LIMIT)
    require(raw.decode("utf-8").strip() and b"\x00" not in raw, "invalid_brief")
    sha = digest(raw)
    db = host.db
    db.execute("""CREATE TABLE IF NOT EXISTS whitewh_planning(
        number INTEGER PRIMARY KEY, digest TEXT, request TEXT, status TEXT, reply BLOB, proposal BLOB)""")
    row = db.execute("SELECT * FROM whitewh_planning WHERE number=?", (number,)).fetchone()
    if row:
        require(sha == row["digest"], "changed_brief")
        if row["reply"]:
            return completed(host, row)
    else:
        last = db.execute("SELECT * FROM whitewh_planning ORDER BY number DESC LIMIT 1").fetchone()
        require((last is None and number == 1) or
                (last and last["number"] + 1 == number and last["reply"]
                 and "result" in json.loads(last["reply"])), "unexpected_round")
        budget = db.execute("SELECT budget FROM installation").fetchone()[0]
        require(budget >= (2 if number == 1 else 1), "insufficient_budget")
        if not last:
            require(host.step()["status"] == "idle", "unexpected_state")
        with directory(slot) as fd:
            expect_empty(fd, number)
        with db:
            db.execute("INSERT INTO whitewh_planning VALUES(?,?,?,'pending',NULL,NULL)",
                       (number, sha, secrets.token_hex(16)))
        row = db.execute("SELECT * FROM whitewh_planning WHERE number=?", (number,)).fetchone()
    with directory(slot) as fd:
        preserve(fd, f"brief-{number}.txt", raw)
    if row["status"] == "pending":
        value = encode(dict(round=number, sha256=sha)).decode("ascii")
        decision = host.notify(row["request"], value)["status"]
        if decision == "refused":
            # The guest proved absence or refusal. Only a fresh invocation
            # from the operator may try a new notification for the same brief.
            with db:
                db.execute("UPDATE whitewh_planning SET request=? WHERE number=?",
                           (secrets.token_hex(16), number))
            raise Refused("round_not_accepted")
        require(decision == "applied", "unresolved_input")
        with db:
            db.execute("UPDATE whitewh_planning SET status='active' WHERE number=?", (number,))
    return sha


def completed(host, row):
    reply = json.loads(row["reply"])
    if row["proposal"]:
        fd = os.open(host.root, os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            require(os.path.samestat(os.stat("operator.db", dir_fd=fd, follow_symlinks=False),
                                     host.store_pin), "changed_installation")
            preserve(fd, f"plan-{row['number']}.json", row["proposal"])
        finally:
            os.close(fd)
    return reply


def capture(host, slot, reply):
    number = reply["round"]
    raw = None
    if reply["status"] == "ready":
        require(reply.get("result") == 1, "unexpected_result")
        with directory(slot) as fd:
            try:
                data = read_at(fd, f"proposal-{number}.json", configure.PLAN_LIMIT)
                info, _ = configure.plan_bytes(data)
            except (OSError, ValueError, Refused, RecursionError):
                reply["status"] = "invalid"
            else:
                raw = data
                reply.update(proposalSha256=digest(raw), programSha256=info["sha256"],
                             onePass=info["onePass"], overBudget=info["overBudget"])
    with host.db:
        host.db.execute("UPDATE whitewh_planning SET status='complete',reply=?,proposal=? WHERE number=?",
                        (encode(reply), raw, number))
    return completed(host, host.db.execute("SELECT * FROM whitewh_planning WHERE number=?", (number,)).fetchone())


def run(host, args):
    require(1 <= args.round <= 8 and 1 <= args.steps <= 128, "invalid_bounds")
    host._require()
    slot = next(iter(host.targets.values()))["slots"][0]
    sha = request(host, slot, args.round, args.brief)
    if isinstance(sha, dict):
        return sha
    for i in range(args.steps):
        if i:
            time.sleep(1)
        host.check_pins()
        with directory(slot) as fd:
            raw = read_at(fd, f"brief-{args.round}.txt", control.LIMIT)
            require(digest(raw) == sha, "changed_brief")
            # A busy worker can defer a reserved send for many pumps. Only
            # an already attempted send may have produced the output file.
            sent = host.db.execute("SELECT state FROM effects WHERE id=?",
                                   (f"proposal-{args.round}",)).fetchone()
            if not sent or sent[0] == "reserved":
                expect_empty(fd, args.round)
        host.pump(read_timeout=30, read_budget=6)
        reply = host.step()
        require(reply["round"] == args.round and reply["sha256"] == sha, "unexpected_state")
        if reply["status"] in ("ready", "refused"):
            return capture(host, slot, reply)
    return reply


def execute(args):
    require(sys.platform == "linux", "linux_required")
    root = canonical(args.operator, new=args.action in ("plan", "install"))
    private(root.parent)
    if args.action in ("plan", "install"):
        scope, review = control.proposal(root, args.config, planning=True)
        if args.action == "plan":
            return review
        require(args.scope == review["scopeSha256"], "different_proposal")
        return control.install(root, scope, args.scope)

    database = control.operator_database(root)
    with closing(control.session_host._open(root)) as db:
        initial = db.execute("SELECT package FROM control WHERE action='install' ORDER BY seq LIMIT 1").fetchone()
        require(initial and initial[0] == "whitewh.lead", "not_planner")
    if args.action in ("revoke", "remove", "audit", "status"):
        return control.execute(args)
    with control.coordinator(database) as pin, closing(control.WatchHost(root, cli="/usr/bin/false")) as host:
        row = host.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (host.generation,)).fetchone()
        require(row and row["binding"] == control.binding(host, row["cli"], row["cli_sha"], row["scope_sha"]),
                "changed_installation")
        host.cli = row["cli"]
        host.store_pin, host.cli_pin = pin, Path(host.cli).lstat()
        host.check_pins()
        require(control.executable(host.cli) == row["cli_sha"], "changed_cli")
        program, sha = host.db.execute("SELECT program,digest FROM installation").fetchone()
        expected = control.read(configure.BASE.with_name("lead.py"), configure.MAX_SIZE, public=True)
        require(program == expected and digest(expected) == sha, "wrong_program")
        if args.action == "enroll":
            control.enroll(host)
            return control.status(host)
        return run(host, args)


def main(argv=None):
    try:
        parser = control.Parser(description=__doc__, allow_abbrev=False)
        actions = parser.add_subparsers(dest="action", required=True)
        for action in ("plan", "install", "enroll", "run", "status", "revoke", "remove", "audit"):
            sub = actions.add_parser(action, allow_abbrev=False)
            sub.add_argument("--operator", required=True)
            if action in ("plan", "install"):
                sub.add_argument("--config", required=True)
            if action == "install":
                sub.add_argument("--scope", required=True)
            if action == "run":
                sub.add_argument("--round", type=int, required=True)
                sub.add_argument("--brief", required=True)
                sub.add_argument("--steps", type=int, default=1)
            if action == "audit":
                sub.add_argument("--decisions", action="store_true")
                sub.add_argument("--after", type=int, default=0)
                sub.add_argument("--limit", type=int, default=20)
            if action == "remove":
                sub.add_argument("--acknowledge-unresolved", action="store_true")
            if action == "revoke":
                sub.add_argument("--new-cli-sha256")
        reply = encode(execute(parser.parse_args(argv)))
        require(len(reply) <= control.LIMIT, "oversize_output")
        print(reply.decode("ascii"))
        return 0
    except Exception as error:
        print(json.dumps({"error": str(error) if isinstance(error, Refused) else "unavailable"}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
