"""Follow one team and measure one named attempt with a reviewed local recipe."""

from contextlib import closing
from dataclasses import replace
import json
import os
from pathlib import Path
import sqlite3
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import runner
    import selection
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
        cmd.add_argument("--pool")
        cmd.add_argument("--slots", type=int, default=1)
        cmd.add_argument("--wait", type=int, default=0)
        if name == "watch":
            cmd.add_argument("--scope", required=True)
    return parser.parse_args(argv)


def attempt(host, args):
    """Pin the approved task until the gate, allowing only execution progress."""
    with host._lock(seconds=1):
        require(host.active(host.generation) and not host.unsettled()
                and not control.session_update.pending(host), "inactive")
        path = host.state_dir / "checkpoint"
        require(not path.is_symlink() and path.is_file()
                and path.with_name("checkpoint.initialized").is_file(), "missing_plan")
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            db.execute("PRAGMA trusted_schema=OFF")
            db.execute("BEGIN")
            row = db.execute("SELECT data FROM task WHERE number=?", (args.task,)).fetchone()
            require(row, "missing_task")
            task = json.loads(row[0])
            team = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
        stages = team["catalog"][task["pipeline"]]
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
        for key in ("state", "index", "run"):
            task.pop(key, None)
        return dict(task=task, stages=stages), gate


def review(args):
    """No session calls, edits to a checkout, reservations or project commands."""
    root = control.canonical(args.operator)
    status = control.execute(control.parse(["status", "--operator", str(root)]))
    require(status["status"] == "active" and time.time() < args.until <= status["expires"],
            "invalid_deadline")
    with closing(control.session_host.Host(root, cli="/usr/bin/false")) as host:
        require(status["generation"] == host.generation, "changed_installation")
        target, gate = attempt(host, args)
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
    if args.path:
        candidates = selection._candidates(entries, selection._validate(args.path))
        # Fail before any dispatch if the policy allows a file with no test.
        runner._suites(replace(job, files=tuple(candidates)), recipe)
    else:
        runner._suites(job, recipe)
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
    return dict(scope=scope, scopeSha256=runner._digest(scope)), job, gate


def watch(args, generation, end):
    remaining = int(min(end - time.monotonic(), args.until - time.time()))
    if remaining < 1:
        return {"stop": "deadline"}
    return control.execute(control.parse([
        "watch", "--operator", args.operator, "--generation", generation,
        "--seconds", str(remaining), "--until-done"]))


def execute(args):
    plan, job, _ = review(args)
    if args.action == "plan":
        return plan
    require(plan["scopeSha256"] == args.scope, "different_proposal")
    scope = plan["scope"]
    end = time.monotonic() + args.until - time.time()
    report = watch(args, scope["generation"], end)
    if (report.get("stop"), report.get("gate"), report.get("build_task"),
            report.get("build_attempt")) != ("gate", "build", args.task, args.attempt):
        return dict(session=report, measured=False)

    # Recompute after the worker finishes. Only the approved files may vary.
    current, _, gate = review(args)
    require(current == plan and gate is not None, "changed_plan")
    files = selection.select(job.repo, job.head, args.path) if args.path else []
    job = replace(job, files=tuple(files), ticket=gate["ticket"])
    with closing(control.session_host.Host(Path(args.operator), cli="/usr/bin/false")) as host:
        proposal = runner.plan(host, job)
        actual = proposal["scope"]
        require(all(actual[k] == value for k, value in gate.items())
                and all(scope[k] == actual[k] for k in ("generation", "source", "admin", "recipeFile",
                                                        "recipeSha256", "base", "full"))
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

        result = runner.run(host, job, proposal["scopeSha256"], authorize=recheck)
    summary = dict(task=args.task, attempt=args.attempt, status=result["status"],
                   selected=len(files), suites=len(actual["steps"]) - 1,
                   evidenceSha256=result.get("evidenceSha256"))
    if result["status"] != "applied":
        return dict(session=report, measured=True, build=summary)
    summary["verdict"] = result["receipt"]["verdict"]
    if summary["verdict"] == "pass":
        report = watch(args, scope["generation"], end)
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
