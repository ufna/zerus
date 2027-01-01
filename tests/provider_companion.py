"""Two private desktop installations. The Rust test owns all tool dialogs.

Run the ignored desktop test installed_companion_round_trip. The worker
and Git operations are real. No owner, model or live provider is contacted.
"""
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
MODULE = ROOT / "examples/whitewh"
sys.path.insert(0, str(MODULE))
import export_kit
import integration
import test_installed_tools as installed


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

    try:
        team.setUp()
        team.tick()
        panel = send("connect", paths=[manifest])
        team.assertEqual(panel["status"], "connected")
        with patch.object(team, "tool", attach):
            if key == "qa-check":
                _, repo, _, head, _, policy = team.command_inputs()
                result = run("command", paths=[repo, policy], values=dict(repo=True, head=head, policy=True))
                team.assertEqual(result["status"], "done", result)
                team.assertEqual(send("receipt")["operation"], "command")
            else:
                branch, _ = team.publish()
                form = dict(repo=True, head="", recipe=True, recheck=False)
                paths = [team.repo, team.fixture.recipe]
                team.assertEqual(run("build", paths=paths, values=form, accept=False)["status"], "cancelled")
                team.assertEqual(send("receipt")["operation"], "attach")
                result = run("build", paths=paths, values=form)
                team.assertIn("pass", result["message"])
                team.assertEqual(send("receipt")["operation"], "build")
                team.run_until("land")
                form = dict(repo=True, head=team.fixture.head, branch=branch, policy=False)
                result = run("land", paths=[team.repo], values=form)
                team.assertIn("confirmed", result["message"])
                team.assertEqual(integration.tracked(team.repo, branch), team.fixture.head)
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
        for key in ("qa-build", "qa-check"):
            exercise(manifest, key)
