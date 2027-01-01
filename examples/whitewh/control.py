"""Review and drive a private WhiteWh source installation on Linux."""

import argparse
from contextlib import closing, contextmanager, ExitStack
from copy import deepcopy
import fcntl
import hashlib
import json
import math
import os
from pathlib import Path
import re
import select
import signal
import sqlite3
import stat
import sys
import time

KIT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(KIT / "examples/whitewh"), str(KIT)]
try:
    from configure import BASE, DEFAULT_OPERATIONS, MAX_OPERATIONS, MAX_SIZE, operation_limit, recognized, source_pin
    from import_fork import unique
    from source_archive import exportable
    from scripts.extensions.provider_lab import channel, session_host, session_update, session_views
finally:
    del sys.path[:2]

PAGE = dict(provider="whitewh.teams", surface="page", selection=None)
LIMIT = 128 * 1024


class Refused(Exception):
    """Only fixed, local error codes may reach the console."""


def require(condition, code):
    if not condition:
        raise Refused(code)


def digest(value):
    return hashlib.sha256(value).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def canonical(value, *, new=False):
    path = Path(value)
    require(path.is_absolute() and str(path) == value and value.isprintable()
            and path.resolve(strict=not new) == path, "noncanonical_path")
    if new:
        require(not os.path.lexists(path), "occupied_path")
    return path


def private(path):
    session_host._private(path)
    require(path.is_dir(), "private_directory_required")


def outside_checkout(path):
    require(not any(p.name == ".git" or os.path.lexists(p / ".git") for p in path.parents),
            "external_storage_required")


def read(path, limit, *, public=False):
    with open(path, "rb", opener=lambda p, f: os.open(p, f | os.O_NOFOLLOW | os.O_NONBLOCK)) as src:
        info = os.fstat(src.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= limit
                and (public or (info.st_uid == os.geteuid() and not info.st_mode & 0o077)),
                "invalid_private_file")
        data = src.read(limit + 1)
        end = path.lstat()
        require(len(data) == info.st_size and os.path.samestat(end, info)
                and end.st_ctime_ns == info.st_ctime_ns, "changed_file")
        return data


def executable(value):
    path = canonical(value)
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_uid in (0, os.geteuid())
            and not info.st_mode & 0o022 and os.access(path, os.X_OK)
            and 0 < info.st_size <= 512 << 20, "invalid_cli")
    with path.open("rb") as stream:
        hasher = hashlib.sha256()
        for _ in range((info.st_size + 1048575) // 1048576):
            hasher.update(stream.read(1048576))
        end = path.lstat()
        require(stream.tell() == info.st_size and os.path.samestat(end, info)
                and end.st_ctime_ns == info.st_ctime_ns, "changed_cli")
        return hasher.hexdigest()


def check_budget(review, program):
    """Keep the original ceiling for ordinary programs and require an exact larger grant."""
    limit = review["limit"]
    require(type(limit) is int and 1 <= limit <= MAX_OPERATIONS and review.get("per_hour", 1) <= limit,
            "invalid_budget")
    require(operation_limit(program) == max(DEFAULT_OPERATIONS, limit), "different_operation_limit")


def proposal(root, config, *, planning=False):
    """No executable candidate, project code or owner is invoked during review."""
    path = canonical(config)
    private(path.parent)
    outside_checkout(path)
    outside_checkout(root)
    data = json.loads(read(path, LIMIT).decode("utf-8"), object_pairs_hook=unique)
    program = BASE.with_name("lead.py") if planning else canonical(data.pop("program"))
    if not planning and program != BASE:
        private(program.parent)
        outside_checkout(program)
    cli = data.pop("cli")
    require(set(data) - {"per_hour"} == {"project", "limit", "expires", "targets"}, "invalid_config")
    code = read(program, MAX_SIZE, public=planning or program == BASE)
    require(planning or recognized(code), "wrong_program")
    if not planning and (source_pin(code) or "").startswith("resume/"):
        require(all("existing" not in slot for target in data["targets"] for slot in target["slots"]),
                "continuation_requires_fresh_sessions")
    review = dict(data, package="whitewh.lead" if planning else PAGE["provider"], sha256=digest(code))
    session_host._scope(review)
    if not planning:
        check_budget(review, code)
    require(len(data["targets"]) == int(re.search(rb'"targets":"([0-9]+)"', code[:256])[1]),
            "wrong_target_count")
    if planning:
        require(len(data["targets"]) == 1 and data["targets"][0].get("alias") is None
                and 2 <= review["limit"] <= 9, "one_local_lead_required")
        # A rate refusal permanently settles the original request. A planning
        # exchange needs room for its single launch and every reviewed round.
        require(review.get("per_hour", review["limit"]) == review["limit"], "planning_rate_limit")
    routes = {}
    for entry in data["targets"]:
        require(len(entry["slots"]) == 1, "one_slot_per_target")
        alias = entry.get("alias")
        require(routes.setdefault(alias, entry["machine"]) == entry["machine"], "ambiguous_route")
        slot = entry["slots"][0]
        if alias is None:
            folder = canonical(slot["folder"])
            require(folder.is_dir() and folder not in root.parents and folder not in path.parents
                    and folder not in Path(cli).parents and folder not in program.parents,
                    "unsafe_folder")
            info = folder.stat()
            pin = [info.st_dev, info.st_ino]
            require(slot.setdefault("expected_directory", pin) == pin, "changed_folder")
            if planning:
                private(folder)
                outside_checkout(folder / "brief-1.txt")
    scope = dict(operator=str(root), program=str(program), cli=cli, cliSha256=executable(cli),
                 review=review)
    # Bind each complete origin, without displaying the native fingerprint.
    public = deepcopy(scope)
    result_bytes = session_host.Host.message_limits(code)[1]
    if result_bytes:
        public["resultTextBytes"] = result_bytes
    for target in public["review"]["targets"]:
        origin = target["slots"][0].get("existing")
        if origin:
            origin["originSha256"] = digest(encode(origin))
            del origin["fingerprint"]
    require(len(encode(public)) <= LIMIT - 128, "oversize_scope")
    return scope, dict(scope=public, scopeSha256=digest(encode(public)))


def binding(host, cli, cli_sha, scope_sha):
    """Bind the saved routes and immutable approvals before contacting any owner."""
    row = host.db.execute("SELECT targets,digest,expires FROM installation").fetchone()
    owners = host.db.execute("SELECT machine,alias,approval FROM owners ORDER BY machine LIMIT 9")
    pins = [str(host.root), host.generation, cli, cli_sha, scope_sha, digest(row[0]), row[1], row[2],
            [(m, a, digest(data)) for m, a, data in owners]]
    # Keep old bindings identical. An older driver must refuse a checkout
    # policy it would otherwise ignore when submitting work.
    if host.db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='whitewh_branches'").fetchone():
        policy, = host.db.execute("SELECT policy FROM whitewh_branches").fetchall()
        pins.append(digest(policy[0]))
        if json.loads(policy[0]).get("pinReviews"):
            # A switch-only operator must refuse the new approval.
            require(host.db.execute("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='whitewh_commits'")
                    .fetchone(), "missing_commit_journal")
            pins.append("review-commits/1")
    return digest(encode(pins))


def operator(host):
    """Recheck the approval and generation under the operator directory lease."""
    host._current()
    active = host.active(host.generation)
    require(active and not host.unsettled() and not session_update.pending(host), "inactive")
    row = host.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (host.generation,)).fetchone()
    require(row and row["binding"] == binding(host, row["cli"], row["cli_sha"], row["scope_sha"]),
            "changed_installation")
    return row


def enroll(host):
    try:
        host.enroll()
    except session_host.UnsupportedSettings as error:
        raise Refused("owner_settings_unsupported") from error


def install(root, scope, fingerprint):
    with closing(session_host.Host.prepare(root, scope["program"], scope["review"], cli=scope["cli"])) as host:
        with host.db:
            host.db.execute("""CREATE TABLE whitewh_control(
                generation TEXT PRIMARY KEY, cli TEXT, cli_sha TEXT, binding TEXT, scope_sha TEXT)""")
            pin = binding(host, host.cli, scope["cliSha256"], fingerprint)
            host.db.execute("INSERT INTO whitewh_control VALUES(?,?,?,?,?)",
                            (host.generation, host.cli, scope["cliSha256"], pin, fingerprint))
        enroll(host)
        return status(host)


def status(host):
    host.active(host.generation)
    row = host.db.execute("SELECT state,budget,expires FROM installation").fetchone()
    return dict(status=row[0], generation=host.generation, remaining=row[1], expires=row[2],
                unresolved=host.unsettled())


def reference(token):
    return digest(token.encode("ascii"))


def save_build(host, value, ticket):
    path = canonical(value, new=True)
    require(path.parent == host.root.parent and ticket, "need_private_build_gate")
    outside_checkout(path)
    with host._lock(seconds=1):
        exportable(host, ticket)
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with os.fdopen(os.open(path, flags, 0o600), "wb") as file:
            file.write(ticket.encode("ascii") + b"\n")
            file.flush()
            os.fsync(file.fileno())


def display(host, args):
    try:
        request = SourceViews([host]).request
    except BlockingIOError as error:
        # No offer, command or outcome request has reached the registry.
        # Never turn an error after this point into permission to retry.
        raise Refused("display_busy") from error
    if args.action == "view":
        frame = request(dict(PAGE, op="view"))
        view = frame["view"]
        ticket = None
        for row in view["rows"]:
            if row["label"] == "Build ticket":
                ticket, row["value"] = row["value"], "[private]"
        if args.build_file is not None:
            save_build(host, args.build_file, ticket)
        result = dict(offer=reference(frame["token"]), view=view)
        if "unresolved" in frame:
            result["unresolved"] = reference(frame["unresolved"]["token"])
        return result

    # The SDK retains at most 64 offers, 256 settled receipts and one pending
    # command. Resolve the original one-use token without exposing it.
    require(re.fullmatch("[0-9a-f]{64}", args.offer), "invalid_offer")
    require(host._has("view_tickets"), "unknown_offer")
    # Release the SQLite read lock before SessionViews commits on another connection.
    rows = host.db.execute("""SELECT token FROM view_tickets WHERE activation=?
                              AND surface='page' AND selection IS NULL LIMIT 321""", (host.generation,)).fetchall()
    token = next((row[0] for row in rows if reference(row[0]) == args.offer), None)
    if token is None:
        return {"status": "unknown" if args.action == "outcome" else "stale"}
    if args.action == "outcome":
        return request(dict(PAGE, op="outcome", token=token))
    event = dict(PAGE, op="command", token=token, id="pause" if args.action == "quiesce" else args.id)
    if args.action == "command" and args.value is not None:
        event["value"] = args.value
    if args.action == "command" and getattr(args, "document", None) is not None:
        event["document"] = args.document
    return request(event)


def summary(report, steps):
    fields = ("status", "completed", "total", "held", "returns", "effects", "pending", "parked", "wake",
              "idle", "gate", "build_task", "build_attempt")
    return dict({k: report[k] for k in fields if k in report}, steps=steps)


@contextmanager
def coordinator(database):
    # Linux flock on the private database is independent of SQLite's record
    # locks and the SDK directory lease needed by views, intake and revoke.
    fd = os.open(database, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refused("coordinator_busy") from None
        yield os.fstat(fd)
    finally:
        os.close(fd)


def run(host, steps):
    require(1 <= steps <= 128, "invalid_steps")
    for n in range(steps):
        if n:
            time.sleep(1)
        require(not host.unsettled() and not session_update.pending(host), "unresolved_input")
        host.pump(read_timeout=30, read_budget=120)
        report = host.step()
        if report["idle"] or report["status"] in ("build", "waiting", "blocked"):
            break
    return summary(report, n + 1)


class OperatorHost(session_host.Host):
    """Only the kit's explicit local operator can prepare a Git working folder."""

    def _lock(self, seconds=4):
        # Allow a concurrent receipt commit to finish before notifying
        # the guest or closing a read-only worker's original ticket.
        return super()._lock(seconds=seconds)

    @contextmanager
    def _branches(self):
        sys.path.insert(0, str(KIT / "examples/whitewh"))
        try:
            import branches
        finally:
            sys.path.pop(0)
        try:
            yield branches
        except branches.control.Refused as error:
            raise Refused(str(error)) from None

    def _send(self, row, machine, slot):
        if self._has("whitewh_branches"):
            with self._branches() as branches:
                if not branches.prepare(self, row, machine, slot):
                    return
        super()._send(row, machine, slot)

    def _record(self, row, state, **values):
        if (state == "confirmed" and values.get("result") == 1
                and row["id"].startswith("work-") and self._has("whitewh_commits")):
            with self._branches() as branches:
                branches.capture(self, row)
        super()._record(row, state, **values)

    def report_commits(self):
        if self._has("whitewh_commits"):
            with self._branches() as branches:
                branches.inform(self)

    def recovery(self):
        sys.path.insert(0, str(KIT / "examples/whitewh"))
        try:
            import recovery
        finally:
            sys.path.pop(0)
        return recovery

    def step(self):
        # A confirmed result becomes visible to the scheduler only after
        # its frozen Git evidence is in the guest's own checkpoint.
        self.report_commits()
        if self.db.execute("""SELECT 1 FROM effects WHERE generation=? AND op='send'
                           AND state='confirmed' AND result IS NULL LIMIT 1""", (self.generation,)).fetchone():
            self.recovery().supervise(self)
        return super().step()


class SourceViews(session_views.SessionViews):
    """Only this operator can offer a measured build or local publication."""

    access_timeout = 1

    class SourcePage(session_views._Display):
        def invoke(self, token, method, event):
            if method in ("view", "command"):
                event = dict(event, sourceOperator=1)
            return super().invoke(token, method, event)

    display_type = SourcePage


class WatchHost(OperatorHost):
    """Keep the original CLI and store throughout this foreground process."""

    def check_pins(self):
        require(os.path.samestat((self.root / "operator.db").lstat(), self.store_pin), "changed_installation")
        try:
            info = Path(self.cli).lstat()
        except OSError:
            raise Refused("changed_cli") from None
        require(os.path.samestat(info, self.cli_pin) and info.st_ctime_ns == self.cli_pin.st_ctime_ns,
                "changed_cli")

    def _run(self, argv, stdin):
        self.check_pins()
        return super()._run(argv, stdin)


@contextmanager
def watch_signals(cancel=None):
    # A graphical operator runs watch outside Python's main thread. The window
    # owns its stop request. Do not install process-wide handlers in that case.
    if cancel is not None:
        class Stop:
            def __bool__(self):
                return cancel.is_set()

            def poll(self, milliseconds):
                cancel.wait(milliseconds / 1000)
        stop = Stop()
        yield stop, stop
        return
    # Wake an idle poll immediately. Finish any SDK operation already in
    # progress so it can journal its exact owner receipt.
    reader, writer = os.pipe2(os.O_NONBLOCK | os.O_CLOEXEC)
    stopped, previous = [], {}

    def interrupt(number, frame):
        if not stopped:
            stopped.append(number)
            os.write(writer, b"x")

    try:
        wake = select.poll()
        wake.register(reader, select.POLLIN)
        for number in (signal.SIGINT, signal.SIGTERM):
            previous[number] = signal.signal(number, interrupt)
        yield stopped, wake
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)
        os.close(reader)
        os.close(writer)


def wait_cycle(wake, seconds):
    if seconds > 0:
        wake.poll(math.ceil(seconds * 1000))


def watch(host, end, until_done, before_pump=None, *, supervisor=None, cancel=None, reviewed_build=None):
    report, cursor, steps, delay = {"status": "stopped"}, None, 0, 1

    def finish(reason):
        result = dict(summary(report, steps), generation=host.generation, stop=reason)
        if reason == "inactive":
            result["status"] = "inactive"
        return result

    with watch_signals(cancel) as (stopped, wake):
        while True:
            if stopped or time.monotonic() >= end:
                return finish("signal" if stopped else "deadline")
            host.check_pins()
            if not host.active(host.generation):
                return finish("inactive")
            if supervisor is not None:
                # Check even while an idle Free phase has no new journal
                # entries. A paused service keeps the coordinator lease.
                intent = supervisor.poll(host, summary(report, steps))
                if intent in ("stop", "deadline"):
                    return finish(intent)
                if intent == "pause":
                    wait_cycle(wake, min(1, min(end, host._until) - time.monotonic()))
                    continue
                require(intent == "run", "invalid_service_request")
            # Capture before stepping. An input racing the step is visible
            # next time even if it committed after the guest's last read.
            newest = host.db.execute("SELECT seq FROM control ORDER BY seq DESC LIMIT 1").fetchone()[0]
            due = "wake" in report and time.time() >= report["wake"]
            if cursor != newest or report["status"] == "active" or due:
                cursor = newest
                try:
                    with host._lock(seconds=1):
                        require(not host.unsettled() and not session_update.pending(host), "unresolved_input")
                        code, approved = host.db.execute("SELECT program,digest FROM installation").fetchone()
                        require(approved == host.program_pin == digest(code), "changed_installation")
                    if before_pump:
                        before_pump(host)
                    remaining = end - time.monotonic()
                    if stopped or remaining <= 0:
                        continue
                    host.pump(read_timeout=30, read_budget=min(120, remaining))
                    if stopped or time.monotonic() >= end:
                        continue
                    host.check_pins()
                    current = host.step()
                except RuntimeError:
                    if not host.active(host.generation):
                        return finish("inactive")
                    raise
                delay = min(8, delay * 2) if current == report else 1
                report, steps = current, steps + 1
                if stopped or time.monotonic() >= end:
                    continue
                state = report["status"]
                # The single-build operator may measure its exact attempt
                # while a parallel phase still has a worker outstanding.
                if state in ("build", "waiting") or (
                        state == "active" and report.get("gate") == "build" and
                        reviewed_build == (report.get("build_task"), report.get("build_attempt"))):
                    return finish("gate")
                if state in ("draft", "paused", "blocked") or state == "done" and until_done:
                    return finish(state)
                require(state in ("active", "open", "done", "parked"), "invalid_report")
            # Open Free phases and completed plans wait for a new journal
            # entry. Polling does not invoke a worker or consume a UI offer.
            interval = delay if report["status"] == "active" else 2
            if "wake" in report:
                interval = min(interval, max(0, report["wake"] - time.time()))
            wait_cycle(wake, min(interval, min(end, host._until) - time.monotonic()))


def audit(host, args):
    if args.decisions:
        rows = host.control(args.after, args.limit)
        fields = ("seq", "stamp", "action", "outcome", "generation")
    else:
        rows = host.audit(args.after, args.limit)
        fields = ("seq", "stamp", "id", "op", "request", "state", "result", "problem", "delivery")
    return dict(rows=[{k: row[k] for k in fields} for row in rows],
                after=rows[-1]["seq"] if rows else args.after)


def operator_database(root):
    """Refuse unrelated stores before Host can perform any SDK migration."""
    private(root)
    database = root / "operator.db"
    session_host._private(database)
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        require(db.execute("SELECT 1 FROM sqlite_schema WHERE name='whitewh_control' AND type='table'").fetchone(),
                "unrecognized_operator")
    return database


def execute(args, *, before_pump=None, supervisor=None, generation=None, cancel=None, reviewed_build=None):
    require(sys.platform == "linux", "linux_required")
    action = args.action
    if action == "watch":
        require(type(args.seconds) is int and 1 <= args.seconds <= 86400, "invalid_seconds")
        # Charge validation and CLI hashing against the caller's lifetime.
        end = time.monotonic() + args.seconds
    root = canonical(args.operator, new=action in ("plan", "install"))
    private(root.parent)
    if action in ("plan", "install"):
        scope, review = proposal(root, args.config)
        if action == "plan":
            return review
        require(args.scope == review["scopeSha256"], "different_proposal")
        return install(root, scope, args.scope)

    database = operator_database(root)
    with ExitStack() as stack:
        if action in ("run", "watch"):
            pin = stack.enter_context(coordinator(database))
        host_type = WatchHost if action == "watch" else OperatorHost
        host = stack.enter_context(closing(host_type(root, cli="/usr/bin/false")))
        if generation is not None:
            require(generation == host.generation, "wrong_generation")
        if action == "watch" and args.generation is not None:
            require(type(args.generation) is str and args.generation == host.generation, "wrong_generation")
        saved = host.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (host.generation,)).fetchone()
        require(saved, "unrecognized_operator")
        if action == "status":
            return dict(status(host), scopeSha256=saved["scope_sha"])
        if action == "audit":
            return audit(host, args)
        if action == "remove":
            require(host._status() == "revoked", "revoke_first")
            require(not host.unsettled() or args.acknowledge_unresolved, "unresolved_input")
            host.remove()
            return status(host)
        require(host._status() != "removed"
                and saved["binding"] == binding(host, saved["cli"], saved["cli_sha"], saved["scope_sha"]),
                "changed_installation")
        if action in ("enroll", "run", "watch", "revoke"):
            approved = saved["cli_sha"]
            if action == "revoke" and args.new_cli_sha256 is not None:
                # This invocation can only close the saved grant. Never change
                # the approved executable for enrollment or future dispatch.
                approved = args.new_cli_sha256
            if action == "watch":
                host.cli_pin = Path(saved["cli"]).lstat()
            require(approved == executable(saved["cli"]), "changed_cli")
            host.cli = saved["cli"]
        if action == "revoke":
            host.revoke()
            return status(host)
        row = host.db.execute("SELECT program,digest,expires FROM installation").fetchone()
        require(recognized(row[0]) and digest(row[0]) == row[1] and row[2] > time.time(), "inactive")
        if action == "watch" and supervisor is not None:
            # Reserve the exact service run before any recovery or scheduling.
            end = min(end, supervisor.admit(host))
        if action in ("run", "watch") and host.unsettled() and host._has("whitewh_exits"):
            host.recovery().settle_notification(host)
        if action == "enroll":
            enroll(host)
            return status(host)
        if action == "run":
            host.report_commits()
            return run(host, args.steps)
        if action == "watch":
            host.store_pin, host.program_pin = pin, row[1]
            host.report_commits()
            report = watch(host, end, args.until_done, before_pump, supervisor=supervisor,
                           cancel=cancel, reviewed_build=reviewed_build)
            if supervisor is not None:
                supervisor.finish(host, report)
            return report
        return display(host, args)


class Parser(argparse.ArgumentParser):
    def error(self, message):
        raise Refused("invalid_arguments")


def parse(argv):
    parser = Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "install", "enroll", "status", "view", "command", "quiesce", "outcome",
                 "run", "watch", "audit", "revoke", "remove"):
        sub = actions.add_parser(name, allow_abbrev=False)
        sub.add_argument("--operator", required=True)
        if name in ("plan", "install"):
            sub.add_argument("--config", required=True)
        if name == "install":
            sub.add_argument("--scope", required=True)
        if name == "view":
            sub.add_argument("--build-file")
        if name in ("command", "outcome", "quiesce"):
            sub.add_argument("--offer", required=True)
        if name == "command":
            sub.add_argument("--id", required=True)
            inputs = sub.add_mutually_exclusive_group()
            inputs.add_argument("--value")
            inputs.add_argument("--document-stdin", action="store_true",
                                help="read one UTF-8 document from stdin for an offered document action")
        if name == "run":
            sub.add_argument("--steps", type=int, default=1)
        if name == "watch":
            sub.add_argument("--seconds", type=int, required=True)
            sub.add_argument("--until-done", action="store_true")
            sub.add_argument("--generation", help="Require this exact installation UUID before scheduling")
        if name == "revoke":
            sub.add_argument("--new-cli-sha256")
        if name == "remove":
            sub.add_argument("--acknowledge-unresolved", action="store_true")
        if name == "audit":
            sub.add_argument("--after", type=int, default=0)
            sub.add_argument("--limit", type=int, default=20)
            sub.add_argument("--decisions", action="store_true")
    args = parser.parse_args(argv)
    if args.action == "command" and args.document_stdin:
        # Read before opening the operator so a slow producer cannot delay revocation.
        try:
            args.document = sys.stdin.buffer.read(channel.DOCUMENT_BYTES + 1).decode("utf-8")
        except UnicodeError:
            raise Refused("invalid_document") from None
        require(channel.valid_document(args.document), "invalid_document")
    return args


def main(argv=None):
    try:
        result = execute(parse(argv))
        data = encode(result)
        require(len(data) <= LIMIT, "oversize_output")
        print(data.decode("ascii"))
        return 0
    except Exception as error:
        # Owner, argparse, file and guest exceptions can contain private text.
        code = str(error) if isinstance(error, Refused) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
