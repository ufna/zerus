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
    from attention import control, digest
    from control import PAGE, require, session_views
finally:
    sys.path.pop(0)


FORMAT = "whitewh.decision/1"
BLOCKED = {"command", "notification", "delivery", "missing", "pending", "git_unknown", "error"}


def _decision(item, action, note):
    kind = item["kind"]
    require((kind == "held" and action == "retry") or (kind == "parked" and action == "unpark")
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


class _Page(session_views.SessionViews):
    """Add checks inside the ordinary display lease, including on each navigation command."""

    def __init__(self, host, team, storage):
        self.team = team
        self.storage = storage
        self.checkpoint = None
        self.checkpoint_identity = None
        self.outcome_sha = None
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
                _, identity, pin = _checkpoint(host)
                if self.checkpoint_identity is not None:
                    require(self.checkpoint_identity == identity, "changed_checkpoint")
                self.checkpoint_identity = identity
                if self.checkpoint is not None:
                    require(self.checkpoint == pin, "changed_checkpoint")
                self.checkpoint = pin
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
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        page = _Page(host, team, storage)
        for n in range(6):
            frame = page.open()
            view, token = frame["view"], frame["token"]
            navigation = _route(view, item)
            if navigation is None:
                break
            require(n < 5, "return_to_plan")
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
        return dict(scope=scope, scopeSha256=digest(scope))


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
    require(command == _decision(item, command["id"], command.get("value"))
            and view["revision"] == team["revision"] and _route(view, item) is None, "invalid_decision")
    _offered(view, command)
    _current(root, team, item, outcome=outcome)
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        page = _Page(host, team, scope["storageSha256"])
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
            cmd.add_argument("--decision", choices=("retry", "unpark", "allow", "deny"), required=True)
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
            raw = sys.stdin.buffer.read(control.LIMIT + 1)
            require(len(raw) <= control.LIMIT, "oversize_review")
            result = resolve(args.operator.partition("=")[::2], json.loads(raw, object_pairs_hook=control.unique),
                             args.scope, outcome=args.action == "outcome")
        encoded = control.encode(result)
        require(len(encoded) <= control.LIMIT, "oversize_review")
        print(encoded.decode())
        return int("scope" not in result and result["status"] != "applied")
    except Exception as error:
        code = str(error) if isinstance(error, (control.Refused, attention.Invalid)) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
