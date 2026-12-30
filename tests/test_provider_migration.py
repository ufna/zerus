"""Offline Foundry migration with genuine Tasks and a scripted session/1 port.

ZERUS_LAB_BWRAP=1 HGS_TEST_BIN="$HOME/.local/bin/hgs" python3 -B tests/test_provider_migration.py -v
"""

from concurrent.futures import ThreadPoolExecutor
import errno
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from threading import Barrier
import time
import unittest
from unittest.mock import patch
import uuid

import test_tasks

EXAMPLE = test_tasks.REPO / "examples/foundry"
with patch.object(sys, "path", [str(EXAMPLE), *sys.path]):
    import foundry
    import import_project
    from test_foundry import Operator, PAGE


class Migration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = self.root / "batch"
        self.path = self.output / "checkpoint"
        self.env = dict(PATH=os.defpath, HOME=temp.name, TMPDIR=temp.name, TMUX_TMPDIR=temp.name,
                        XDG_RUNTIME_DIR=temp.name, XDG_CONFIG_HOME=temp.name, XDG_DATA_HOME=temp.name,
                        XDG_STATE_HOME=temp.name, XDG_CACHE_HOME=temp.name,
                        HGS_CONFIG_DIR=str(self.root / "config"), HGS_STATE_DIR=str(self.root / "state"))
        self.project = str(uuid.uuid4())
        catalog = dict(projects=[dict(id=self.project, name="orchard", color="#123456", folders=[], sessions=[])])
        self.cli("swarm", "initialize", body=json.dumps(catalog))
        self.env.update(HGS_SESSION="codex/fixture", HGS_RUN_ID="run-" + str(uuid.uuid4()))
        state = self.root / "state"
        state.mkdir(exist_ok=True)
        test_tasks.agent_record(state, self.env, self.env["HGS_SESSION"], self.env["HGS_RUN_ID"])

    def cli(self, *args, body=""):
        result = subprocess.run([test_tasks.HGS, *args], input=body, text=True, capture_output=True,
                                env=self.env, cwd=self.root, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def transfer(self, expected, mapping):
        config = self.root / "mapping.json"
        config.write_text(json.dumps(mapping))
        result = subprocess.run([sys.executable, "-B", EXAMPLE / "import_project.py",
                                 "--hgs", test_tasks.HGS, "--project", self.project,
                                 "--mapping", config, "--output", self.output],
                                text=True, capture_output=True, env=self.env, cwd=self.root, timeout=60)
        if expected in ("imported", "unchanged"):
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), expected)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(expected, result.stderr)

    def add(self, text, *args):
        return self.cli("task", "add", *args, "--project", self.project, "--json", body=text)["task"]

    def snapshot(self, keys):
        return {key: self.cli("task", "get", key, "--project", self.project, "--history-limit", "80",
                              "--attachments", "metadata", "--json")["task"] for key in keys}

    def check_archive(self, original):
        with foundry._read_only(self.path) as db:
            rows = db.execute("SELECT uuid, document FROM source_tasks LIMIT 31")
            self.assertEqual({key: json.loads(doc) for key, doc in rows}, original)
            plan = foundry._load(db)
        self.assertEqual([job["source"] for job in plan["jobs"]], list(original))
        return plan

    def test_exclusive_publication(self):
        tasks = [self.add(f"Sort tray {n}") for n in range(30)]
        mapping = [dict(uuid=t["uuid"], history_revision=t["history_revision"], add=1) for t in tasks]

        def copy():
            return import_project.import_project(self.output, self.project, test_tasks.HGS,
                                                 mapping=mapping, env=self.env)

        publish = import_project._publish

        def competing_directory(staged, output):
            output.mkdir()
            publish(staged, output)

        with patch.object(import_project, "_publish", competing_directory):
            with self.assertRaisesRegex(ValueError, "not a complete import"):
                copy()
        self.assertEqual(list(self.output.iterdir()), [])
        self.output = self.root / "shared"
        self.path = self.output / "checkpoint"
        ready = Barrier(2, timeout=30)

        def simultaneous(staged, output):
            ready.wait()
            publish(staged, output)

        with patch.object(import_project, "_publish", simultaneous), ThreadPoolExecutor(2) as pool:
            results = [pool.submit(copy) for _ in range(2)]
            self.assertCountEqual([future.result() for future in results], ["imported", "unchanged"])
        self.check_archive(self.snapshot(t["uuid"] for t in tasks))
        with patch.object(sys, "platform", "unsupported"), self.assertRaises(OSError) as exc:
            publish(self.output, self.root / "missing")
        self.assertEqual(exc.exception.errno, errno.ENOTSUP)
        self.assertTrue(self.path.exists())

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_LAB_BWRAP") == "1",
                         "opt-in Linux mounts for isolated session/1 migration")
    def test_operator_preserves_history_in_both_directions(self):
        with patch.object(sys, "path", [str(test_tasks.REPO), *sys.path]):
            from scripts.extensions.provider_lab.test_session_update import RotationHost, digest, update

        tasks = [self.add(f"Check shipment {n}") for n in range(30)]
        self.cli("task", "comment", tasks[0]["ref"], "--json", body="Recheck the first count")
        original = self.snapshot(t["uuid"] for t in tasks)
        mapping = [dict(uuid=key, history_revision=t["history_revision"], add=1)
                   for key, t in original.items()]
        one = EXAMPLE / "foundry.py"
        two = self.root / "upgrade.py"
        two.write_bytes(one.read_bytes().replace(b'"title": "Foundry"', b'"title": "Foundry 2"'))
        targets = [dict(machine=str(uuid.uuid4()), slots=[dict(agent="codex", folder=str(self.root))])]
        review = dict(package="demo.foundry", project=self.project, sha256=digest(one), limit=1,
                      expires=int(time.time()) + 600, targets=targets)
        host = RotationHost.install(self.root / "operator", one, review, cli=self.root / "unavailable")
        self.addCleanup(host.close)
        self.output = host.state_dir
        self.transfer("imported", mapping)
        self.assertEqual(update.upgrade(host, two, digest(two), schema=2), "active")
        self.path = host.state_dir / "checkpoint"
        with foundry._read_only(self.path) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 2)
        upgraded = self.check_archive(original)
        self.assertEqual(update.rollback(host, digest(one)), "active")
        self.path = host.state_dir / "checkpoint"
        with foundry._read_only(self.path) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 1)
        self.assertEqual(self.check_archive(original), upgraded)
        self.assertEqual(host.audit(), [])
        host.remove()

    def test_batch_across_edit_upgrade_and_rollback(self):
        # The project order differs from the dependency order.
        additions = [(n + 3) % 9 + 1 for n in range(1, 31)]
        tasks = [self.add(f"Check shipment {n}. " + ("Long prompt. " * 200 if n == 1 else "Sort trays."),
                          "--title", f"Inspect crate {n}") for n in range(30, 0, -1)]
        first = tasks[-1]
        note = "Inspection Δ\nKeep this note out of the assignment."
        self.cli("task", "comment", first["ref"], "--json", body=note)
        original = self.snapshot(t["uuid"] for t in reversed(tasks))
        self.assertEqual(original[first["uuid"]]["log"][-1]["text"], note)
        mapping = [dict(uuid=key, history_revision=task["history_revision"], add=value)
                   for (key, task), value in zip(original.items(), additions)]
        self.transfer("imported", mapping)
        plan = self.check_archive(original)
        self.assertEqual([job["add"] for job in plan["jobs"]], additions)
        self.assertEqual((plan["status"], plan["effects"]), ("draft", []))

        upgrade = self.root / "version2.py"
        upgrade.write_bytes((EXAMPLE / "foundry.py").read_bytes().replace(b'"title": "Foundry"',
                                                                         b'"title": "Foundry 2"'))
        spec = importlib.util.spec_from_file_location("foundry_v2", upgrade)
        v2 = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(v2)
        self.assertEqual(v2.migrate(self.path, {"from": 1, "to": 2}), {"schema": 2})
        page = v2.view(self.path, PAGE)
        self.assertEqual(page["title"], "Foundry 2")
        edit = dict(PAGE, id="edit", revision=page["revision"], request=uuid.uuid4().hex, value="1 9")
        self.assertEqual(v2.command(self.path, edit), {"status": "applied"})
        start = dict(PAGE, id="begin", revision=page["revision"] + 1, request=uuid.uuid4().hex)
        self.assertEqual(v2.command(self.path, start), {"status": "applied"})
        port = Operator()
        for _ in range(20):
            if v2.native_step(self.path, port)["pending"] == "make-1-1":
                break
        self.assertIn("Calculate 24 + 9.", port.requests["make-1-1"]["text"])
        pending = self.check_archive(original)

        self.assertEqual(v2.migrate(self.path, {"from": 2, "to": 1}), {"schema": 1})
        self.assertEqual(foundry.outcome(self.path, edit), {"status": "applied"})
        self.transfer("unchanged", mapping)
        self.assertEqual(self.check_archive(original), pending)
        for _ in range(150):
            report = foundry.native_step(self.path, port)
            if report["status"] == "build":
                event = dict(request=uuid.uuid4().hex, value=report["ticket"] + " " + "1" * 64)
                self.assertEqual(foundry.notify(self.path, event), {"status": "applied"})
            if report["status"] == "done":
                break
        self.assertEqual((report["completed"], report["total"], len(port.requests)),
                         (30, 24 + 9 + sum(additions[1:]), 69))
        self.assertEqual(report["status"], "done")
        self.assertNotIn("Inspection", json.dumps(port.requests))
        completed = self.check_archive(original)
        self.assertEqual(self.snapshot(original), original)
        self.transfer("different snapshot", [dict(mapping[0], add=1), *mapping[1:]])
        changed = self.cli("task", "comment", first["ref"], "--json", body="A later note")["task"]
        self.transfer("changed since mapping", mapping)
        mapping[0]["history_revision"] = changed["history_revision"]
        self.transfer("different snapshot", mapping)
        self.assertEqual(self.check_archive(original), completed)

    def test_refuse_partial_and_unrelated_destination(self):
        tasks = [self.add("Sort small parts")]
        self.transfer("complete project", [])
        self.assertFalse(self.output.exists())
        tasks.extend(self.add(f"Check shipment {n}") for n in range(2, 31))
        mapping = [dict(uuid=t["uuid"], history_revision=t["history_revision"], add=1) for t in tasks]
        self.transfer("duplicate", [mapping[0], *mapping[:-1]])
        self.transfer("addition", [dict(mapping[0], add=True), *mapping[1:]])
        self.assertFalse(self.output.exists())
        self.output.mkdir()
        page = foundry.view(self.path, PAGE)
        self.transfer("already contains a batch", mapping)
        self.assertEqual(foundry.view(self.path, PAGE), page)

        def concurrent_read(*args):
            reply = self.cli("task", *args, "--project", self.project, "--json")
            if args[:2] == ("get", tasks[0]["uuid"]):
                self.cli("task", "comment", tasks[0]["ref"], "--json", body="Changed during export")
            return reply

        with self.assertRaisesRegex(ValueError, "changed during import"):
            import_project._snapshot(concurrent_read, self.project, mapping)

    def test_unsupported_content_cannot_become_a_job(self):
        task = self.add("Collect the inventory")
        data = self.snapshot([task["uuid"]])[task["uuid"]]
        for changes in (dict(text="x" * import_project.MAX_DOCUMENT),
                        dict(team={"name": "other"}), dict(history_next="older"), dict(stage="active"),
                        dict(execution={"current": "pending"}), dict(attachments=[{"name": "x"}]),
                        dict(log=[dict(data["log"][0], attachments=[{"name": "x"}])])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                altered = dict(data, **changes)
                import_project._document(altered, altered, self.project)


if __name__ == "__main__":
    unittest.main()
