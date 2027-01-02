"""One private, pre-reviewed source Build or local Land for the operator console."""

from contextlib import closing, contextmanager, nullcontext
from dataclasses import dataclass, field
import fcntl
import os
import re
from pathlib import Path
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import attention
    import command_stage
    import control
    import integration
    import runner
    import series
    import tools
    from runner import ReviewError, _digest, _require, source
    from scripts.extensions.provider_lab import session_desktop
finally:
    sys.path.pop(0)


_ERRORS = (ReviewError, control.Refused, source.channel.ProtocolError, OSError, sqlite3.Error,
           EOFError, ValueError, RuntimeError, TypeError, KeyError, IndexError, AttributeError, OverflowError)


_Worker = source.ToolHost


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
                     else "ccache candidates" if "ccacheInputs" in proof and any(proof.get("objectReuse", ()))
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

    def _land(self, host, ticket, expected, *, merge_from=None):
        # enqueue also returns pre-existing rows to CLI callers. Only a fresh
        # insertion on this private connection permits the console to advance.
        before = host.db.total_changes
        custody = os.urandom(32)
        row = integration.enqueue(host, self.repo, ticket, self.branch, expected, merge_from=merge_from,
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


def _installed_receipt(args, host, pin, binding, program):
    """Resolve the original ticket even after a guest commit consumed the gate."""
    action, stage = args.action, args.stage
    control.require(stage and args.task and args.attempt and 1 <= args.task <= 64
                    and 1 <= args.attempt <= 10 and not any((args.repo, args.head, args.recipe,
                                                             args.policy, args.branch)), "need_attempt")
    key = "command" if stage == "command" else "build"
    with attention.snapshot(host.state_dir / "checkpoint") as db:
        control.require(source.checked_team(db, program).get("local_tools") == binding,
                        "wrong_attachment")
        rows = db.execute("""SELECT ticket FROM stage_run WHERE id=? AND task=? AND ordinal=? AND kind=?""",
                          (f"{key}-{args.task}-{args.attempt}", args.task, args.attempt, key)).fetchall()
        control.require(len(rows) == 1, "no_attempt")
        ticket = rows[0][0]
        source.validate_ticket(ticket)
    if stage == "land":
        saved = integration.find(host.db, ticket)
    elif stage == "command":
        saved = command_stage._result(host.db, ticket)
    else:
        saved = runner._read_result(host.db, ticket)
    state = saved["status"]
    summary = dict(pin, action=action, stage=stage, task=args.task, attempt=args.attempt, outcome=state,
                   actionSha256=saved.get("scopeSha256"), evidenceSha256=saved.get("evidenceSha256"))
    if stage == "build" and "receipt" in saved:
        summary.update(notificationAttempt=saved.get("notificationAttempt", 1),
                       verdict=saved["receipt"]["verdict"], commit=saved["scope"]["source"]["head"])
        if saved["scope"].get("base"):
            summary.update(base=saved["scope"]["base"], full=False,
                           selected=[s["name"] for s in saved["scope"]["steps"][1:]])
        if saved.get("missingNotification"):
            summary["missingNotification"] = True
            control.require(action == "status", "missing_notification")
    if stage == "land" and "scope" in saved:
        summary.update(branch=saved["scope"].get("branch"), head=saved["scope"].get("head"))
        _merge_details(summary, saved["scope"])
    if action == "cancel" and stage == "land" and state == "absent":
        # A moved branch can invalidate the destination before a queue entry
        # exists. Bind the refusal to the cleared build and its live Land gate.
        proof = integration._cleared(host, ticket)
        control.require("landing" in proof and (proof["task"], proof["attempt"]) == (args.task, args.attempt),
                        "no_landing_gate")
        expected = integration.approval(dict(build=proof))["scopeSha256"]
        summary.update(actionSha256=expected, evidenceSha256=proof["evidenceSha256"],
                       repository=proof["repository"], head=proof["head"])

        def decline():
            with host._lock(seconds=1):
                control.require(integration.find(host.db, ticket)["status"] == "absent"
                                and integration._cleared(host, ticket) == proof, "changed_proposal")
            # decline checks absence again in its writer transaction. Never
            # interpret a racing enqueue as authority to cancel that queue.
            row = integration.decline(host, ticket)
            control.require(row["status"] == "cancelled" and row["scopeSha256"] == expected, "changed_outcome")
            return integration.deliver(host, ticket)
        return summary, dict(scope=dict(build=proof)), decline
    if action == "status":
        control.require(args.expect is None, "status_only")
        return summary, saved, None
    if action == "cancel":
        control.require(stage == "land" and state in ("checking", "held", "queued"), "not_cancellable")
        def finish():
            integration.cancel(host, ticket, saved["scopeSha256"])
            return integration.deliver(host, ticket)
    elif stage == "land":
        control.require(state in ("confirmed", "cancelled"), "no_landing_outcome")
        def finish():
            return integration.deliver(host, ticket)
    else:
        control.require(state == "unknown" or (state in ("unconfirmed", "measured") and "receipt" in saved)
                        or (stage == "build" and state == "refused" and saved.get("notificationAttempt", 1) < 4),
                        "no_saved_result")
        def finish():
            if stage == "build":
                return runner.recover(host, ticket, reviewed=saved)
            return command_stage.recover(host, ticket)
    return summary, saved, finish


def _attachment_ids(binding):
    return [(binding if i == 0 else _digest([binding, i]))[:32] for i in range(4)]


def _attach(host, binding):
    # A worker can die before saving the decision. Only the operator's
    # terminal refusal permits a different request for this same binding.
    for request in _attachment_ids(binding):
        reply = host.notify(request, "tools " + binding)
        if reply["status"] != "refused":
            return reply
    return reply


def _desktop_attachment(host, program, pin, binding, action):
    """Under the journal lease, select one new admission or one exact outcome lookup."""
    lookup = action == "recover-attach"
    value = "tools " + binding
    expected = control.digest(value.encode())
    guest = None
    last = host.db.execute("""SELECT action,request,input_digest,generation,outcome
                              FROM control ORDER BY seq DESC LIMIT 1""").fetchone()
    for attempt, request in enumerate(_attachment_ids(binding), 1):
        note = host._has("notifications") and host.db.execute(
            "SELECT * FROM notifications WHERE request=?", (request,)).fetchone()
        if not note:
            control.require(not lookup, "no_attachment")
            control.require(not host.unsettled(), "unresolved_input")
            control.require(last and (last["action"], last["outcome"]) != ("notify", "unknown"),
                            "changed_notification")
            # The guest can only prove a missing decision after its first checkpoint.
            # Let the desktop initialize it. The tool must never drive a tick.
            try:
                attention.stamp(host.state_dir / "checkpoint.initialized", private=False)
                with attention.snapshot(host.state_dir / "checkpoint") as db:
                    team = source.checked_team(db, program)
                    control.require(not team.get("local_tools"), "already_attached")
            except FileNotFoundError:
                raise control.Refused("await_checkpoint") from None
            break
        control.require(note["activation"] == host.generation and note["digest"] == expected,
                        "changed_notification")
        if note["status"] == "refused":
            continue
        control.require(note["status"] != "applied", "already_attached")
        control.require(note["status"] == "unknown", "changed_notification")
        control.require(lookup, "recover_attachment")
        # An unsettled input blocks other admissions. Check the original audit
        # decision and bind the guest ID privately to this exact confirmation.
        control.require(last and tuple(last) == ("notify", request, expected, host.generation, "unknown"),
                        "changed_notification")
        guest = note["guest"]
        source.validate_ticket(guest)
        break
    else:
        raise control.Refused("attachment_exhausted")
    proposal = dict(binding=binding, request=request, guest=guest)
    summary = dict(pin, action=action, attachmentAttempt=attempt, actionSha256=_digest(proposal))

    def execute():
        # When recovering, the SDK requires this same guest in its transaction.
        # It can only look up this input, even if its journal entry disappears.
        if lookup:
            return host.notify(request, value, lookup_guest=guest)
        return host.notify(request, value)
    return summary, proposal, execute


def _unused(host, action, ticket):
    """Caller holds the journal lease. A partial reservation still consumes the attempt."""
    if action == "command":
        return command_stage._result(host.db, ticket)["status"] == "missing"
    if action == "build":
        return (not runner._row(host.db, ticket) and not source._row(host.db, ticket)
                and not (host._has("whitewh_receipts") and host.db.execute(
                    "SELECT 1 FROM whitewh_receipts WHERE ticket=?", (ticket,)).fetchone()))
    return (action == "land" and integration.find(host.db, ticket)["status"] == "absent"
            and not (host._has("whitewh_land_checks") and host.db.execute(
                "SELECT 1 FROM whitewh_land_checks WHERE ticket=?", (ticket,)).fetchone()))


def unapplied(host, action, proposal):
    """Positive evidence only. A failed lookup or a changed gate proves nothing."""
    if action not in ("attach", "build", "series", "command", "land"):
        return False
    try:
        if host.db.in_transaction:
            return False
        with host._lock(seconds=1):
            if host.unsettled() or source.session_update.pending(host):
                return False
            if action == "attach":
                request = proposal["request"]
                if host._has("notifications") and host.db.execute(
                        "SELECT 1 FROM notifications WHERE request=?", (request,)).fetchone():
                    return False
                # Do not infer absence from a missing notification if an
                # admission survived in the audit. A partial page cannot prove it.
                decisions = host.control(limit=100)
                return len(decisions) < 100 and not any(
                    d["action"] == "notify" and d["request"] == request for d in decisions)
            scope = proposal["scope"]
            if action == "series":
                # A series always begins by spending this exact ticket.
                action, scope = "build", scope["first"]
            proof = scope["build"] if action == "land" else scope
            gate, _ = _pending(host)
            return (gate["kind"] == action and gate["task"] == proof["task"]
                    and gate["ordinal"] == proof["attempt"]
                    and gate["ticket"] == proof["landing" if action == "land" else "ticket"]
                    and _unused(host, action, proof["ticket"]))
    except Exception:
        return False


def _merge_details(summary, scope):
    if "mergeFrom" in scope:
        summary.update(mergeFrom=scope["mergeFrom"], mergeBase=scope["merge"]["base"],
                       mergeTree=scope["merge"]["tree"])


def _installed_review(args, host, *, desktop):
    """Keep the CLI summary separate from the private proposal used for native review."""
    action = args.action
    control.require(not args.recheck or action == "build", "recheck_requires_build")
    control.require(args.base is None or (action == "build" and sys.platform == "linux"), "base_requires_linux_build")
    control.require(args.base is None or not args.recheck, "recheck_needs_full_commit")
    control.require(args.feature is None or action == "land", "merge_requires_land")
    with host._lock(seconds=1):
        host._require()
        expires = host.expires
        program, = host.db.execute("SELECT program FROM installation").fetchone()
        control.require(source.reviewed_program(host, program) and control.digest(program) == args.program,
                        "wrong_kit_or_program")
        pin = dict(format="whitewh.installed/1", program=args.program, generation=host.generation,
                   installation=host.record["installation"], expires=expires)
        if args.desktop_key is not None:
            pin["package"] = host.record["id"]
        # A renewal changes the deadline in every new approval, but the
        # guest's one-time tools binding and notification IDs live for the
        # original installation. Never rewrite a checkpoint on renewal.
        original = source.require_installation(host)
        control.require(original["generation"] == host.generation and original["program_digest"] == args.program
                        and 0 < original["expires"] <= expires, "wrong_installation")
        binding = _digest(dict(pin, expires=original["expires"]))
        if action in ("status", "recover", "cancel"):
            return _installed_receipt(args, host, pin, binding, program)
        control.require(args.stage is None and args.task is None and args.attempt is None, "unexpected_attempt")
        if action == "attach" or (desktop and action == "recover-attach"):
            control.require(not any((args.repo, args.head, args.recipe, args.policy, args.branch)),
                            "unexpected_inputs")
            if desktop:
                return _desktop_attachment(host, program, pin, binding, action)
            return dict(pin, action=action), dict(binding=binding), lambda: _attach(host, binding)
        gate, _ = _pending(host)
        stage = "build" if action == "series" else action
        control.require(gate["kind"] == stage, "different_gate")
        with attention.snapshot(host.state_dir / "checkpoint") as db:
            control.require(source.checked_team(db, program).get("local_tools") == binding,
                            "attach_to_this_team_first")
            ticket = gate["ticket"]
            if action == "land":
                row = db.execute("""SELECT ticket FROM stage_run WHERE task=? AND ordinal=?
                                    AND kind='build' AND state='passed'""",
                                 (gate["task"], gate["ordinal"])).fetchall()
                control.require(len(row) == 1, "missing_measured_build")
                ticket = row[0][0]
        source.validate_ticket(ticket)
        if desktop or stage == "build":
            # Never offer to run a reserved attempt again after a lost reply.
            control.require(_unused(host, stage, ticket), "already_reserved")
    control.require(args.repo, "missing_head")
    for path in (args.repo, args.recipe, args.policy):
        if path is not None:
            control.canonical(str(path))
    control.require(host.root.parent not in (args.repo, *args.repo.parents)
                    and args.repo not in host.root.parents, "external_storage_required")
    head = args.head
    if desktop and not head:
        head = source.git(args.repo, "rev-parse", "--verify", "HEAD").strip().decode("ascii")
    control.require(head and re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", head), "missing_head")
    summary = dict(pin, action=action, task=gate["task"], attempt=gate["ordinal"],
                   repository=str(args.repo), commit=head)
    if action == "series":
        control.require(desktop and args.recipe and not args.policy and not args.branch, "need_recipe")
        return series.prepare(host, args, summary, ticket, binding)
    if action == "build":
        control.require(args.recipe and not args.policy and not args.branch, "need_recipe")
        job = runner.Job(ticket, args.repo, head, args.recipe, base=args.base, full=args.base is None,
                         fresh=True, recheck=args.recheck)
        try:
            proposal = runner.plan(host, job)
        except runner.ReviewError as error:
            if str(error) in ("suite_quarantined", "nothing_quarantined", "macos_requires_uncached_full_build",
                              "unsupported_macos_step", "apple_python_required"):
                raise control.Refused(str(error)) from None
            raise
        steps = proposal["scope"]["steps"]
        if args.recheck:
            summary.update(recheck=sorted(proposal["scope"]["quarantine"]), retries=0)
        if job.base is not None:
            spec, digest, identity = runner._recipe(job, host.root)
            scope = proposal["scope"]
            control.require((digest, identity) == (scope["recipeSha256"], scope["recipeFile"]), "changed_proposal")
            names = [s["name"] for s in spec["suites"]]
            chosen = [s["name"] for s in steps[1:]]
            summary.update(base=job.base, changed=scope["changed"], selected=chosen,
                           positions=[names.index(name) + 1 for name in chosen],
                           skipped=[name for name in names if name not in chosen])
        summary.update(recipeSha256=proposal["scope"]["recipeSha256"], full=job.full, fresh=True,
                       suites=len(steps)-1, seconds=sum(s["seconds"] for s in steps))
        def execute():
            return runner.run(host, job, proposal["scopeSha256"])
    elif action == "command":
        control.require(args.policy and not args.recipe and not args.branch, "need_policy")
        proposal = command_stage.plan(host, ticket, args.repo, head, args.policy)
        summary.update(policySha256=proposal["scope"]["check"]["policySha256"],
                       seconds=proposal["scope"]["check"]["seconds"])
        def execute():
            return command_stage.run(host, ticket, args.repo, head, args.policy, proposal["scopeSha256"])
    else:
        control.require(action == "land" and args.branch and not args.recipe, "need_local_branch")
        # A blank feature keeps the direct-child rule. Never derive a second
        # parent from the candidate itself, even when its Build passed.
        proposal = integration.plan(host, args.repo, ticket, args.branch, merge_from=args.feature,
                                    land_check=args.policy)
        scope = proposal["scope"]
        control.require(scope["head"] == head and "landing" in scope["build"], "different_commit")
        _merge_details(summary, scope)
        summary.update(branch=args.branch, old=scope["old"], evidenceSha256=scope["build"]["evidenceSha256"],
                       extraCheck="landCheck" in scope, seconds=scope.get("landCheck", {}).get("seconds", 0),
                       policySha256=scope.get("landCheck", {}).get("policySha256"))
        def execute():
            result = Gate(host.root, args.repo, head, expires, None, branch=args.branch, land_check=args.policy)
            status, decision = result._land(host, ticket, proposal["scopeSha256"], merge_from=args.feature)
            return dict(status=status, decision=decision)
    return dict(summary, actionSha256=proposal["scopeSha256"]), proposal, execute


@contextmanager
def installed_proposal(args, *, generation=None):
    """Open one installed journal. Only the returned callback can spend the proposal."""
    control.require(sys.platform in ("linux", "darwin"), "unsupported_host")
    try:
        package = source.DEFAULT_PACKAGE if args.desktop_key is None else source.desktop_package(args.desktop_key)
    except ValueError:
        raise control.Refused("invalid_desktop_key") from None
    with session_desktop.local_tool(args.registry, package, args.program, generation=generation) as host:
        proposal = _installed_review(args, host, desktop=generation is not None)
        if args.expect is not None:
            host.settle_timeout = 100
        yield host, proposal


def installed(args):
    """The desktop remains the only scheduler. Review an attachment or one exact gate."""
    with installed_proposal(args) as (_, plan):
        summary, _, execute = plan
        digest = _digest(summary)
        if args.action == "status":
            return dict(status=summary["outcome"], scope=summary)
        if args.expect is None:
            return dict(status="review", scope=summary, scopeSha256=digest)
        control.require(args.expect == digest, "changed_proposal")
        result = execute()
        answer = dict(action=args.action, scopeSha256=digest, status=result["status"])
        if "decision" in result:
            answer["decision"] = result["decision"]
        if args.action == "build" and result.get("receipt"):
            answer["verdict"] = result["receipt"]["verdict"]
        return answer
