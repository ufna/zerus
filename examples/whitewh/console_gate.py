"""One private, pre-reviewed source Build or local Land for the operator console."""

from contextlib import closing, contextmanager, nullcontext
from dataclasses import dataclass, field
import fcntl
import os
from pathlib import Path
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import attention
    import control
    import integration
    import runner
    import tools
    from runner import ReviewError, _digest, _require, source
finally:
    sys.path.pop(0)


_ERRORS = (ReviewError, control.Refused, source.channel.ProtocolError, OSError, sqlite3.Error,
           EOFError, ValueError, RuntimeError, TypeError, KeyError, IndexError, AttributeError, OverflowError)


class _Worker(source.session_host.Host):
    """Wait through a short display read, including between receipt and notify."""

    def _lock(self, seconds=3):
        return super()._lock(seconds=seconds)


class _Reader(tools._GateReader):
    """The enclosing shared lease covers all the planner's separate queries."""

    def _lock(self, seconds=0):
        return nullcontext()


@contextmanager
def _inspect(root):
    # Opening an ordinary Host can upgrade its schema or expire an approval.
    control.canonical(str(root))
    before = attention.stamp(root, folder=True)
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        _require(os.path.samestat(os.fstat(fd), root.lstat()), "changed_operator")
        with attention.snapshot(root / "operator.db", operator=True) as db:
            host = _Reader(root, db)
            host._until = time.monotonic() + (host.install["expires"] - time.time())
            yield host
        _require(attention.stamp(root, folder=True) == before, "changed_operator")
    finally:
        os.close(fd)


def _pending(host):
    attention.stamp(host.state_dir, folder=True)
    checkpoint = host.state_dir / "checkpoint"
    attention.stamp(host.state_dir / "checkpoint.initialized", private=False)
    with attention.snapshot(checkpoint) as store:
        # The existing gate validators also open this database in mode=ro.
        # A WAL database could create sidecars on that second connection.
        with checkpoint.open("rb") as stream:
            _require(stream.read(20)[18:] == b"\x01\x01", "unsupported_checkpoint")
        program = host.db.execute("SELECT program FROM installation").fetchone()[0]
        team = source.checked_team(store, program)
        _require(team["gate"] and not team["paused"] and not team["error"], "inactive_gate")
        return team["gate"], team["revision"]


class ToolCheck:
    """One advisory snapshot. Only the source operator supplies the recipe."""

    def __init__(self, owner, recipe, expected):
        self.recipe = recipe
        try:
            with _inspect(owner.root) as host:
                _require(host.generation == owner.generation, "changed_operator")
                control.operator(host)
                gate, self.revision = _pending(host)
                _require(gate["kind"] == "build", "inactive_gate")
                self.pin = source.gate(host, gate["ticket"], measured=True)
            # Hash local tools only at startup, outside the operator lease.
            self.report = tools.current_gate(owner.root, self.pin["task"], self.pin["attempt"],
                                             recipe, expected, generation=owner.generation,
                                             revision=self.revision)
        except _ERRORS:
            raise control.Refused("check_build_and_recipe") from None

    def current(self, owner):
        """Under the panel lease, withdraw stale advice without probing any system tools."""
        try:
            control.operator(owner)
            gate, revision = _pending(owner)
            ticket = self.pin["ticket"]
            if (revision != self.revision or gate["kind"] != "build" or gate["ticket"] != ticket
                    or runner._row(owner.db, ticket) or source._row(owner.db, ticket)
                    or source.gate(owner, ticket, measured=True) != self.pin):
                return None
            _, identity = tools._recipe(self.recipe, self.report["recipeSha256"], owner.root)
            if identity == self.report["recipeFile"]:
                return self.report
        except _ERRORS:
            return None


class _BoundHost:
    """Recheck the approval at Build admission and Git's prepared-ref check."""

    def __init__(self, host, deadline, check):
        self._host, self._deadline, self._check = host, deadline, check

    def __getattr__(self, key):
        return getattr(self._host, key)

    def active(self, generation):
        self._check()
        return self._host.active(generation)

    @property
    def _until(self):
        # runner.verified consults this under the operator lock at each admission.
        # Never shorten the installation's own lifetime in its durable journal.
        self._check()
        return min(self._deadline, self._host._until)


def _summary(scope):
    digest = _digest(scope)
    kind = scope["kind"]
    action = "Measure Build" if kind == "build" else "Land locally"
    rows = [("Action", f"{action} / task #{scope['task']} / attempt {scope['attempt']}"),
            ("Repository ID", scope["repository"]), ("Commit", scope["head"]),
            ("Recipe SHA-256", scope["recipeSha256"])]
    if kind == "build":
        mode = "Full" if scope["full"] else "Affected"
        policy = "fresh" if scope["fresh"] else "reuse allowed"
        rows += [("Suites", f"{mode} / {len(scope['steps']) - 1} / {policy}"),
                 ("Base", scope["base"] or "All committed files"), ("Reuse", scope["reuse"])]
    else:
        rows += [("Local target", scope["branch"]), ("Current target", scope["old"]),
                 ("Land check SHA-256", scope["policySha256"] or "No additional check")]
    rows += [("Approval expires", time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(scope["until"]))),
             ("Approval SHA-256", digest)]
    _require(all(0 < len(s) <= 80 and s.isascii() and s.isprintable() for row in rows for s in row),
             "invalid_summary")
    return dict(kind=kind, generation=scope["generation"], scopeSha256=digest,
                rows=[dict(label=k, value=v) for k, v in rows])


@dataclass(frozen=True)
class Gate:
    operator: Path
    repo: Path
    head: str
    until: int
    build_file: Path
    recipe: Path = None
    full: bool = False
    base: str = None
    fresh: bool = False
    branch: str = None
    land_check: Path = None
    _end: float = field(init=False, repr=False)

    def __post_init__(self):
        _require(type(self.until) is int and 0 < self.until < 2**53, "invalid_deadline")
        object.__setattr__(self, "_end", time.monotonic() + (self.until - time.time()))

    def _time(self):
        _require(time.monotonic() < self._end and time.time() < self.until, "expired")

    def _ticket(self):
        root = control.canonical(str(self.operator))
        control.private(root.parent)
        path = control.canonical(str(self.build_file))
        _require(path.parent == root.parent, "need_private_build_gate")
        control.outside_checkout(path)
        stamp = attention.stamp(path)
        raw = control.read(path, 33)
        _require(len(raw) == 33 and raw.endswith(b"\n") and stamp == attention.stamp(path), "invalid_ticket")
        ticket = raw[:-1].decode("ascii")
        runner.validate_ticket(ticket)
        return ticket, _digest([str(path), stamp, ticket])

    def _prepare(self, host):
        self._time()
        ticket, pin = self._ticket()
        with host._lock(seconds=1):
            binding = control.operator(host)["binding"]
            kind = _pending(host)[0]["kind"]
            expires = host.db.execute("SELECT expires FROM installation").fetchone()[0]
            _require(self.until <= expires, "invalid_deadline")
            source.exportable(host, ticket)
            scope = dict(format="whitewh.console-gate/1", kind=kind, until=self.until,
                         generation=host.generation, operatorSha256=runner._store_identity(host.root),
                         buildFileSha256=pin, binding=binding)
            if kind == "build":
                _require(self.recipe and self.branch is None and self.land_check is None
                         and not runner._row(host.db, ticket) and not source._row(host.db, ticket), "invalid_build")
            else:
                _require(kind == "land" and self.branch and self.recipe is None and self.base is None
                         and self.full is False and self.fresh is False, "invalid_land")
                _require(integration.find(host.db, ticket)["status"] == "absent", "already_reserved")
                if host._has("whitewh_land"):
                    _require(not host.db.execute("SELECT 1 FROM whitewh_land WHERE state IN "
                                                "('queued','checking','unknown') LIMIT 1").fetchone(), "busy_queue")
        job = None
        if kind == "build":
            job = runner.Job(ticket, self.repo, self.head, self.recipe, base=self.base,
                             full=self.full, fresh=self.fresh)
            proposal = runner.plan(host, job)
            proof = proposal["scope"]
            reuse = ("Measured result" if proof["reuse"] else "Build artifact" if proof["buildReuse"]
                     else "Compiled objects" if any(proof.get("objectReuse", ())) else "None")
            scope.update(base=proof["base"], full=proof["full"], fresh=proof["fresh"],
                         steps=proof["steps"], reuse=reuse, changed=proof["changed"],
                         repository=proof["source"]["repository"], head=proof["source"]["head"])
        else:
            proposal = integration.plan(host, self.repo, ticket, self.branch, land_check=self.land_check)
            data = proposal["scope"]
            proof = data["build"]
            _require("landing" in proof and data["head"] == self.head and
                     source.git(self.repo, "rev-parse", "--verify", "HEAD").strip().decode() == self.head,
                     "different_commit")
            scope.update(repository=proof["repository"], head=proof["head"], branch=data["branch"],
                         old=data["old"], evidenceSha256=proof["evidenceSha256"],
                         policySha256=data.get("landCheck", {}).get("policySha256"))
        scope.update(task=proof["task"], attempt=proof["attempt"], recipeSha256=proof["recipeSha256"],
                     actionSha256=proposal["scopeSha256"])
        _require(proof["generation"] == host.generation and self._ticket() == (ticket, pin), "changed_gate")
        self._time()
        return dict(_summary(scope), scope=scope), ticket, job

    def review(self):
        """Bounded CLI review. Even a cache hit never exposes another build's ticket."""
        try:
            with _inspect(self.operator) as host:
                return self._prepare(host)[0]
        except _ERRORS:
            raise ReviewError("gate_unavailable") from None

    def plan(self):
        result = self.review()
        del result["scope"]
        return result

    def run(self, expected):
        """Consume the exact reviewed scope once. Never resume a reservation."""
        try:
            self._time()
            control.canonical(str(self.operator))
            control.operator_database(self.operator)
            # UI receipt writes may run concurrently. Use the actual operator's
            # transactions and locks on a new connection, never an immutable copy.
            with closing(_Worker(self.operator, cli="/usr/bin/false")) as host:
                review, ticket, job = self._prepare(host)
                _require(runner._hex(expected) and expected == review["scopeSha256"], "changed_gate")
                scope = review["scope"]

                def check():
                    self._time()
                    _require(host.generation == scope["generation"]
                             and runner._store_identity(host.root) == scope["operatorSha256"]
                             and control.operator(host)["binding"] == scope["binding"]
                             and self._ticket() == (ticket, scope["buildFileSha256"])
                             and _pending(host)[0]["kind"] == scope["kind"], "changed_gate")
                    if not job:
                        _require(source.git(self.repo, "rev-parse", "--verify", "HEAD").strip().decode()
                                 == self.head, "changed_head")
                    self._time()

                bound = _BoundHost(host, self._end, check)
                if job:
                    report = runner.run(bound, job, scope["actionSha256"], deadline=(self.until, self._end))
                    status = report["status"]
                    result = report["receipt"]["verdict"] if status == "applied" else "unknown"
                else:
                    status, result = self._land(bound, ticket, scope["actionSha256"])
            return dict(kind=scope["kind"], status=status, result=result, scopeSha256=expected)
        except _ERRORS:
            raise ReviewError("inspect_original_gate") from None

    def _land(self, host, ticket, expected):
        # enqueue also returns pre-existing rows to CLI callers. Only a fresh
        # insertion on this private connection permits the console to advance.
        before = host.db.total_changes
        custody = os.urandom(32)
        row = integration.enqueue(host, self.repo, ticket, self.branch, expected,
                                  land_check=self.land_check, custody=custody)
        _require(host.db.total_changes > before and row["scopeSha256"] == expected, "already_reserved")
        if row["status"] == "held":
            return "held", "held"
        if row["status"] == "queued":
            before = host.db.total_changes
            row = integration.advance(host, self.repo, ticket, land_check=self.land_check, custody=custody)
            _require(host.db.total_changes > before and row["status"] == "confirmed", "uncertain_land")
        _require(row["status"] in ("confirmed", "cancelled") and row["scopeSha256"] == expected,
                 "uncertain_land")
        self._time()
        reply = integration.deliver(host, ticket)
        _require(reply["scopeSha256"] == expected and reply["decision"] == row["status"], "changed_outcome")
        return reply["status"], row["status"]
