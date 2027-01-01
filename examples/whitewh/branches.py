"""Approve a bounded per-task branch policy for a local WhiteWh checkout batch."""

from contextlib import closing
import json
from pathlib import Path
import re
import secrets
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import branch_git
    import control
    import whitewh
    from control import canonical, digest, encode, operator, require
    from integration import ReviewError, git, source, tracked
finally:
    sys.path.pop(0)


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "enable", "status", "confirm"):
        command = actions.add_parser(name, allow_abbrev=False)
        command.add_argument("--operator", required=True)
        if name in ("plan", "enable"):
            command.add_argument("--batch", required=True)
            command.add_argument("--slot", type=int, action="append", required=True)
            command.add_argument("--pin-reviews", action="store_true",
                                 help="Require a new clean commit for successful Work on the selected slots")
        if name in ("enable", "confirm"):
            command.add_argument("--scope", required=True)
        if name == "confirm":
            command.add_argument("--effect", required=True)
        if name == "status":
            command.add_argument("--after", type=int, default=0, help="Continue from nextAfter")
    return parser.parse_args(argv)


def options(policy, area):
    home = area["home"]
    return dict(home_ref=home, base_ref=policy["base"], base_head=policy["head"],
                allowed=[f"{home}-task-{number}" for number in range(1, 65)])


def proposal(host, args):
    saved = operator(host)
    require(not host._has("whitewh_branches") and not host._has("notifications")
            and not host.db.execute("SELECT 1 FROM effects LIMIT 1").fetchone(),
            "before_first_launch_only")
    path = canonical(args.batch)
    control.private(path.parent)
    record = json.loads(control.read(path, control.LIMIT), object_pairs_hook=control.unique)
    match = re.fullmatch(r"\.whitewh-([a-z][a-z0-9-]{0,23})\.batch", path.name)
    detail = record["scope"]
    require(match and digest(encode(detail)) == record["scopeSha256"] and detail["api"] == 1
            and detail["root"] == str(path.parent) and detail["operator"] == str(host.root), "wrong_batch")
    ready = json.loads(control.read(path.with_suffix(".ready"), control.LIMIT), object_pairs_hook=control.unique)
    program, sha, expires = host.db.execute("SELECT program,digest,expires FROM installation").fetchone()
    require(saved["scope_sha"] == ready["controlScopeSha256"] and saved["cli_sha"] == detail["cliSha256"]
            and sha == digest(program) == detail["programSha256"] and control.recognized(program),
            "different_approval")
    grant = dict(api=1, operator=str(host.root), generation=host.generation, sessionScope=saved["scope_sha"],
                 batch=record["scopeSha256"], program=sha, expires=expires, base=detail["base"],
                 head=detail["source"]["head"], slots={})
    if args.pin_reviews:
        grant["pinReviews"] = True
    targets = list(host.targets.values())
    require(len(targets) == len(ready["pins"]) == len(detail["areas"]) and len(set(args.slot)) == len(args.slot)
            and all(1 < seat < len(targets) for seat in args.slot), "invalid_worker")
    for seat in sorted(args.slot):
        area, target = detail["areas"][seat - 1], targets[seat - 1]
        name = f"{match[1]}-slot-{seat}"
        folder = path.parent / name
        home = "refs/heads/whitewh/" + name
        require(area["slot"] == seat and area.get("placement", "worktree") == "worktree"
                and area["branch"] == home and not area.get("task") and not target.get("alias")
                and len(target["slots"]) == 1 and not target["slots"][0].get("existing")
                and target["slots"][0]["folder"] == str(folder), "dedicated_worker_required")
        slot = dict(folder=str(folder), home=home, branches=f"{home}-task-1 through {home}-task-64")
        kwargs = options(grant, slot)
        pin = branch_git.inspect_slot(folder, **kwargs)
        original = ready["pins"][seat - 1]
        require(pin["directory"] == target["slots"][0]["expected_directory"] == original["directory"]
                and pin["admin"] == original["admin"] and pin["repository"] == detail["source"]["repository"]
                and pin["areaScopeSha256"] == area["scopeSha256"]
                and tracked(folder, home) == grant["head"]
                and git(folder, "symbolic-ref", "--no-recurse", "HEAD") == home.encode() + b"\n",
                "changed_checkout")
        # No pre-existing task ref earns the right to supply code. Check
        # exact names again on first use, including refs outside loose storage.
        require(not git(folder, "for-each-ref", "--count=1", "--format=%(refname)", "--",
                        *kwargs["allowed"]), "occupied_branch")
        slot["pin"] = pin
        grant["slots"][str(seat)] = slot
    require(len(encode(grant)) < control.LIMIT - 256, "oversize_policy")
    return dict(scope=grant, scopeSha256=digest(encode(grant)))


def enable(host, plan, expected):
    require(plan["scopeSha256"] == expected, "different_proposal")
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        row = operator(host)
        require(not host.db.execute("SELECT 1 FROM effects LIMIT 1").fetchone(), "before_first_launch_only")
        host.db.execute("CREATE TABLE whitewh_branches(policy BLOB NOT NULL)")
        host.db.execute("INSERT INTO whitewh_branches VALUES(?)", (encode(plan["scope"]),))
        host.db.execute("""CREATE TABLE whitewh_switch(
            seq INTEGER PRIMARY KEY, effect TEXT UNIQUE, seat TEXT, task INTEGER,
            previous TEXT, previous_head TEXT, branch TEXT, head TEXT, stamp INTEGER, confirmed INTEGER)""")
        host.db.execute("CREATE INDEX whitewh_pending ON whitewh_switch(seq) WHERE confirmed IS NULL")
        if plan["scope"].get("pinReviews"):
            host.db.execute("""CREATE TABLE whitewh_commits(
                work TEXT PRIMARY KEY, slot INTEGER NOT NULL, task INTEGER NOT NULL, attempt INTEGER NOT NULL,
                base TEXT NOT NULL, head TEXT, notice TEXT UNIQUE NOT NULL, applied INTEGER NOT NULL DEFAULT 0,
                UNIQUE(task,attempt))""")
        new = control.binding(host, row["cli"], row["cli_sha"], row["scope_sha"])
        host.db.execute("UPDATE whitewh_control SET binding=? WHERE generation=?", (new, host.generation))
    return dict(status="enabled", scopeSha256=expected)


def policy(host):
    saved = operator(host)
    data = host.db.execute("SELECT policy FROM whitewh_branches").fetchone()[0]
    value = json.loads(data)
    require(value["generation"] == host.generation and value["sessionScope"] == saved["scope_sha"],
            "wrong_generation")
    return value


def history(host, *, after=0):
    if not host._has("whitewh_branches"):
        return dict(status="off")
    raw = host.db.execute("SELECT policy FROM whitewh_branches").fetchone()[0]
    require(type(after) is int and 0 <= after <= control.MAX_OPERATIONS, "invalid_cursor")
    # Both journals append on consecutive integer keys and never remove rows.
    # A pending switch on any page blocks further sends.
    end = after + 128
    pending = host.db.execute("SELECT 1 FROM whitewh_switch WHERE confirmed IS NULL LIMIT 1").fetchone()
    rows = host.db.execute("SELECT * FROM whitewh_switch WHERE seq>? AND seq<=? ORDER BY seq LIMIT 128",
                           (after, end)).fetchall()
    last = host.db.execute("SELECT coalesce(max(seq),0) FROM whitewh_switch").fetchone()[0]
    result = dict(status="unknown" if pending else host._status(),
                  scopeSha256=digest(raw), switches=[dict(row) for row in rows])
    if json.loads(raw).get("pinReviews"):
        commits = host.db.execute("""SELECT work,slot,task,attempt,base,head,applied
                                     FROM whitewh_commits WHERE rowid>? AND rowid<=?
                                     ORDER BY rowid LIMIT 128""", (after, end)).fetchall()
        last = max(last, host.db.execute("SELECT coalesce(max(rowid),0) FROM whitewh_commits").fetchone()[0])
        result["commits"] = [dict(row) for row in commits]
    require(last <= control.MAX_OPERATIONS, "invalid_history")
    if last > end:
        result["nextAfter"] = end
    return result


def confirm(host, args):
    grant = policy(host)
    require(args.scope == digest(encode(grant)), "different_proposal")
    pending = host.db.execute("SELECT * FROM whitewh_switch WHERE effect=?", (args.effect,)).fetchone()
    require(pending, "unknown_effect")
    if pending["confirmed"] is None:
        area = grant["slots"][pending["seat"]]
        branch_git.verify_landing(Path(area["folder"]), pin=area["pin"], **options(grant, area),
                                  target=pending["branch"], head=pending["head"])
        with host.db:
            host.db.execute("UPDATE whitewh_switch SET confirmed=? WHERE seq=? AND confirmed IS NULL",
                            (int(time.time()), pending["seq"]))
    return dict(status="confirmed", effect=args.effect)


def execute(args):
    require(sys.platform == "linux", "linux_required")
    root = canonical(args.operator)
    control.private(root.parent)
    database = control.operator_database(root)
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        if args.action == "status":
            host.db.execute("BEGIN")
            return history(host, after=args.after)
        with control.coordinator(database), host._lock(seconds=1):
            if args.action == "confirm":
                return confirm(host, args)
            plan = proposal(host, args)
            return plan if args.action == "plan" else enable(host, plan, args.scope)


def _idle(host, row, machine, slot):
    """Check readiness before Git. The owner checks again at the actual send."""
    start = host.db.execute("SELECT * FROM effects WHERE handle=? AND op='start' AND state='confirmed'",
                            (row["handle"],)).fetchone()
    require(start and start["target"] == row["target"], "wrong_worker")
    origin = json.loads(start["origin"])
    name = origin["name"]
    first = origin["conversation_id"] == ""
    flags = ["--skip-processes", "--after", str(2**63 - 1)] if first else ["--summary"]
    snap = host._call(machine, ["inspect", name, *flags])
    require(all(snap.get(k) == origin[k] for k in ("run_id", "session_id")), "wrong_worker")
    if any(snap.get(field) != slot[k] for k, field in
           (("account", "account_id"), ("model", "model"), ("effort", "effort")) if k in slot):
        # Match the ordinary send path. A changed pin retires the request
        # before Git, including a ticket whose earlier expect reply was lost.
        host._decline(row, machine)
        return False
    if first:
        require(snap.get("conversation_id") in ("", None) and slot["agent"] == snap.get("agent") == "codex"
                and snap.get("cwd") == slot["folder"] and snap.get("name") == name
                and snap.get("launch_id") == origin["launch_id"] == start["request"], "wrong_worker")
        if snap.get("first_message_can_send") is not True:
            return False
        current = host._first_origin(machine, name, origin["session_id"])
    else:
        require(snap.get("conversation_id") == origin["conversation_id"], "wrong_worker")
        if snap.get("activity") != "idle":
            return False
        current = host._origin(machine, name)
    require(current == origin, "wrong_worker")
    return True


def _work(host, row, seat, *, review_base=None):
    # The guest owns the workflow. Match its durable reservation to the
    # operator's opaque effect instead of interpreting any task text.
    path = host.state_dir / "checkpoint"
    require(path.is_file() and not path.is_symlink() and path.with_name("checkpoint.initialized").is_file(),
            "missing_checkpoint")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN")
        db.row_factory = sqlite3.Row
        run = db.execute("SELECT * FROM stage_run WHERE id=?", (row["id"],)).fetchone()
        require(run and run["slot"] == int(seat) and json.loads(run["request"]) == json.loads(row["body"]),
                "wrong_reservation")
        if run["kind"] not in ("work", "verify"):
            return None
        task = run["task"]
        saved = db.execute("SELECT data FROM task WHERE number=?", (task,)).fetchone()
        require(saved and type(task) is int and 1 <= task <= 64, "invalid_task")
        data = json.loads(saved[0])
        require(data["owner"] == int(seat) and data["state"] == "running" and data["run"] == row["id"]
                and data["ordinal"] == run["ordinal"] and data["n"] == task, "changed_assignment")
        require("baseline" not in data, "shared_baseline_requires_fixed_branch")
        if review_base and run["kind"] == "work":
            program = host.db.execute("SELECT program FROM installation").fetchone()[0]
            team = source.checked_team(db, program)
            n = len(review_base)
            if not whitewh.commit_prompt_fits(data, "1" * n, "2" * n,
                                             max_bytes=host.text_bytes(program), catalog=team["catalog"],
                                             result_text_bytes=host.message_limits(program)[1]):
                # No Git, expect, send or first-turn admission has occurred.
                # Refuse just this request so unrelated work can still run.
                host._refuse_request(row, problem="branch_commit_text_limit")
                return False
        return task


def capture(host, row):
    """Freeze the first observed task tip before publishing the owner's Work result."""
    grant = policy(host)
    seat = str(list(host.targets).index(row["target"]) + 1)
    if not grant.get("pinReviews") or seat not in grant["slots"]:
        return
    work = row["id"]
    if host.db.execute("SELECT 1 FROM whitewh_commits WHERE work=?", (work,)).fetchone():
        # A previous operator died before publishing the same owner receipt.
        return
    task = _work(host, row, seat)
    match = re.fullmatch(r"work-([1-9][0-9]*)-([1-9][0-9]*)(?:-resume)?", work)
    require(match and task == int(match[1]), "wrong_reservation")
    area = grant["slots"][seat]
    folder = Path(area["folder"])
    branch = f"{area['home']}-task-{task}"
    switch = host.db.execute("SELECT branch,confirmed FROM whitewh_switch WHERE seat=? ORDER BY seq DESC LIMIT 1",
                             (seat,)).fetchone()
    require(switch and switch["confirmed"] and switch["branch"] == branch, "wrong_task_branch")
    base = grant["head"]
    try:
        head = branch_git.review_commit(folder, pin=area["pin"], target=branch, **options(grant, area))
        # An empty commit or an amended message cannot answer a returned review.
        prior = host.db.execute("SELECT head FROM whitewh_commits WHERE task=? AND head IS NOT NULL", (task,))
        previous = [base, *(p[0] for p in prior)]
        trees = git(folder, "rev-parse", head + "^{tree}", *(p + "^{tree}" for p in previous)).splitlines()
        if len(trees) != 1 + len(previous) or trees[0] in trees[1:]:
            head = None
    except ReviewError:
        # Work still received a real answer. Hold the attempt, without
        # attaching whatever another look at this checkout might yield.
        head = None
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        require(policy(host) == grant, "changed_policy")
        host.db.execute("""INSERT INTO whitewh_commits(work,slot,task,attempt,base,head,notice)
                           VALUES(?,?,?,?,?,?,?)""",
                        (work, int(seat), task, int(match[2]), base, head, secrets.token_hex(16)))


def inform(host):
    """Publish evidence through the normal, idempotent operator input channel."""
    rows = host.db.execute("""SELECT c.* FROM whitewh_commits c JOIN effects e ON c.work=e.id
                              WHERE e.state='confirmed' AND e.result=1 AND c.applied=0
                              ORDER BY c.rowid LIMIT 128""").fetchall()
    for row in rows:
        scope = f"{row['base']} {row['head']}" if row["head"] else "missing"
        value = f"commit {row['work']} {scope}"
        status = host.notify(row["notice"], value)
        if status == {"status": "refused"}:
            # A crash before the guest saw its input leaves a terminal refusal
            # on outcome lookup. Only proven absence allows a fresh notice.
            with host._lock(seconds=1):
                previous = host.db.execute("""SELECT guest FROM notifications WHERE request=? AND
                                              activation=? AND digest=? AND status='refused'""",
                                           (row["notice"], host.generation, digest(value.encode()))).fetchone()
                require(previous, "inspect_commit_notice")
                # Outcome uses the same exclusive state lock as Host.notify.
                with host._worker() as worker:
                    outcome = worker.invoke(host, "outcome", {"request": previous[0]})
                require(outcome == {"status": "absent"}, "inspect_commit_notice")
                with host.db:
                    host.db.execute("BEGIN IMMEDIATE")
                    operator(host)
                    notice = secrets.token_hex(16)
                    updated = host.db.execute("""UPDATE whitewh_commits SET notice=?
                                                WHERE work=? AND notice=? AND applied=0""",
                                              (notice, row["work"], row["notice"]))
                    require(updated.rowcount == 1, "changed_commit_notice")
            status = host.notify(notice, value)
        require(status == {"status": "applied"}, "inspect_commit_notice")
        with host.db:
            host.db.execute("UPDATE whitewh_commits SET applied=1 WHERE work=?", (row["work"],))


def prepare(host, row, machine, slot):
    """Called under both operator locks, before registering the native result ticket."""
    require(not host.db.execute("SELECT 1 FROM whitewh_switch WHERE confirmed IS NULL LIMIT 1").fetchone(),
            "inspect_unconfirmed_switch")
    grant = policy(host)
    seat = str(list(host.targets).index(row["target"]) + 1)
    if seat not in grant["slots"]:
        # A new author must not silently downgrade an earlier Work assignment.
        # Check reservations too, including a refusal before switching Git.
        match = re.fullmatch(r"work-([1-9][0-9]?)-[0-9]+(?:-resume)?", row["id"])
        if grant.get("pinReviews") and match:
            ordered = list(host.targets)
            pinned = {ordered[int(i) - 1] for i in grant["slots"]}
            marks = ",".join("?" for _ in pinned)
            prior = host.db.execute(f"""SELECT 1 FROM effects WHERE id GLOB ? AND op='send'
                                        AND target IN ({marks}) LIMIT 1""", (f"work-{match[1]}-*", *pinned))
            if prior.fetchone():
                host._refuse_request(row, problem="branch_pin_required")
                return False
        return True
    task = _work(host, row, seat, review_base=grant["head"] if grant.get("pinReviews") else None)
    if task is False:
        return False
    if task is None:
        return True
    area = grant["slots"][seat]
    require(slot["folder"] == area["folder"] and slot["expected_directory"] == area["pin"]["directory"],
            "changed_checkout")
    if not _idle(host, row, machine, slot):
        return False

    folder = Path(area["folder"])
    branch = f"{area['home']}-task-{task}"
    kwargs = dict(options(grant, area), target=branch, pin=area["pin"])
    try:
        ready = branch_git.check_ready(folder, **kwargs)
    except ReviewError as error:
        raise control.Refused("branch_checkout_not_ready") from error
    prior = host.db.execute("SELECT effect,branch,head FROM whitewh_switch WHERE seat=? ORDER BY seq DESC LIMIT 1",
                            (seat,)).fetchone()
    require(ready["current"] == (prior["branch"] if prior else area["home"]), "unexpected_branch")
    if ready["current"] == branch:
        # A busy owner or interruption after Git can leave this exact send
        # reserved. Its *first* dispatch still requires the approved landing.
        # Later verification and correction attempts may see the author's edits.
        if prior["effect"] == row["id"]:
            try:
                branch_git.verify_landing(folder, **kwargs, head=prior["head"])
            except ReviewError as error:
                raise control.Refused("changed_landing") from error
        return True
    old = host.db.execute("SELECT previous_head FROM whitewh_switch WHERE previous=? ORDER BY seq DESC LIMIT 1",
                          (branch,)).fetchone()
    require(ready["destination"] == (old[0] if old else None), "changed_task_branch")
    expected = ready["destination"] or grant["head"]
    with host.db:
        host.db.execute("BEGIN IMMEDIATE")
        require(policy(host) == grant, "changed_policy")
        host.db.execute("""INSERT INTO whitewh_switch(effect,seat,task,previous,previous_head,branch,head,stamp)
                           VALUES(?,?,?,?,?,?,?,?)""",
                        (row["id"], seat, task, ready["current"], ready["head"], branch, expected, int(time.time())))
    # Admission is durable. Keep the directory lease, but leave the writer
    # free for revoke to fence the pending send while Git is running.
    try:
        require(policy(host) == grant, "changed_policy")
        result = branch_git.switch(folder, **kwargs, expected=ready)
        require(result == dict(branch=branch, head=expected), "wrong_landing")
        with host.db:
            host.db.execute("UPDATE whitewh_switch SET confirmed=? WHERE effect=?", (int(time.time()), row["id"]))
    except Exception as error:
        raise control.Refused("inspect_unconfirmed_switch") from error
    require(policy(host) == grant, "changed_policy")
    return True


def main(argv=None):
    try:
        print(encode(execute(parse(argv))).decode("ascii"))
        return 0
    except Exception as error:
        code = str(error) if isinstance(error, (control.Refused, ReviewError)) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
