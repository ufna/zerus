"""One reviewed desktop action on an existing WhiteWh installation."""

import argparse
import json
import os
from pathlib import Path
import re
import sys
import time

# The exported entry point lives beside the manifest. The source copy
# lives beside console_gate. Neither uses the launcher's working directory.
HERE = Path(__file__).resolve().parent
MODULES = HERE / "examples/whitewh"
sys.path.insert(0, str(MODULES if MODULES.is_dir() else HERE))
try:
    import auto
    import console_gate
    import tools
    from console_gate import control, runner, source
    from control import require
finally:
    sys.path.pop(0)


def _path(value):
    require(type(value) is str and len(value.encode()) <= 4096, "invalid_path")
    return control.canonical(value)


def _arguments(request):
    require(type(request) is dict and set(request) == {
        "version", "registry", "provider", "generation", "digest", "operation", "values", "expect"}
        and type(request["version"]) is int and request["version"] == 1
        and type(request["generation"]) is str and re.fullmatch("[0-9a-f]{32}", request["generation"])
        and runner._hex(request["digest"]) and (request["expect"] is None or runner._hex(request["expect"])),
        "invalid_request")
    provider = request["provider"]
    key = None
    if provider != source.DEFAULT_PACKAGE:
        key = provider.removeprefix(source.DEFAULT_PACKAGE + "-")
        require(source.desktop_package(key) == provider, "wrong_kit_or_program")
    action, values = request["operation"], request["values"]
    descriptor = json.loads((HERE / "tool.json").read_bytes())
    spec = next(a for a in descriptor["actions"] if a["id"] == action)
    require(type(values) is dict and set(values) == {f["id"] for f in spec["fields"]}, "invalid_request")
    args = argparse.Namespace(action=action, registry=_path(request["registry"]), program=request["digest"],
                              desktop_key=key, expect=request["expect"], repo=None, head=None, recipe=None,
                              policy=None, branch=None, feature=None, base=None, recheck=False,
                              stage="land" if action == "cancel" else None,
                              task=None, attempt=None)
    for field in spec["fields"]:
        name, kind = field["id"], field["kind"]
        value = values[name]
        if kind == "toggle":
            require(type(value) is bool, "invalid_request")
        elif kind in ("file", "folder"):
            if value is None and field["optional"]:
                continue
            value = _path(value)
            require(value.is_dir() if kind == "folder" else value.is_file(), "invalid_path")
        else:
            require(type(value) is str and len(value) <= 240 and value.isprintable()
                    and value.strip() == value and (field["optional"] or value)
                    and (kind == "text" or value in field["choices"]), "invalid_request")
            if name in ("task", "attempt"):
                require(re.fullmatch("[1-9][0-9]?", value), "need_attempt")
                value = int(value)
            elif name in ("feature", "base") and not value:
                continue
            elif name == "pairs":
                pairs = value.split(" ")
                require(2 <= len(pairs) <= 4, "invalid_policy_size")
                auto.parse_pairs(pairs)
        setattr(args, name, value)
    return args


def _stage(summary):
    action = summary.get("stage", summary["action"])
    if action == "attach":
        return "Attach tools"
    if action == "recover-attach":
        return "Recover attachment"
    if summary["action"] == "series":
        return f"Run build series starting with task #{summary['task']}, attempt {summary['attempt']}"
    return f"{action.capitalize()} for task #{summary['task']}, attempt {summary['attempt']}"


def _build(rows, scope, summary=None):
    steps = scope["steps"]
    seconds = sum(s["seconds"] for s in steps)
    mode = "Full"
    if scope.get("base"):
        mode = "Affected suites only"
        rows["Base commit"] = scope["base"]
        rows["Changed paths"] = str(scope["changed"])
        rows["Skipped suites"] = ", ".join(summary["skipped"]) or "None"
    rows["Build"] = f"{mode}, fresh snapshot with {len(steps)-1} suites. Up to {seconds} seconds including retries."
    rows["Recipe SHA-256"] = scope["recipeSha256"]
    if scope.get("recheck"):
        rows["Release quarantine on pass"] = ", ".join(sorted(scope["quarantine"]))
    for index, step in enumerate(steps):
        if index and scope.get("base"):
            index = summary["positions"][index - 1]
        label = "Build step" if not index else f"Suite {index}"
        rows[label] = (f"{step['name']} / {step['tool']} / {step['seconds']} s / "
                       f"{step['memoryMiB']} MiB / retries {step['retries']}")


def _series(rows, args, summary, scope):
    inputs = scope["inputs"]
    attempts = scope["attempts"]
    pairs = [f"{item['task']}:{item['attempt']}" for item in attempts]
    require(sorted(pairs) == sorted(args.pairs.split(" "))
            and f"{summary['task']}:{summary['attempt']}" in pairs
            and scope["seconds"] == 1800 and inputs["source"]["head"] == summary["commit"]
            and inputs["full"] and inputs["fresh"] and not inputs.get("recheck"), "changed_proposal")
    # Keep one row per title. Four attempts and nine recipe steps fill the native review.
    rows["Approval expires"] = (
        f"30 minutes after the series starts or when access ends at {rows['Approval expires']}, "
        "whichever comes first. Pause stops new builds. An admitted build can finish.")
    for item in attempts:
        rows[f"Task #{item['task']}, attempt {item['attempt']}"] = item["title"]
    _build(rows, inputs)
    rows["Build"] = ("Confirm this commit contains the work for every listed attempt. "
                     "Each can run once on this exact commit and recipe without another prompt. "
                     "No Command or Land. " + rows["Build"] + " Limits apply per attempt.")


def _policy(rows, check):
    rows["Policy SHA-256"] = check["policySha256"]
    rows["Committed script"] = check["script"]
    rows["Limits"] = f"{check['seconds']} seconds / {check['memoryMiB']} MiB"
    rows["Exit decisions"] = ", ".join(f"{n} {v}" for n, v in sorted(check["exits"].items(), key=lambda p: int(p[0])))
    rows["Required stdout SHA-256"] = check["stdoutSha256"]


def _review(args, summary, proposal):
    """Project reviewed facts only. Raw scopes contain private gate and journal identifiers."""
    rows = {"Action": _stage(summary), "Team": summary.get("package", source.DEFAULT_PACKAGE),
            "Program SHA-256": summary["program"], "Installation": summary["installation"],
            "Approval expires": time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(summary["expires"]))}
    if args.action in ("attach", "recover-attach"):
        rows["Attachment attempt"] = str(summary["attachmentAttempt"])
        if args.action == "attach":
            rows["Effect"] = "Enable measured stages on this installation. Each action needs its own review."
        else:
            rows["Recorded outcome"] = "Unknown"
            rows["Effect"] = "Look up the original attachment without resending. A new request needs a separate review."
    if args.repo:
        rows["Git checkout"] = str(args.repo)
        rows["Commit"] = summary["commit"]
        if args.recipe:
            rows["Recipe"] = str(args.recipe)
        if args.policy:
            rows["Policy"] = str(args.policy)
    scope = proposal.get("scope", {})
    if args.action == "build":
        _build(rows, scope, summary)
    elif args.action == "series":
        _series(rows, args, summary, scope)
    elif args.action == "command":
        _policy(rows, scope["check"])
    elif args.action == "land":
        rows["Effect"] = "Update only the local branch. Nothing is pushed."
        if args.policy:
            _policy(rows, scope["landCheck"])
        else:
            rows["Pre-update check"] = "None"
    elif args.action in ("recover", "cancel"):
        rows["Recorded outcome"] = summary["outcome"]
        if args.action == "cancel":
            rows["Effect"] = "Return this candidate for correction. Git stays unchanged."
        elif args.stage != "land" and summary["outcome"] == "unknown":
            rows["Effect"] = "Look up the original notification without resending."
        else:
            rows["Effect"] = "Report the saved result without running project code or updating Git."
        if "source" in scope:
            rows["Evidence SHA-256"] = summary["evidenceSha256"]
            if args.stage == "command":
                rows["Decision"] = proposal["receipt"]["decision"]
                rows["Policy SHA-256"] = scope["check"]["policySha256"]
            else:
                rows["Verdict"] = summary["verdict"]
                if scope.get("base"):
                    rows["Base commit"] = scope["base"]
                    rows["Affected suites only"] = ", ".join(s["name"] for s in scope["steps"][1:])
                rows["Recipe SHA-256"] = scope["recipeSha256"]
                rows["Notification attempt"] = str(summary["notificationAttempt"] + int(summary["outcome"] == "refused"))
    if "source" in scope:
        rows["Repository ID"] = scope["source"]["repository"]
        rows["Commit"] = scope["source"]["head"]
    if "build" in scope:
        proof = scope["build"]
        rows["Repository ID"] = proof["repository"]
        rows["Commit"] = proof["head"]
        rows["Recipe SHA-256"] = proof["recipeSha256"]
        rows["Build evidence SHA-256"] = proof["evidenceSha256"]
        if "branch" in scope:
            rows["Local branch"] = scope["branch"]
            rows["Previous commit"] = scope["old"]
            if "mergeFrom" in scope:
                rows["Feature commit"] = scope["mergeFrom"]
                rows["Merge base"] = scope["merge"]["base"]
                rows["Measured tree"] = scope["merge"]["tree"]
    if "actionSha256" in summary:
        rows["Action SHA-256"] = summary["actionSha256"]
    result = [dict(label=k, value=v) for k, v in rows.items()]
    require(len(result) <= 24 and all(0 < len(s) <= n and s.isprintable() and s.strip() == s
            for row in result for s, n in ((row["label"], 80), (row["value"], 2048)))
            and len(json.dumps(result, ensure_ascii=False).encode()) <= 6000, "review_too_large")
    return result


def _status(summary, saved):
    stage, state = summary["stage"], summary["outcome"]
    parts = [_stage(summary), state]
    if stage == "build" and "verdict" in summary:
        parts += [summary["verdict"], summary["commit"], f"notification {summary['notificationAttempt']}"]
        if base := saved["scope"].get("base"):
            parts.append("affected suites since " + base)
        if summary.get("missingNotification"):
            parts.append("Missing notification record. Do not retry.")
    if stage == "command" and "receipt" in saved:
        parts += [saved["receipt"]["decision"], saved["scope"]["source"]["head"]]
    if stage == "land":
        if summary.get("branch"):
            parts += [summary["branch"], summary["head"]]
        if state == "unknown":
            parts.append("Inspect Git history. Do not repeat this update.")
    if summary.get("evidenceSha256"):
        parts.append("evidence " + summary["evidenceSha256"])
    if stage != "land" and state == "unknown":
        parts.append("Use Recover result to look up this notification.")
    if state == "unconfirmed" and "receipt" not in saved:
        parts.append("Reserved without a saved measurement. Do not repeat this attempt.")
    return dict(status="unknown" if state == "unknown" else "done", message=" / ".join(parts))


def _outcome(summary, result):
    stage, state = _stage(summary), result["status"]
    if summary["action"] == "series":
        require(set(result) == {"status", "message"} and state in ("done", "refused", "unknown")
                and type(result["message"]) is str and 0 < len(result["message"]) <= 480
                and result["message"].strip() == result["message"] and result["message"].isprintable(), "invalid_reply")
        return result
    if state == "applied":
        if summary["action"] in ("attach", "recover-attach"):
            return dict(status="done", message="Tools attached to this team. Each action needs its own review.")
        receipt = result.get("receipt", {})
        decision = result.get("decision") or receipt.get("verdict") or receipt["decision"]
        if summary.get("base") and summary.get("full") is False:
            stage += " (affected suites only)"
        return dict(status="done", message=f"{stage} / {decision}. Result recorded by the team.")
    if state == "held":
        return dict(status="done", message=f"{stage} held by the check. The local branch was not updated.")
    if state in ("refused", "stale"):
        if summary["action"] == "recover-attach" and state == "refused":
            return dict(status="refused", message="The original attachment did not take effect. "
                        "Review Attach tools separately to enable measured stages.")
        if "decision" in result:
            stage += " / " + result["decision"]
        return dict(status="refused", message=f"{stage} / notification {state}. Inspect the original outcome.")
    return _unknown(summary)


def _unknown(summary):
    if summary["action"] == "series":
        return dict(status="unknown", message="The build series could not be confirmed. "
                    "Use Check status for each listed task and attempt. Do not repeat an uncertain build.")
    if summary["action"] in ("attach", "recover-attach"):
        return dict(status="unknown", message="Attachment could not be confirmed. "
                    "Use Recover attachment to look up the original request.")
    return dict(status="unknown", message=f"{_stage(summary)} could not be confirmed. "
                "Check the original outcome before continuing. Never repeat an uncertain Git update.")


def _missing_tools(args, request, error):
    """The failed preview released its lease. Discard stale findings before display."""
    with console_gate.session_desktop.local_tool(args.registry, request["provider"], args.program,
                                                  generation=request["generation"]) as host:
        with host._lock(seconds=1):
            host._require()
            pending, _ = console_gate._pending(host)
            require(pending["kind"] == "build", "different_gate")
            ticket = pending["ticket"]
            gate = source.gate(host, ticket, measured=True)
            task, attempt = gate["task"], gate["attempt"]
            require(type(task) is int and 1 <= task <= 64 and type(attempt) is int and 1 <= attempt <= 10
                    and runner._digest(gate) == error.gate_digest, "changed_attempt")
            require(console_gate._unused(host, "build", ticket), "already_reserved")
            spec, digest, identity = runner._recipe(args, host.root)
            require((digest, identity) == error.recipe, "changed_proposal")
            require(source.repository(args.repo)[1] == error.source["repository"]
                    and source.identity_of(args.repo, args.repo.stat()) == error.source["checkout"]
                    and source.git(args.repo, "rev-parse", "--verify", "HEAD").strip() == error.source["head"].encode(),
                    "changed_head")
    advice = tools.missing_advice(spec, error.names, selected=error.suites)
    return dict(status="refused", message=(
        f"Build for task #{task}, attempt {attempt}. {advice} "
        "Choose Review action again to recheck."))


def handle(request):
    args = _arguments(request)
    applying = None
    try:
        with console_gate.installed_proposal(args, generation=request["generation"]) as (host, plan):
            summary, proposal, execute = plan
            if args.action == "status":
                return _status(summary, proposal)
            rows = _review(args, summary, proposal)
            digest = runner._digest([dict(request, expect=None), summary, rows])
            if args.expect is None:
                review = dict(status="review", scopeSha256=digest, review=rows)
                if args.action == "recover-attach":
                    # The pinned guest lookup can never admit a fresh input.
                    review["lookupOnly"] = True
                elif console_gate.unapplied(host, args.action, proposal):
                    review["unapplied"] = True
                return review
            require(args.expect == digest, "changed_proposal")
            applying = summary
            try:
                result = execute()
            except (Exception, KeyboardInterrupt) as error:
                if console_gate.unapplied(host, args.action, proposal):
                    if args.action == "series":
                        return _refusal(error, "The series did not start. Use Check status for each task and attempt.")
                    return _refusal(error, "The action failed before reservation. Check the inputs and review again.")
                return _unknown(summary)
            return _outcome(summary, result)
    except (Exception, KeyboardInterrupt) as error:
        # A failed reply or journal close can follow an irreversible action.
        if applying is None:
            if (sys.platform == "linux" and args.action == "build" and args.expect is None
                    and isinstance(error, runner.MissingTools)):
                return _missing_tools(args, request, error)
            raise
        return _unknown(applying)


MESSAGES = {
    "invalid_base": "Enter the full lowercase ID of an ancestor commit or leave the base blank for all suites.",
    "choose_full": "Choose a base with a nonempty, bounded change set or leave the base blank for all suites.",
    "unmapped_change_choose_full": "A changed path has no suite in this recipe. Leave the base blank to run all suites.",
    "base_requires_linux_build": "Affected suites require an individual Linux Build. Leave the base blank for this action.",
    "need_full_committed_run": "A local branch update requires a full Build. Leave the base blank to run all suites.",
    "recheck_needs_full_commit": "Quarantine rechecks require a full Build. Leave the base blank to run all suites.",
    "busy": "The team journal is busy. Wait for the current operation to finish, then review again.",
    "unsupported": "This kit cannot read the desktop registry. Connect a compatible kit version.",
    "sandbox_unavailable": "The local sandbox check failed. Verify the system tools and review the action again.",
    "changed_proposal": "The proposal changed. Review the current inputs and attempt.",
    "already_reserved": "This attempt is already reserved. Check status and inspect the original result.",
    "wrong_kit_or_program": "Select the matching WhiteWh Teams kit for this installation.",
    "stale": "The selected team is unavailable or has changed. Check the active installation.",
    "different_gate": "Open Workflow and check which stage is waiting for you.",
    "inactive_gate": "No active stage is waiting for this action.",
    "attach_to_this_team_first": "Attach tools to this installation before approving a measured stage.",
    "await_checkpoint": "Wait for the desktop to initialize this team, then review Attach tools again.",
    "already_attached": "Tools are already attached to this team.",
    "recover_attachment": "An attachment is unresolved. Use Recover attachment to look up its original request.",
    "no_attachment": "No interrupted attachment is waiting for recovery on this team.",
    "attachment_exhausted": "The attachment attempt limit has been reached. Inspect this team’s journal.",
    "unresolved_input": "An earlier input is unresolved. Inspect its outcome before attaching tools.",
    "changed_notification": "The original request could not be verified. Inspect the team journal before proceeding.",
    "need_attempt": "Enter a task number from 1 to 64 and an attempt number from 1 to 10.",
    "invalid_policy_size": "Enter 2–4 task and attempt pairs, including the current Build.",
    "invalid_pair": "Use distinct tasks from 1 to 64 and attempts from 1 to 10, separated as in 1:1 2:1.",
    "unsupported_policy_task": "Choose Build tasks without Command, Land or a baseline requirement.",
    "inactive_attempt": "Check that the team is active and each task belongs to a released phase.",
    "no_pending_build": "Choose tasks with one remaining Build each.",
    "wrong_stage": "A selected task is waiting at another stage. Check Workflow before continuing.",
    "changed_attempt": "A task or attempt changed. Check the current attempts in Workflow.",
    "work_pending": "Wait for Work to finish on every listed attempt. Check that the selected commit includes all changes.",
    "unapproved_gate": "Include the current Build task and attempt in the series.",
    "series_unavailable": "This team cannot run a build series right now. Check the current Build in Workflow.",
    "recipe_too_long": "The recipe takes too long for a series. Choose a shorter recipe or review one Build.",
    "no_attempt": "Check the task number, stage and attempt on this team.",
    "no_saved_result": "No recoverable result. Check status for the original attempt.",
    "missing_notification": "Missing notification record. Inspect the original attempt. Do not retry.",
    "no_landing_outcome": "Only a confirmed or cancelled Land result can be reported.",
    "not_cancellable": "This Land attempt cannot be cancelled. Check status before continuing.",
    "suite_quarantined": "A suite is quarantined. Fix the issue and review a recheck on a new Build attempt.",
    "nothing_quarantined": "No selected suite needs a quarantine recheck. Clear the recheck option.",
    "missing_head": "Use a full lowercase commit ID or leave it blank for HEAD.",
    "changed_head": "The selected commit must match the checkout HEAD. Review the current commit.",
    "invalid_ref": "Select an existing local branch with its full refs/heads/ name.",
    "branch_checked_out": "The target branch is checked out. Choose a separate local branch.",
    "different_commit": "The commit must match the measured Build.",
    "wrong_repository_or_tip": "Check the measured repository and the current tip of the local branch.",
    "need_rebased_candidate": "Build a direct child of the target tip. For a measured merge, enter the original feature commit ID.",
    "wrong_merge_parents": "The first parent must be the current target tip and the second the full feature commit ID.",
    "unverified_merge_tree": "The measured files differ from the combined changes. Review and build a new candidate.",
    "path_conflict": "Both branches changed the same path. Rebase the feature onto the target tip and build the resolved commit.",
    "not_direct_child": "Use one feature commit on the merge base. Squash the feature, then prepare and build a new candidate.",
    "need_divergent_tips": "Choose two divergent commits with one shared merge base.",
    "possible_rename": "The changes add and remove paths. Rebase the feature onto the target tip and build that commit.",
    "no_feature_change": "The feature contributes no new changes to this target. Check the branch and feature commit.",
    "invalid_recipe": "Check the version and steps in the selected build recipe.",
    "external_recipe_required": "Choose a build recipe outside the repository and team installation.",
    "invalid_land_policy": "Check the script, limits, output digest and exit map in the selected policy.",
    "private_directory": "Keep the policy in a private folder outside checkouts.",
    "private_file": "Choose a policy readable only by your account.",
    "macos_requires_uncached_full_build": "On macOS, choose a recipe without caches, units or asset packs.",
    "unsupported_macos_step": "On macOS, choose an isolated Python step or a single C source file.",
    "review_too_large": "The full review does not fit. Use the installed console to inspect this proposal.",
}


def _refusal(error, fallback):
    # Never disclose paths, tickets, stderr or arbitrary diagnostics.
    code = "busy" if isinstance(error, BlockingIOError) else str(error)
    return dict(status="refused", message=MESSAGES.get(code, fallback))


def response(raw):
    try:
        require(len(raw) <= 65536, "invalid_request")
        reply = handle(json.loads(raw.decode("utf-8"), object_pairs_hook=runner._unique))
        require("message" not in reply or (len(reply["message"]) <= 480 and reply["message"].isprintable()),
                "invalid_reply")
    except (Exception, KeyboardInterrupt) as error:
        return _refusal(error, "Unable to review this action. Check the team, stage and selected inputs.")
    return reply


if __name__ == "__main__":
    os.umask(0o077)
    print(json.dumps(response(sys.stdin.buffer.read(65537)), separators=(",", ":"), ensure_ascii=True))
