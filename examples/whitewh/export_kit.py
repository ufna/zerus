"""Export one reviewable source kit from a committed Zerus tree. No publication."""
from pathlib import Path
import argparse
import base64
import hashlib
import os
import posixpath
import re
import subprocess
import sys
import zipfile


ROOT = Path(__file__).resolve().parents[2]
FILES = [
    "LICENSE",
    "docs/provider-sessions.md",
    "docs/provider-sdk.md",
    "docs/whitewh-qualification.md",
    "examples/revision-desk/review_git.py",
    "examples/provider-build/provider_build.py",
    *("scripts/extensions/provider_lab/" + name for name in (
        "channel.py", "checkpoint.py", "desktop.py", "display_socket.py",
        "mac_worker.py", "protocol.py", "session_desktop.py", "session_events.py", "session_host.py",
        "session_renewal.py", "session_update.py", "session_views.py", "updates.md", "views.py",
    )),
    *("examples/whitewh/" + name for name in (
        "whitewh.py", "README.md", "designer.css", "designer.html",
        "flow_program.py", "flow_engine.py", "flow_provider.py", "flow-studio.html",
        "workflow.md", "test_flow_engine.py", "test_flow_provider.py", "test-flow-studio.mjs",
        "designer.js", "designer.md", "designer.py", "profile.js", "test_profile.py", "source_archive.py",
        "guidebook.html", "guidebook.css", "guidebook.js", "test_standby.py", "test_standby_policy.py",
        "test_plan_approval.py", "test_plan_document.py", "test_notices.py",
        "new-team.md", "new_team.html", "new_team.css", "new_team.js", "new_program.js",
        "new_planning.js", "new_changes.js", "test_planning.py", "test_changes.py",
        "lead.py", "planner.py", "planner.md", "test_lead.py", "test_planner_flow.py",
        "test_new_team.py", "test_plan_lineage.py", "test_new_program.py", "test_brief.py",
        "checks.css", "checks.js", "measurements.py", "test_measurements.py",
        "workspace.py", "workspace.md", "test_stream.py", "test_workspace.py", "test_parallel_gates.py",
        "stream_service.py", "stream-service.md", "test_stream_service.py",
        "free-build.md", "test_free_build.py",
        "test_designer.py", "test_source_archive.py", "test_whitewh.py",
        "compatibility.md", "configure.py", "import_fork.py", "test_import_fork.py",
        "roster.md", "test_roster.py", "test_operations.py",
        "models.md", "models.py", "test_model_policy.py", "test_models.py", "test_model_flow.py",
        "findings.md", "test_findings.py", "test_findings_flow.py",
        "test_questions.py", "test_questions_flow.py",
        "test_wrapup.py", "test_queue_tools.py", "test_quarantine_time.py",
        "intake.py", "test_intake.py", "operator.md",
        "runner.py", "runner_sandbox.py", "runner.md", "test_runner.py",
        "compile_units.py", "test_compile_units.py", "test_object_cache.py", "test_ccache.py",
        "standard-auto.md", "test_standard_auto.py", "test_member_status.py", "test_launch_plan.py",
        "quota.md", "test_quota.py", "predecessors.md", "test_predecessors.py", "test_installed_tools.py",
        "tools.py", "tools.md", "test_tools.py",
        "integration.py", "test_integration.py", "publication.md",
        "command_stage.py", "command-stage.md", "test_command_stage.py",
        "assets.py", "assets.md", "test_assets.py",
        "candidate.py", "candidate.md", "test_candidate.py",
        "continuity.py", "continuity.md", "test_continuity.py", "test_seed.py",
        "resume.py", "resume.md", "test_resume.py",
        "usage.py", "usage.md", "test_usage.py", "test_scheduling.py",
        "phone_status.py", "phone-status.md", "test_phone_status.py", "test_reminders.py",
        "landing_check.py", "test_landing_check.py",
        "sync.py", "sync_peer.py", "sync.md", "test_sync.py",
        "runner_macos.py", "test_runner_macos.py", "test_worker_selection.py",
        "control.py", "test_control.py", "control.md",
        "launcher.py", "launcher.md", "launch_team.py", "test_launch_team.py",
        "launch_gate.py", "test_launch_gate.py", "launch_runtime.py", "test_launch_runtime.py",
        "console.py", "console.md", "console_gate.py", "console_history.py", "test_tool.py",
        "test_console.py", "test_console_gate.py", "test_console_history.py",
        "recovery.py", "recovery.md", "test_recovery_flow.py", "test_reassign.py",
        "test_park.py", "conditions.py", "test_conditions.py", "conditions.md",
        "attention.py", "test_attention.py", "attention.md", "test_queue_plans.py", "test_queue_reports.py",
        "selection.py", "test_selection.py", "selection.md",
        "auto.py", "test_auto.py", "test_auto_policy.py", "auto.md", "series.py", "test_series.py",
        "guide.md", "test_guide.py",
        "offload.py", "test_offload.py", "offload.md",
        "link.py", "worker_link.py", "test_link_flow.py", "test_worker_link.py",
        "test_link.py", "link.md",
        "worker.py", "test_worker.py", "worker.md",
        "subteams.md", "test_subteam.py", "outputs.md", "test_outputs.py",
        "escalation.md", "test_escalation.py", "decisions.md", "decisions.py", "test_decisions.py",
        "checkouts.py", "test_checkouts.py", "checkouts.md",
        "branch_git.py", "branches.py", "branches.md", "test_branch_flow.py",
        "test_branch_git.py", "test_branch_policy.py", "budget.md", "test_budget.py",
        "test_commit_evidence.py", "test_commit_flow.py", "test_commit_build.py",
    )),
]
MODULE = "examples/whitewh/whitewh.py"


def git(*args):
    return subprocess.check_output(["git", "--no-replace-objects", "--no-lazy-fetch",
                                    "-C", ROOT, *args])


def wizard(data):
    """Assemble from one Git revision. No imports or execution from that tree."""
    def asset(name):
        return data["examples/whitewh/" + name]

    page = asset("new_team.html")
    js = b"\n".join(asset(name) for name in (
        "new_program.js", "new_planning.js", "new_changes.js", "new_team.js"))
    for key, value in ((b"/*NEW_TEAM_CSS*/", asset("new_team.css")),
                       (b"/*NEW_TEAM_JS*/", js),
                       (b"<!--GUIDEBOOK-->", asset("guidebook.html")),
                       (b"/*GUIDEBOOK_CSS*/", asset("guidebook.css")),
                       (b"/*GUIDEBOOK_JS*/", asset("guidebook.js")),
                       (b"__WHITEWH_SOURCE__", base64.b64encode(asset("whitewh.py")))):
        if page.count(key) != 1:
            raise ValueError("Unexpected New team template")
        page = page.replace(key, value)
    return page


def content(revision):
    if not re.fullmatch("[a-f0-9]{40}", revision):
        raise ValueError("Provide the complete Git commit ID")
    if git("cat-file", "-t", revision) != b"commit\n":
        raise ValueError("Expected a commit")
    base = f"https://github.com/ufna/zerus/blob/{revision}/"
    data = {}
    for path in FILES:
        # Keep links to bundled files relative and point other guides at the
        # exact reviewed source. Never rewrite a provider or a runtime file.
        def link(match):
            target = match[1]
            if target.startswith("#") or ":" in target:
                return match[0]
            filename, sep, fragment = target.partition("#")
            item = posixpath.normpath(posixpath.join(posixpath.dirname(path), filename))
            return match[0] if item in FILES else f"]({base}{item}{sep}{fragment})"

        raw = git("cat-file", "blob", revision + ":" + path)
        if path.endswith(".md"):
            raw = re.sub(r"\]\(([^ )]+)\)", link, raw.decode()).encode()
        data[path] = raw
    for name in ("tool.json", "tool.py"):
        data[name] = git("cat-file", "blob", revision + ":examples/whitewh/" + name)
    data["new-team.html"] = wizard(data)
    # Only import our local packager. The pinned revision contributes data.
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        from flow_program import build
    finally:
        sys.path.pop(0)
    sources = {f: data["examples/whitewh/" + f] for f in ("flow_engine.py", "flow_provider.py")}
    for slots in (1, 4):
        data[f"examples/whitewh/workflow-{slots}.py"] = build(slots, sources=sources)
    readme = git("cat-file", "blob", revision + ":examples/whitewh/handoff.md")
    data["README.md"] = (readme.replace(b"ZERUS_REVISION", revision.encode())
                        .replace(b"](../../docs/", b"](docs/")
                        .replace(b"](README.md", b"](examples/whitewh/README.md")
                        .replace(b"](designer.md", b"](examples/whitewh/designer.md"))
    data["SHA256SUMS"] = "".join(
        f"{hashlib.sha256(raw).hexdigest()}  {path}\n" for path, raw in sorted(data.items())
    ).encode()
    return data


def package(destination, revision):
    data = content(revision)
    # Exclusive creation also protects a previous export after a lost reply.
    with destination.open("xb") as file, zipfile.ZipFile(file, "w") as archive:
        for path, raw in sorted(data.items()):
            info = zipfile.ZipInfo("whitewh-teams/" + path)
            info.external_attr = (0o100755 if path == "examples/whitewh/launcher.py" else 0o100644) << 16
            archive.writestr(info, raw, compress_type=zipfile.ZIP_DEFLATED)
    return hashlib.sha256(data[MODULE]).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--commit", help="Full source commit. Defaults to HEAD.")
    args = parser.parse_args()
    version = args.commit or git("rev-parse", "HEAD").decode().strip()
    os.umask(0o077)
    print("Source", version)
    print("Provider SHA-256", package(args.destination, version))
