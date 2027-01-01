"""Open one attention item for private review and apply one approved page offer."""

from contextlib import closing, contextmanager
import json
from pathlib import Path
import re
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import attention
    import whitewh
    from attention import control, digest
    from control import PAGE, require, session_views
finally:
    sys.path.pop(0)


FORMAT = "whitewh.decision/1"
BLOCKED = {"command", "notification", "delivery", "missing", "pending", "git_unknown", "error"}
APPROVALS = ("approve", "approve-plan")
MAX_PAGES = 128
REVIEW_BYTES = 1 << 20


def _decision(item, action, note):
    kind = item["kind"]
    require((kind == "draft" and item.get("mode") == "standard" and action == "approve")
            or (kind == "plan" and action == "approve-plan")
            or (kind == "held" and action == "retry") or (kind == "parked" and action == "unpark")
            or (kind == "inbox" and item["state"] == "ready" and item["topic"] in ("add", "pipeline", "retry")
                and action in ("allow", "deny")), "unsupported_decision")
    if action in ("retry", "deny"):
        require(type(note) is str and note.strip() == note and note.isprintable()
                and 0 < len(note.encode()) <= (32 if action == "retry" else 96), "invalid_note")
        return dict(id=action, value=note)
    require(note is None, "unexpected_note")
    return dict(id=action)


def _identity(root):
    return digest([attention.stamp(root.parent, folder=True)[:2], attention.stamp(root, folder=True)[:2],
                   attention.stamp(root / "operator.db")[:2]])


def _checkpoint(host):
    path = host.state_dir / "checkpoint"
    require(path.resolve(strict=True) == path, "unsafe_checkpoint")
    stamp = attention.stamp(path, private=False)
    marker = attention.stamp(path.with_name("checkpoint.initialized"), private=False)
    identity = digest([str(path), stamp[:2], marker])
    return path, identity, digest([stamp, marker])


def _check_recovery(host, token, identity, before):
    # The display host converts an absent guest decision to a final refusal.
    # Only the original, unchanged pre-command checkpoint may prove absence.
    path, current, pin = _checkpoint(host)
    require(current == identity, "changed_checkpoint")
    if pin != before:
        with attention.snapshot(path) as db:
            decision = db.execute("SELECT status FROM decision WHERE request=?", (token,)).fetchone()
            require(decision and decision[0] in ("applied", "refused", "stale"), "changed_checkpoint")
        require(_checkpoint(host) == (path, current, pin), "changed_checkpoint")


def _current(root, team, item, *, outcome=False):
    # Reuse attention's private snapshot, including the reviewed variant,
    # roster, installation binding, supported checkpoint and history checks.
    current, rows = {}, []

    def collect(kind, **fields):
        rows.append(dict(team=team["name"], kind=kind, action=attention.ACTIONS[kind], **fields))

    attention.inspect(root, current, int(time.time()), collect)
    require(len(rows) <= 200 and current["status"] == "active" and digest(str(root)) == team["pathSha256"]
            and all(current[k] == team[k] for k in ("generation", "programSha256", "scopeSha256")),
            "changed_installation")
    if not outcome:
        require(current["revision"] == team["revision"] and current["remaining"] == team["remaining"]
                and item in rows, "changed_item")
        require(not any(row["kind"] in BLOCKED for row in rows), "unresolved_input")


def _assignments(data, tasks, phases):
    """Plan cards omit long details, role constraints and some routes. Keep whole draft fields."""
    allowed = set("n phase text details criteria deps minutes owner routes rounds pipeline automatic_slot "
                  "output paths advisory standby parent children sublead work_role stage_roles model_routes "
                  "urgent escalate may_wait state ordinal index reason note created".split())
    assignments = []
    for task in tasks.values():
        if task["phase"] not in phases:
            continue
        # Never copy attempts, tickets or a newly introduced policy without review.
        require(task.keys() <= allowed and whitewh.unstarted(task) and not task["reason"] and not task["note"],
                "unsupported_assignment")
        stages = ["work", *data["catalog"][task["pipeline"]]]
        route = [dict(stage=s, slot=whitewh.executor(task, s, len(data["roles"]))) for s in stages]
        assignments.append(dict(task, stages=route))
    return assignments


def _approval(host, program, path, item, team, *, applying=False):
    """Rebuild the permission and draft projection under the display lease, including on apply."""
    with attention.snapshot(path) as db:
        version, data, tasks = attention._draft(db)
        require(attention._draft_sha(version, data, tasks) == item["draftSha256"]
                and data["revision"] == team["revision"], "changed_item")
        # A previously delivered job may be awaiting a result. Its launch
        # and submitted stage have already consumed the corresponding budget.
        pending = db.execute(f"SELECT kind,slot FROM stage_run WHERE state IN {whitewh.WAITING} "
                             "ORDER BY rowid LIMIT 17").fetchall()
        require(len(pending) <= len(data["roles"]), "changed_item")
    require(data.get("previous_team") == control.source_pin(program)
            and len(data["roles"]) == len(host.targets), "changed_installation")
    all_phases = item["kind"] == "plan"
    if applying and not all_phases:
        require(data["selected"] == item["phase"], "changed_item")
    one_pass = whitewh.estimate_operations(data, tasks.values(), pending,
                                            phase_number=item.get("phase"), all_phases=all_phases)
    selected = range(1, item["phases"] + 1) if all_phases else [item["phase"]]
    require(not all_phases or len(data["phases"]) == item["phases"], "changed_item")
    phases = []
    for number in selected:
        phase = data["phases"][number - 1]
        require(not phase["released"] and not phase.get("free") and not phase.get("closed")
                and "auto" not in phase and "urgent_of" not in phase, "unsupported_decision")
        # Only the whole-plan guest review enumerates every possible balancing move.
        require(all_phases or not phase.get("balance"), "review_balancing_in_plan")
        phases.append(dict(phase, phase=number))
    assignments = _assignments(data, tasks, selected)
    require(len(assignments) == item["tasks"] > 0, "changed_item")
    remaining, expires = attention.one(host.db, "SELECT budget,expires FROM installation")
    owners = [json.loads(row[0], object_pairs_hook=control.unique) for row in
              host.db.execute("SELECT approval FROM owners ORDER BY machine LIMIT 9")]
    limits = {(r["limit"], r["per_hour"]) for r in owners}
    require(len(limits) == 1 and len(owners) <= 8, "changed_installation")
    limit, hourly = limits.pop()
    require(remaining == team["remaining"] <= limit <= 128 and expires > time.time(), "changed_installation")
    slots = []
    for n, target in enumerate(host.targets.values(), 1):
        slot, = target["slots"]
        slots.append(dict(slot=n, role=data["roles"][n - 1], agent=slot["agent"],
                          existing="existing" in slot, remote=bool(target.get("alias")), targetSha256=digest(target),
                          **{k: slot[k] for k in ("model", "effort") if k in slot}))
    maximum, result = host.message_limits(program)
    require((version >= 1000) == bool(result), "changed_installation")
    authority = dict(limit=limit, perOwnerHour=hourly, remaining=remaining, expires=expires, slots=slots, onePass=one_pass,
                     maxTextBytes=maximum, resultTextBytes=result, paused=data["paused"],
                     pools=data.get("pools", {}), unavailable=data["unavailable"])
    return dict(authority=authority, checkpointVersion=version, phases=phases, assignments=assignments)


def _check_pages(item, pages, final):
    """Require the full ordered review. Display strings never establish the budget."""
    require(type(pages) is list and 1 <= len(pages) <= MAX_PAGES and pages[-1] == final, "incomplete_review")
    whole = item["kind"] == "plan"
    if not whole:
        require(len(pages) == (item["tasks"] + whitewh.PAGE - 1) // whitewh.PAGE, "incomplete_review")
    for n, page in enumerate(pages, 1):
        actions = {a["id"] for a in page["actions"]}
        require(("prev" in actions) == (n > 1) and ("next" in actions) == (n < len(pages))
                and page["revision"] == final["revision"] - len(pages) + n, "incomplete_review")
        require(page["title"].endswith(" / Review whole plan" if whole else " / Plan"), "incomplete_review")


def _history(host, token, pages):
    # Each navigation consumes the preceding view. Check the original receipts,
    # including the content of every earlier page, before submitting the last.
    rows = host.db.execute("""SELECT digest,status FROM view_tickets WHERE activation=?
        AND surface='page' AND selection IS NULL AND rowid<=(SELECT rowid FROM view_tickets WHERE token=?)
        ORDER BY rowid DESC LIMIT ?""", (host.generation, token, len(pages))).fetchall()
    require(len(rows) == len(pages) and all(row["digest"] == session_views.views.validate(view)
            and (not n or row["status"] == "applied") for n, (view, row) in enumerate(zip(reversed(pages), rows))),
            "different_review")


def _admit_review(host, token, review):
    """The host binds only the final page. Pin the complete approval before submitting it."""
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        # A command replaces the offer row with its receipt in one transaction.
        # Keep the pin across that replacement, then prune with the host's 320-ticket bound.
        host.db.execute("CREATE TABLE IF NOT EXISTS whitewh_approvals(token TEXT PRIMARY KEY, digest TEXT NOT NULL)")
        host.db.execute("DELETE FROM whitewh_approvals WHERE token NOT IN (SELECT token FROM view_tickets)")
        require(host.db.execute("SELECT count(*) FROM whitewh_approvals").fetchone()[0] < 320, "review_limit")
        added = host.db.execute("""INSERT OR IGNORE INTO whitewh_approvals
            SELECT token,? FROM view_tickets WHERE token=? AND activation=? AND status IS NULL AND expires>?""",
                                (review, token, host.generation, time.time()))
        require(added.rowcount == 1, "stale_offer")


class _Page(session_views.SessionViews):
    """Add checks inside the ordinary display lease, including on each navigation command."""

    def __init__(self, host, team, storage, approval=None):
        self.team = team
        self.storage = storage
        self.checkpoint = None
        self.checkpoint_identity = None
        self.outcome_sha = None
        self.approval = approval
        self.details = None
        self.pages = None
        self.review_sha = None
        super().__init__([host])

    @contextmanager
    def _access(self, host, req):
        with super()._access(host, req) as acquired:
            require(acquired and host.generation == self.team["generation"] and _identity(host.root) == self.storage,
                    "changed_installation")
            saved = host.db.execute("SELECT * FROM whitewh_control WHERE generation=?", (host.generation,)).fetchone()
            program, sha = host.db.execute("SELECT program,digest FROM installation").fetchone()
            require(saved and saved["scope_sha"] == self.team["scopeSha256"]
                    and saved["binding"] == control.binding(host, saved["cli"], saved["cli_sha"], saved["scope_sha"])
                    and sha == self.team["programSha256"] == control.digest(program) and control.recognized(program),
                    "changed_installation")
            if req["op"] == "outcome":
                # Check the consumed action under the same lease as its
                # outcome lookup. Another tool can use an open page offer.
                row = host.db.execute("SELECT status FROM view_tickets WHERE token=?", (req["token"],)).fetchone()
                if row and row[0] in ("applied", "refused", "unknown"):
                    if self.approval:
                        require(host._has("whitewh_approvals") and host.db.execute(
                            "SELECT 1 FROM whitewh_approvals WHERE token=? AND digest=?",
                            (req["token"], self.review_sha)).fetchone(), "different_review")
                    proof = host.db.execute("""SELECT input_digest FROM
                        (SELECT * FROM control ORDER BY seq DESC LIMIT 1024)
                        WHERE generation=? AND request=? AND action='command' AND outcome='unknown' LIMIT 2""",
                                            (host.generation, req["token"])).fetchall()
                    require([r[0] for r in proof] == [self.outcome_sha], "different_command")
                    if row[0] == "unknown":
                        _check_recovery(host, req["token"], self.checkpoint_identity, self.checkpoint)
            else:
                require(not host.unsettled() and not host.db.execute(
                    "SELECT 1 FROM effects WHERE state IN ('unknown','declining') "
                    "OR delivery='unknown' LIMIT 1").fetchone(), "unresolved_input")
                require(not host._has("whitewh_land") or not host.db.execute(
                    "SELECT 1 FROM whitewh_land WHERE state='unknown' LIMIT 1").fetchone(), "unresolved_input")
                require(not host._has("whitewh_switch") or not host.db.execute(
                    "SELECT 1 FROM whitewh_switch WHERE confirmed IS NULL LIMIT 1").fetchone(), "unresolved_input")
                path, identity, pin = _checkpoint(host)
                if self.checkpoint_identity is not None:
                    require(self.checkpoint_identity == identity, "changed_checkpoint")
                self.checkpoint_identity = identity
                if self.checkpoint is not None:
                    require(self.checkpoint == pin, "changed_checkpoint")
                self.checkpoint = pin
                if self.approval:
                    details = _approval(host, program, path, self.approval, self.team, applying=self.pages is not None)
                    if self.pages is not None:
                        _history(host, req["token"], self.pages)
                    require(self.details is None or digest(details) == digest(self.details), "different_review")
                    self.details = details
                    if self.pages is not None:
                        _admit_review(host, req["token"], self.review_sha)
            yield acquired

    def open(self):
        frame = self.request(dict(PAGE, op="view"))
        require("unresolved" not in frame and frame["view"]["revision"] == self.team["revision"], "changed_page")
        return frame

    def send(self, token, command):
        try:
            return self.request(dict(PAGE, op="command", token=token, **command))
        except control.Refused:
            raise
        except Exception:
            # The outcome of this offer is the only permitted recovery.
            return {"status": "unknown"}


def _route(view, item):
    """Return the next navigation action or None at the exact detail page."""
    screen = view["title"].rsplit(" / ", 1)[-1]
    if item["kind"] == "inbox":
        n = item["request"]
        if screen == "Lead request" and view["rows"][0]["label"] == f"Request #{n}  /  Ready":
            return None
        if screen == "Lead inbox":
            return dict(id="letter", value=str(n))
        if screen in ("Lead request", "Team operations"):
            return dict(id="inbox")
        if screen == "Workflow":
            return dict(id="operations")
        if screen == "Plan":
            return dict(id="workflow")
    else:
        n = item["task"]
        if screen == "Task" and view["rows"][0]["label"].startswith(f"#{n}  "):
            require(any(r["label"] == "Plan" and f"Attempt {item['attempt']}  /" in r["value"]
                        for r in view["rows"]), "changed_attempt")
            return None
        if screen == "Plan":
            return dict(id="open", value=str(n))
    require(screen in ("Task", "Lead request", "Lead inbox", "Workflow", "Team operations", "Phases", "Designer"),
            "return_to_plan")
    return dict(id="home")


def _offered(view, command):
    require(any(a["id"] == command["id"] and ("input" in a) == ("value" in command)
                for a in view["actions"]), "action_unavailable")


def _begin(view, item):
    """Always start a new review on page one. Never adopt a partly viewed approval."""
    screen = view["title"].rsplit(" / ", 1)[-1]
    if screen == "Plan":
        if item["kind"] == "plan" and any(a["id"] == "review-plan" for a in view["actions"]):
            return dict(id="review-plan"), True
        return dict(id="phases"), False
    if screen == "Phases":
        return dict(id="select", value=str(item.get("phase", 1))), item["kind"] == "draft"
    require(screen in ("Review whole plan", "Task", "Lead request", "Lead inbox", "Workflow", "Team operations",
                       "Designer"), "return_to_plan")
    return dict(id="home"), False


def review(operators, expected, row, decision, note=None):
    """Open and inspect the selected private item. Only page navigation is permitted."""
    require(sys.platform == "linux" and type(row) is int and 1 <= row <= 3200
            and re.fullmatch("[0-9a-f]{64}", expected), "invalid_selection")
    report = attention.report(operators, limit=1, offset=row - 1, expect=expected)
    require(report["rows"], "missing_item")
    item = report["rows"][0]
    command = _decision(item, decision, note)
    team = next(t for t in report["teams"] if t["name"] == item["team"])
    root = Path(dict(operators)[team["name"]])
    _current(root, team, item)
    initial = team["revision"]
    storage = _identity(root)
    approval = item if decision in APPROVALS else None
    pages, collecting = [], False
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        page = _Page(host, team, storage, approval)
        for n in range(5 + MAX_PAGES):
            frame = page.open()
            view, token = frame["view"], frame["token"]
            if collecting:
                pages.append(view)
                navigation = dict(id="next") if any(a["id"] == "next" for a in view["actions"]) else None
            elif approval:
                navigation, collecting = _begin(view, item)
            else:
                navigation = _route(view, item)
            if navigation is None:
                break
            require(n < 5 or pages, "return_to_plan")
            require(len(pages) < MAX_PAGES, "oversize_review")
            _offered(view, navigation)
            answer = page.send(token, navigation)
            if answer["status"] != "applied":
                return dict(answer, navigationOffer=control.reference(token))
            team["revision"] += 1
            page.checkpoint = None
        _offered(view, command)
        _current(root, team, item)
        ticket = host.db.execute("SELECT status,expires FROM view_tickets WHERE token=?", (token,)).fetchone()
        require(ticket and ticket["status"] is None, "stale_offer")
        scope = dict(format=FORMAT, queueSha256=expected, row=row, initialRevision=initial,
                     team=team, item=item, command=command,
                     storageSha256=storage, checkpointSha256=page.checkpoint,
                     checkpointIdentitySha256=page.checkpoint_identity, view=view,
                     offer=control.reference(token), expires=ticket["expires"])
        if approval:
            _history(host, token, pages)
            scope.update(page.details, pages=pages)
            _check_pages(item, pages, view)
            require(0 < scope["authority"]["onePass"] <= team["remaining"], "insufficient_budget")
        result = dict(scope=scope, scopeSha256=digest(scope))
        require(len(control.encode(result)) < (REVIEW_BYTES if approval else control.LIMIT), "oversize_review")
        return result


def _ticket(host, scope):
    # As in control.py, reveal only the hash of the one-use page ticket.
    rows = host.db.execute("""SELECT * FROM view_tickets WHERE activation=? AND
        surface='page' AND selection IS NULL ORDER BY rowid DESC LIMIT 321""", (host.generation,)).fetchall()
    return next((r for r in rows if control.reference(r["token"]) == scope["offer"]), None)


def resolve(operator, proposal, expected, *, outcome=False):
    """Submit exactly one reviewed command, or query only the original outcome."""
    scope = proposal["scope"]
    require(sys.platform == "linux" and scope["format"] == FORMAT
            and expected == proposal["scopeSha256"] == digest(scope), "different_review")
    name, path = operator
    root = control.canonical(str(path))
    team, item, view, command = (scope[k] for k in ("team", "item", "view", "command"))
    require(team["name"] == item["team"] == name and digest(str(root)) == team["pathSha256"]
            and _identity(root) == scope["storageSha256"], "wrong_operator")
    approval = item if command["id"] in APPROVALS else None
    require(command == _decision(item, command["id"], command.get("value"))
            and view["revision"] == team["revision"], "invalid_decision")
    if approval:
        _check_pages(item, scope["pages"], view)
        cost = scope["authority"]["onePass"]
        require(type(cost) is int and 0 < cost <= team["remaining"], "insufficient_budget")
    else:
        require(_route(view, item) is None, "invalid_decision")
    _offered(view, command)
    _current(root, team, item, outcome=outcome)
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        page = _Page(host, team, scope["storageSha256"], approval)
        if approval:
            page.pages = scope["pages"]
            page.review_sha = expected
            page.details = {k: scope[k] for k in ("phases", "assignments", "authority", "checkpointVersion")}
        page.checkpoint = scope["checkpointSha256"]
        page.checkpoint_identity = scope["checkpointIdentitySha256"]
        require(all(re.fullmatch("[a-f0-9]{64}", s) for s in (page.checkpoint, page.checkpoint_identity)),
                "invalid_checkpoint")
        ticket = _ticket(host, scope)
        if not ticket:
            return {"status": "unknown" if outcome else "stale"}
        require(ticket["digest"] == session_views.views.validate(view) and ticket["expires"] == scope["expires"],
                "different_offer")
        token = ticket["token"]
        if outcome:
            event = dict(surface="page", selection=None, request=token, revision=view["revision"], **command)
            page.outcome_sha = control.digest(json.dumps(event, sort_keys=True).encode())
            return page.request(dict(PAGE, op="outcome", token=token))
        if ticket["status"] is not None or ticket["expires"] <= time.time():
            return {"status": "stale"}
        return page.send(token, command)


def main(argv=None):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    sub = parser.add_subparsers(dest="action", required=True)
    for name in ("review", "apply", "outcome"):
        cmd = sub.add_parser(name, allow_abbrev=False)
        cmd.add_argument("--operator", action="append" if name == "review" else "store",
                         required=True, metavar="NAME=/absolute/folder")
        if name == "review":
            cmd.add_argument("--expect", required=True)
            cmd.add_argument("--row", type=int, required=True)
            cmd.add_argument("--decision", choices=("retry", "unpark", "allow", "deny", *APPROVALS), required=True)
            cmd.add_argument("--note-file")
        else:
            cmd.add_argument("--scope", required=True)
    try:
        args = parser.parse_args(argv)
        if args.action == "review":
            note = None
            if args.note_file:
                note = control.read(control.canonical(args.note_file), 385).decode().removesuffix("\n")
            result = review([v.partition("=")[::2] for v in args.operator], args.expect, args.row,
                            args.decision, note)
        else:
            raw = sys.stdin.buffer.read(REVIEW_BYTES + 1)
            require(len(raw) <= REVIEW_BYTES, "oversize_review")
            proposal = json.loads(raw, object_pairs_hook=control.unique)
            require(len(raw) <= control.LIMIT or proposal["scope"]["command"]["id"] in APPROVALS, "oversize_review")
            result = resolve(args.operator.partition("=")[::2], proposal, args.scope, outcome=args.action == "outcome")
        encoded = control.encode(result)
        print(encoded.decode())
        return int("scope" not in result and result["status"] != "applied")
    except Exception as error:
        code = str(error) if isinstance(error, (control.Refused, attention.Invalid)) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
