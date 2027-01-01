"""Prepare one graphical console review. Only the console can consume an approval."""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import stat
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import console_gate
    import tools
    from console_gate import attention, control, source
    from control import require
finally:
    sys.path.pop(0)


def prerequisites(root: Path, recipe: Path) -> str:
    """Read the selected file on a worker. No ticket, network access or tool execution."""
    try:
        control.canonical(str(recipe))
        pin = control.digest(control.read(recipe, 32768))
        report = tools.check(recipe, pin, root=root)
    except (OSError, ValueError, TypeError, RecursionError, control.Refused):
        raise control.Refused("check_private_recipe") from None
    issues = report["issues"]
    title = f"{len(issues)} issues found" if issues else "All required tools found"
    lines = [f"{title} for {report['stepCount']} steps. No commands were run."]
    for issue in issues:
        steps = ", ".join(map(str, issue["steps"]))
        lines.append(f"{issue['name']} ({issue['status']}, {steps})   {issue['offer']}")
    return "\n".join([*lines, f"Recipe SHA-256   {pin}"])


def _capture(host, gate):
    """Keep the original Build ticket during Land, just as Waiting for you does."""
    task = attention.number(gate["task"], 64)
    attempt = attention.number(gate["ordinal"], 10)
    if gate["kind"] == "build":
        ticket = gate["ticket"]
    else:
        with attention.snapshot(host.state_dir / "checkpoint") as db:
            row = db.execute("""SELECT ticket FROM stage_run WHERE id=? AND task=? AND ordinal=?
                                AND kind='build' AND state='passed'""",
                             (f"build-{task}-{attempt}", task, attempt)).fetchone()
            require(row is not None, "missing_measured_build")
            ticket = row[0]
    source.exportable(host, ticket)
    # A deterministic name keeps the ticket itself out of argv. Never replace
    # any existing file, even one containing a stale or truncated ticket.
    path = host.root.parent / ("build-" + control.reference(ticket) + ".ticket")
    if not os.path.lexists(path):
        control.save_build(host, str(path), ticket)
    require(control.read(path, 33) == ticket.encode("ascii") + b"\n", "changed_build_file")
    return path, ticket


def proposal(root: Path, generation: str, repo: Path, head: str, until: int, *,
             recipe: Path | None = None, base: str | None = None, branch: str | None = None,
             policy: Path | None = None) -> tuple[list[str], dict]:
    """Return console arguments and the full review, without approving or running it.

    Choose a recipe for a full Build, optionally with a base commit for an
    affected Build. For Land supply the full local branch ref and optionally
    its exit-code policy. The caller collects consent to the exact digest.
    """
    try:
        require(sys.platform == "linux", "linux_required")
        require(type(until) is int and time.time() < until < 2**53, "invalid_deadline")
        require(type(head) is str and re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", head), "invalid_head")
        build = recipe is not None
        if build:
            require(branch is None and policy is None and (base is None or
                    type(base) is str and len(base) == len(head) and re.fullmatch("[0-9a-f]+", base)),
                    "invalid_build")
        else:
            require(base is None and type(branch) is str and branch.startswith("refs/heads/"), "invalid_land")
        for path in (root, repo, recipe if build else policy):
            if path is not None:
                require(isinstance(path, Path), "invalid_path")
                control.canonical(str(path))
        control.private(root.parent)
        control.outside_checkout(root)
        require(stat.S_IMODE(root.parent.lstat().st_mode) == 0o700 and control.KIT not in root.parents
                and repo not in root.parents and repo.is_dir(), "external_storage_required")

        with console_gate._inspect(root) as host:
            require(host.generation == generation, "different_installation")
            control.operator(host)
            require(until <= host.install["expires"], "invalid_deadline")
            for _, target in json.loads(host.install["targets"])[1]:
                if target.get("alias") is None:
                    for slot in target["slots"]:
                        require(Path(slot["folder"]) not in root.parents, "unsafe_folder")
            gate, _ = console_gate._pending(host)
            require(gate["kind"] == ("build" if build else "land"), "different_gate")
            path, ticket = _capture(host, gate)
            full = build and base is None
            fresh = bool(build and not full and source.gate(host, ticket, measured=True).get("requiresFreshBuild"))
            # Use the same lease and the same planner as console review. Its
            # final check binds both the original ticket and the file identity.
            candidate = console_gate.Gate(root, repo, head, until, path, recipe=recipe, full=full,
                                          base=base, fresh=fresh, branch=branch, land_check=policy)
            review, reviewed, _ = candidate._prepare(host)
            require(reviewed == ticket and review["kind"] == gate["kind"], "changed_gate")
        args = ["--repo", str(repo), "--head", head, "--until", str(until), "--build-file", str(path)]
        if build:
            args += ["--recipe", str(recipe)]
            args += ["--full"] if full else ["--base", base]
            if fresh:
                args.append("--fresh")
        else:
            args += ["--branch", branch]
            if policy is not None:
                args += ["--land-check", str(policy)]
        return args, review
    except control.Refused:
        raise
    except console_gate._ERRORS:
        raise control.Refused("gate_unavailable") from None
