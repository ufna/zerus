"""Spend one desktop review on a short list of exact WhiteWh Build attempts."""

from dataclasses import replace
import time

import auto
import runner
from control import recognized, require

WINDOW = 30 * 60


def _wait():
    # The desktop owns the scheduler. Never drive a tick or retain its lease.
    time.sleep(2)


def _assignments(host, args, pairs, binding):
    team, tasks, _ = auto.snapshot(host, pairs, desktop_key=args.desktop_key)
    require(team.get("local_tools") == binding, "attach_to_this_team_first")
    require(not team["paused"], "paused")
    # An approval must never predate Work on one of its listed attempts.
    require(all(t["index"] >= 1 for t in tasks.values()), "work_pending")
    items = [auto.policy_assignment(team, tasks[n], n, ordinal) for n, ordinal in sorted(pairs.items())]
    return team, items


def _proposal(host, job):
    reviewed, gate, inputs, _, _ = runner._prepare(host, job)
    scope = reviewed["scope"]
    require(not scope["reuse"] and not scope["buildReuse"] and not any(scope.get("objectReuse", [])),
            "changed_inputs")
    return reviewed, gate, inputs


def prepare(host, args, summary, ticket, binding):
    pairs = auto.parse_pairs(args.pairs.split(" "))
    require(2 <= len(pairs) <= 4, "invalid_policy_size")
    require(pairs.get(summary["task"]) == summary["attempt"], "unapproved_gate")
    with host._lock(seconds=1):
        program, = host.db.execute("SELECT program FROM installation").fetchone()
        # Older schedulers cannot prove a pause followed by an immediate resume.
        require(recognized(program, desktop_key=args.desktop_key), "series_unavailable")
        team, items = _assignments(host, args, pairs, binding)
    job = runner.Job(ticket, args.repo, summary["commit"], args.recipe, full=True, fresh=True)
    reviewed, first, inputs = _proposal(host, job)
    require(first["task"] == summary["task"] and first["attempt"] == summary["attempt"], "changed_gate")
    cost = sum(s["seconds"] for s in inputs["steps"])
    require(cost * len(pairs) <= WINDOW, "recipe_too_long")
    scope = dict(first=first, firstBuildSha256=reviewed["scopeSha256"], inputs=inputs, attempts=items,
                 pause=team.get("last_pause"), binding=binding, seconds=WINDOW)
    pin = runner._digest(scope)
    proposal = dict(scope=scope, scopeSha256=pin)
    return (dict(summary, actionSha256=pin), proposal,
            lambda: _run(host, args, job, scope))


def _next(host, args, remaining, scope):
    """Caller owns the lease. Validate every unspent assignment, even between gates."""
    pairs = {item["task"]: item["attempt"] for item in remaining}
    team, items = _assignments(host, args, pairs, scope["binding"])
    require(team.get("last_pause") == scope["pause"], "paused")
    require(items == remaining, "changed_attempt")
    current = team["gate"]
    if not current:
        return None
    require(current["kind"] == "build" and pairs.get(current["task"]) == current["ordinal"],
            "unapproved_gate")
    return runner.source.gate(host, current["ticket"], measured=True)


def _run(host, args, template, scope):
    until = min(host.expires, int(time.time()) + WINDOW)
    end = min(host._until, time.monotonic() + WINDOW)
    remaining = scope["attempts"].copy()
    total = len(remaining)
    passed = 0
    advice = "Use Check status for each task and attempt."
    while remaining:
        reserving = False

        def admit():
            # The runner holds BEGIN IMMEDIATE and the operator lease. The
            # attempt and native approval reference survive exactly together.
            nonlocal reserving
            require(_next(host, args, remaining, scope) == gate, "changed_gate")
            host.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_series(
                generation TEXT, task INTEGER, attempt INTEGER, ticket TEXT UNIQUE NOT NULL,
                review TEXT NOT NULL, until INTEGER NOT NULL, PRIMARY KEY(generation,task,attempt))""")
            host.db.execute("INSERT INTO whitewh_series VALUES(?,?,?,?,?,?)",
                            (host.generation, gate["task"], gate["attempt"], job.ticket, args.expect, until))
            reserving = True

        try:
            require(time.time() < until and time.monotonic() < end, "deadline")
            with host._lock(seconds=1):
                gate = _next(host, args, remaining, scope)
            if not passed:
                require(gate == scope["first"], "changed_gate")
            if gate is None:
                _wait()
                continue
            job = replace(template, ticket=gate["ticket"])
            reviewed, confirmed, inputs = _proposal(host, job)
            require(confirmed == gate and inputs == scope["inputs"], "changed_inputs")
            require(passed or reviewed["scopeSha256"] == scope["firstBuildSha256"], "changed_proposal")
            result = runner.run(host, job, reviewed["scopeSha256"], deadline=(until, end), on_reserve=admit)
        except Exception as error:
            if reserving and not isinstance(error, runner.AdmissionExpired):
                raise
            reasons = {
                "deadline": "The approval window ended.",
                "paused": "The team was paused.",
                "changed_inputs": "Build inputs changed.",
                "changed_attempt": "An assignment changed.",
                "work_pending": "A selected task needs more work.",
                "unapproved_gate": "Another stage needs review.",
                "suite_quarantined": "A suite needs a separate recheck.",
                "inactive_attempt": "A selected attempt is no longer active.",
                "inactive": "The team is no longer active.",
                "stale": "Check the installation and its access.",
            }
            reason = reasons.get(str(error), "Check the team, commit and recipe.")
            return dict(status="done" if passed else "refused",
                        message=f"Build series stopped. {passed} of {total} passed. {reason} {advice}")
        if result["status"] != "applied":
            return dict(status="unknown", message=f"Build series interrupted after {passed} passed. {advice}")
        if result["receipt"]["verdict"] != "pass":
            return dict(status="done", message=f"Build series stopped. {passed} of {total} passed. "
                        f"Task #{gate['task']} did not pass. {advice}")
        passed += 1
        remaining = [item for item in remaining if item["task"] != gate["task"]]
    return dict(status="done", message=f"Build series complete. {passed} of {total} passed. {advice}")
