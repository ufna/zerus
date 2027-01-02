"""Private desktop installations. The Rust test owns all tool dialogs.

Run the ignored desktop test installed_companion_round_trip. The worker
and Git operations are real. No owner, model or live provider is contacted.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import threading
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
MODULE = ROOT / "examples/whitewh"
sys.path.insert(0, str(MODULE))
import export_kit
import integration
import test_installed_tools as installed
import test_new_team


def kit(root):
    # Exercise the working tree, including changes before the first commit.
    files = {f: ROOT / f for f in export_kit.FILES if f.endswith(".py")}
    files.update({name: MODULE / name for name in ("tool.py", "tool.json")})
    sums = []
    for name, source in sorted(files.items()):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        data = source.read_bytes()
        path.write_bytes(data)
        sums.append(f"{sha256(data).hexdigest()}  {name}\n")
    manifest = root / "SHA256SUMS"
    manifest.write_text("".join(sums))
    return manifest


def exercise(manifest, key):
    team = installed.InstalledTools()
    team.desktop_key = key

    def send(action, *, accept=True, paths=(), **kwargs):
        pin = {k: team.row[k] for k in ("id", "digest", "generation")}
        message = dict(registry=str(team.registry), picks=list(map(str, paths)), accept=accept,
                       request=dict(op="tool", action=action, **pin, **kwargs))
        print(json.dumps(message), flush=True)
        return json.loads(input())

    def run(operation, **kwargs):
        return send("run", kit=panel["kit"], operation=operation, **kwargs)

    def attach(action, *, approve):
        team.assertEqual((action, approve), ("attach", True))
        team.assertEqual(run("attach", values={})["status"], "done")
        team.assertEqual(send("receipt")["operation"], "attach")

    def exercise_series():
        run_attach = run("attach", values={})
        team.assertEqual(run_attach["status"], "done", run_attach)
        team.click("approve")
        team.run_until("build")
        team.click("phases")
        team.click("select", "2")
        team.click("approve")
        for _ in range(24):
            if team.tick()["idle"]:
                break
        else:
            team.fail("Parallel task did not finish Work and Review")
        values = dict(repo=True, head="", recipe=True, pairs="1:1 2:1")
        paths = [team.repo, team.fixture.recipe]
        team.assertEqual(run("series", values=values, paths=paths, accept=False)["status"], "cancelled")
        team.assertEqual(send("receipt")["operation"], "attach")

        # Keep the actual desktop scheduler ticking while Rust waits on the
        # reviewed kit process. Neither the kit nor its children own sessions.
        stop = threading.Event()

        def advance():
            for _ in range(160):
                if stop.wait(0.25):
                    return
                try:
                    team.tick()
                except (installed.manager.Failure, BlockingIOError):
                    continue
            team.click("pause")
            team.fail("No series outcome")

        with ThreadPoolExecutor(1) as pool:
            ticks = pool.submit(advance)
            try:
                result = run("series", values=values, paths=paths)
            finally:
                stop.set()
            ticks.result(timeout=10)
        team.assertEqual(result["status"], "done", result)
        team.assertIn("2 of 2 passed", result["message"])
        for task in ("1", "2"):
            status = run("status", values=dict(stage="build", task=task, attempt="1"))
            team.assertIn("pass", status["message"])
        team.assertEqual(send("receipt")["operation"], "series")

    try:
        if key == "qa-series":
            tasks = [test_new_team.task("Build app", pipeline="release"),
                     test_new_team.task("Check app", owner=3, pipeline="release")]
            plan = dict(test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"],
                        phases=[dict(name="Release", barrier=True, tasks=tasks[:1]),
                                dict(name="Checks", barrier=False, tasks=tasks[1:])])
            with tempfile.TemporaryDirectory() as work:
                source = Path(work) / "provider.py"
                source.write_bytes(installed.configure.render(4, plan=plan))
                with patch.object(installed.control, "BASE", source):
                    team.setUp()
        else:
            team.setUp()
        team.tick()
        panel = send("connect", paths=[manifest])
        team.assertEqual(panel["status"], "connected")
        with patch.object(team, "tool", attach):
            if key == "qa-series":
                exercise_series()
            elif key == "qa-affected":
                team.click("add", "Verify the committed change")
                team.click("open", "1")
                team.click("pipeline", "release")
                team.click("home")
                attach("attach", approve=True)
                team.click("approve")
                team.run_until("build")
                job = team.fixture
                # The docs suite is outside this diff. Running it would fail.
                job.spec["suites"][1]["stdoutSha256"] = "0"*64
                job.save()
                form = dict(repo=True, head="", base=job.base, recipe=True, recheck=False)
                paths = [team.repo, job.recipe]
                result = run("build", paths=paths, values=form)
                team.assertEqual(result["status"], "done", result)
                team.assertIn("affected suites only", result["message"])
                team.assertIn("pass", result["message"])
                result = run("status", values=dict(stage="build", task="1", attempt="1"))
                team.assertIn(job.base, result["message"])
            elif key == "qa-check":
                _, repo, _, head, _, policy = team.command_inputs()
                result = run("command", paths=[repo, policy], values=dict(repo=True, head=head, policy=True))
                team.assertEqual(result["status"], "done", result)
                team.assertEqual(send("receipt")["operation"], "command")
            else:
                branch, old, feature, head = team.publish_candidate()
                form = dict(repo=True, head="", base="", recipe=True, recheck=False)
                paths = [team.repo, team.fixture.recipe]
                team.assertEqual(run("build", paths=paths, values=form, accept=False)["status"], "cancelled")
                team.assertEqual(send("receipt")["operation"], "attach")
                result = run("build", paths=paths, values=form)
                team.assertIn("pass", result["message"])
                team.assertEqual(send("receipt")["operation"], "build")
                team.run_until("land")
                form = dict(repo=True, head=head, branch=branch, feature=feature, policy=False)
                for wrong in ("", old):
                    result = run("land", paths=[team.repo], values=dict(form, feature=wrong), accept=False)
                    team.assertEqual(result["status"], "refused", result)
                    team.assertEqual(integration.tracked(team.repo, branch), old)
                team.assertEqual(send("receipt")["operation"], "build")
                result = run("land", paths=[team.repo], values=form)
                team.assertEqual(result["status"], "done", result)
                team.assertIn("confirmed", result["message"])
                team.assertEqual(integration.tracked(team.repo, branch), head)
                result = run("status", values=dict(stage="land", task="1", attempt="1"))
                team.assertIn("confirmed", result["message"])
                team.assertEqual(send("receipt")["operation"], "land")
            team.run_until(None)
        saved = send("receipt")
        team.assertEqual(saved["status"], "done")
        team.row, = team.dispatch("disable", id=team.name, generation=team.row["generation"])["providers"]
        team.assertEqual(send("receipt"), saved)
        team.dispatch("remove", id=team.name, generation=team.row["generation"])
        team.assertEqual(send("receipt")["status"], "empty")
    finally:
        team.doCleanups()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        manifest = kit(Path(directory))
        for key in ("qa-build", "qa-check", "qa-series"):
            exercise(manifest, key)
        if sys.platform == "linux":
            exercise(manifest, "qa-affected")
