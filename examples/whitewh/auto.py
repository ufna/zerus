"""Follow one team and measure one named attempt with a reviewed local recipe."""

from contextlib import closing
from dataclasses import replace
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
    import runner
    import selection
    import whitewh
    from control import require
finally:
    sys.path.pop(0)


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "watch"):
        cmd = actions.add_parser(name, allow_abbrev=False)
        for key in ("operator", "recipe", "repo", "head", "build-file"):
            cmd.add_argument("--" + key, required=True)
        for key in ("task", "attempt", "until"):
            cmd.add_argument("--" + key, required=True, type=int)
        mode = cmd.add_mutually_exclusive_group(required=True)
        mode.add_argument("--full", action="store_true")
        mode.add_argument("--base")
        cmd.add_argument("--path", action="append", default=[])
        cmd.add_argument("--prior", action="append", default=[],
                         help="Tracked file with unrelated edits already present. Share its name with the team.")
        cmd.add_argument("--pool")
        cmd.add_argument("--slots", type=int, default=1)
        cmd.add_argument("--wait", type=int, default=0)
        if name == "watch":
            cmd.add_argument("--scope", required=True)
    return parser.parse_args(argv)


def fixed_checkout(host, args):
    """An approved baseline must not change branches between review and dispatch."""
    if host._has("whitewh_branches"):
        policy = json.loads(host.db.execute("SELECT policy FROM whitewh_branches").fetchone()[0])
        require(all(p["folder"] != args.repo for p in policy["slots"].values()),
                "shared_baseline_requires_fixed_branch")


def attempt(host, args):
    """Pin the approved task until the gate, allowing only execution progress."""
    with host._lock(seconds=1):
        active = host.active(host.generation)
        require(active and not host.unsettled()
                and not control.session_update.pending(host), "inactive")
        program = host.db.execute("SELECT program FROM installation").fetchone()[0]
        require(control.digest(program) == active["digest"] and control.recognized(program), "wrong_program")
        path = host.state_dir / "checkpoint"
        require(not path.is_symlink() and path.is_file()
                and path.with_name("checkpoint.initialized").is_file(), "missing_plan")
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            db.execute("PRAGMA trusted_schema=OFF")
            db.execute("BEGIN")
            row = db.execute("SELECT data FROM task WHERE number=?", (args.task,)).fetchone()
            require(row, "missing_task")
            task = json.loads(row[0])
            team = runner.source.checked_team(db, program)
        stages = whitewh.pipeline_stages(team, task)
        if task["pipeline"] == whitewh.FREE_BUILD:
            require(not args.prior, "phase_build_has_no_writer")
        require(task["n"] == args.task and task["ordinal"] == args.attempt
                and task["state"] in ("queued", "running", "starting", "gate")
                and team["phases"][task["phase"] - 1]["released"]
                and not team["paused"] and not team["error"], "inactive_attempt")
        require(stages.count("build") == 1 and task["index"] <= 1 + stages.index("build"),
                "no_pending_build")
        require("land" not in stages or args.full, "full_run_required")
        gate = team["gate"]
        if gate:
            require((gate["kind"], gate["task"], gate["ordinal"]) == ("build", args.task, args.attempt),
                    "other_gate")
            gate = runner.source.gate(host, gate["ticket"], measured=True)
        if task.pop("renew_baseline", False):
            require(args.prior, "new_baseline_required")
        attached = task.pop("baseline", None)
        if attached:
            require(args.prior and (args.action == "plan" or attached == context(args, args.scope)),
                    "different_baseline")
        elif args.prior:
            require(task["state"] == "queued" and not task["index"]
                    and not {"may_wait", "continuation"}.intersection(task), "work_already_started")
        if args.prior:
            fixed_checkout(host, args)
            slots = list(host.targets.values())
            root = control.canonical(args.repo)
            pin = root.stat()
            for kind in ("work", *stages):
                number = whitewh.executor(task, kind, len(slots))
                if number:
                    entry = slots[number - 1]
                    slot = entry["slots"][0]
                    require(not entry.get("alias") and slot["folder"] == str(root)
                            and slot["expected_directory"] == [pin.st_dev, pin.st_ino], "different_checkout")
        before_work = task["index"] == 0 and task["state"] in ("queued", "starting")
        for key in ("state", "index", "run"):
            task.pop(key, None)
        return dict(task=task, stages=stages), gate, attached, before_work, host.message_limits(program)


def context(args, digest):
    return dict(attempt=args.attempt, scope=digest, outputs=",".join(args.path), prior=",".join(sorted(args.prior)))


def attach(args, generation=None):
    """Only settle a lost reply on recovery. A new notification requires fresh review."""
    data = context(args, args.scope)
    require(re.fullmatch("[0-9a-f]{64}", args.scope), "invalid_scope")
    key = runner._digest(["baseline", args.scope])[:32]
    value = f"baseline {args.task} {args.attempt} {args.scope} {data['outputs']} {data['prior']}"
    with closing(control.session_host.Host(control.canonical(args.operator), cli="/usr/bin/false")) as host:
        if generation is not None:
            require(host.generation == generation, "changed_installation")
        elif not host._has("notifications") or not host.db.execute(
                "SELECT 1 FROM notifications WHERE activation=? AND request=? AND status='unknown'",
                (host.generation, key)).fetchone():
            return
        # Serialize first attachment against branch policy approval. Once a
        # notification is recorded, enabling a new policy is no longer allowed.
        with control.coordinator(host.root / "operator.db"):
            fixed_checkout(host, args)
            require(host.notify(key, value) == {"status": "applied"}, "baseline_not_applied")


def inspect_files(args, *, clean):
    prior = selection.review(args.repo, args.head, args.prior)
    require(prior["files"] == sorted(args.prior), "expected_prior_edits")
    if clean:
        actual = selection.review(args.repo, args.head, args.prior + args.path)
        require(actual["files"] == prior["files"] and
                actual["scope"]["changes"] == prior["scope"]["changes"], "dirty_output")
    return prior["scope"]


def review(args):
    """No session calls, edits to a checkout, reservations or project commands."""
    root = control.canonical(args.operator)
    status = control.execute(control.parse(["status", "--operator", str(root)]))
    require(status["status"] == "active" and time.time() < args.until <= status["expires"],
            "invalid_deadline")
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        require(status["generation"] == host.generation, "changed_installation")
        target, gate, attached, before_work, (message_bytes, result_bytes) = attempt(host, args)
    ticket_file = control.canonical(args.build_file, new=True)
    require(ticket_file.parent == root.parent, "need_private_build_gate")
    control.outside_checkout(ticket_file)
    require(not args.path or not args.full, "overlay_requires_affected")
    job = runner.Job("", control.canonical(args.repo), args.head, control.canonical(args.recipe),
                     full=args.full, base=args.base, fresh=True,
                     pool=control.canonical(args.pool) if args.pool else None,
                     slots=args.slots, wait=args.wait)
    recipe, sha, file_id = runner._recipe(job, root)
    platform = runner.sandbox.toolchain([recipe["build"], *recipe["suites"]])
    require(not platform["missing"], "missing_tools")
    admin = runner.workspace._checkout(job.repo)
    source, entries = runner.source.manifest(job.repo, job.head)
    runner.workspace._paths(entries)
    if "units" in recipe["build"]:
        require(not args.path, "local_committed_units_only")
        runner.compile_units.identifiers(recipe["build"], entries)
    if args.path:
        candidates = selection._candidates(entries, selection._validate(args.path))
        # Fail before any dispatch if the policy allows a file with no test.
        suites, _ = runner._suites(replace(job, files=tuple(candidates)), recipe)
    else:
        suites, _ = runner._suites(job, recipe)
    with runner._reader(root) as db:
        held, _ = runner._suite_state(db, dict(source=source, steps=[recipe["build"], *suites]))
        require(not held, "suite_quarantined")
    resources = None
    if job.pool:
        resources = runner.pool_info(job.pool, count=job.slots, wait=job.wait)
    else:
        require(job.slots == 1 and job.wait == 0, "missing_pool")
    scope = dict(api=1, operator=args.operator, generation=status["generation"], until=args.until,
                 sessionScope=status["scopeSha256"], **target, repo=args.repo, source=source, admin=admin,
                 base=job.base, full=job.full, workingPaths=args.path, recipe=args.recipe,
                 recipeSha256=sha, recipeFile=file_id, platformSha256=runner._digest(platform),
                 pool=args.pool, resource=resources, buildFile=str(ticket_file))
    if args.path and recipe.get("cacheWorkingFiles"):
        require(target["task"]["pipeline"] != whitewh.FREE_BUILD, "need_fresh_phase_build")
        scope["cacheWorkingFiles"] = True
        scope["buildCacheSeconds"] = recipe["buildCacheSeconds"]
    if args.prior:
        names = args.path + args.prior
        require(args.path and len(names) <= 16 and len(set(names)) == len(names)
                and all(re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]*", part)
                        for name in names for part in name.split("/")), "invalid_baseline_paths")
        # Inspect only named files. The first dispatch requires clean output
        # paths. Later measurements allow only those paths to vary.
        scope["baseline"] = inspect_files(args, clean=before_work)
        scoped = dict(target["task"], baseline=context(args, ""))
        for kind in ("work", *target["stages"]):
            if kind not in whitewh.GATES:
                try:
                    whitewh.prompt(scoped, kind, max_bytes=message_bytes, result_text_bytes=result_bytes)
                except whitewh.Invalid:
                    raise control.Refused("baseline_message_too_long") from None
    digest = runner._digest(scope)
    require(not attached or attached == context(args, digest), "changed_baseline")
    return dict(scope=scope, scopeSha256=digest), job, gate


def watch(args, scope, end):
    remaining = int(min(end - time.monotonic(), args.until - time.time()))
    if remaining < 1:
        return {"stop": "deadline"}
    def check(host):
        # Inspect files off the operator lease, only for this attempt's new sends.
        for kind in ("work", *scope["stages"]):
            key = f"{kind}-{args.task}-{args.attempt}"
            if host.db.execute("SELECT 1 FROM effects WHERE id=? AND op='send' AND state='reserved'",
                               (key,)).fetchone():
                require(inspect_files(args, clean=kind == "work") == scope["baseline"], "changed_baseline")
                break

    return control.execute(control.parse([
        "watch", "--operator", args.operator, "--generation", scope["generation"],
        "--seconds", str(remaining), "--until-done"]), before_pump=check if args.prior else None)


def execute(args):
    if args.action == "watch" and args.prior:
        attach(args)
    plan, job, _ = review(args)
    if args.action == "plan":
        return plan
    require(plan["scopeSha256"] == args.scope, "different_proposal")
    scope = plan["scope"]
    end = time.monotonic() + args.until - time.time()
    if args.prior:
        attach(args, scope["generation"])
        require(review(args)[0] == plan, "changed_plan")
    report = watch(args, scope, end)
    if (report.get("stop"), report.get("gate"), report.get("build_task"),
            report.get("build_attempt")) != ("gate", "build", args.task, args.attempt):
        return dict(session=report, measured=False)

    # Recompute after the worker finishes. Only the approved files may vary.
    current, _, gate = review(args)
    require(current == plan and gate is not None, "changed_plan")
    files = selection.select(job.repo, job.head, args.path) if args.path else []
    # Only the reviewed working-file policy permits automatic reuse. Runs
    # without --path always get a fresh measurement.
    shared = bool(files) and scope.get("cacheWorkingFiles") is True
    job = replace(job, files=tuple(files), ticket=gate["ticket"], fresh=not shared)
    with closing(control.session_host.Host(Path(args.operator), cli="/usr/bin/false")) as host:
        proposal = runner.plan(host, job)
        actual = proposal["scope"]
        require(all(actual[k] == value for k, value in gate.items())
                and all(scope[k] == actual[k] for k in ("generation", "source", "admin", "recipeFile",
                                                        "recipeSha256", "base", "full"))
                and actual.get("cacheWorkingFiles", False) is shared
                and actual.get("resource") == scope["resource"], "changed_inputs")

        def recheck():
            # The pool can wait for minutes. Recheck all allowed changes and
            # the entire approved toolchain immediately before admission.
            if args.path:
                require(files == selection.select(job.repo, job.head, args.path), "changed_selection")
            current, _, active = review(args)
            require(current == plan and active == gate, "changed_plan")
            # A lost notification reply can leave the task beyond Build while
            # the operator still needs the original ticket to query the outcome.
            control.save_build(host, args.build_file, gate["ticket"])
            directory = os.open(host.root.parent, os.O_DIRECTORY | os.O_NOFOLLOW)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
            require(time.monotonic() < end and time.time() < args.until, "deadline")

        result = runner.run(host, job, proposal["scopeSha256"], authorize=recheck, deadline=(args.until, end))
    summary = dict(task=args.task, attempt=args.attempt, status=result["status"],
                   selected=len(files), suites=len(actual["steps"]) - 1,
                   evidenceSha256=result.get("evidenceSha256"))
    if shared:
        summary["buildReused"] = actual["buildReuse"] is not None
    if result["status"] != "applied":
        return dict(session=report, measured=True, build=summary)
    summary["verdict"] = result["receipt"]["verdict"]
    if summary["verdict"] == "pass":
        report = watch(args, scope, end)
    else:
        report = {"stop": "build_failed"}
    return dict(session=report, measured=True, build=summary)


def main(argv=None):
    try:
        require(sys.platform == "linux", "linux_required")
        print(control.encode(execute(parse(argv))).decode("ascii"))
        return 0
    except Exception as error:
        # Owner, project, checkpoint and CLI errors may contain private data.
        code = str(error) if isinstance(error, control.Refused) else "check_operator_and_inputs"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
