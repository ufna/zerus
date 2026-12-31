"""Designer projections from private admissions and sandboxed synthetic builds. No Git or live sessions."""

from dataclasses import replace
import json
from pathlib import Path
import sqlite3
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import measurements
import offload
import runner
from test_roster import destinations
import test_whitewh
import test_worker
import worker


class History(unittest.TestCase):
    def setUp(self):
        area = tempfile.TemporaryDirectory()
        self.addCleanup(area.cleanup)
        self.root = Path(area.name).resolve()
        source = runner.source.PROGRAM
        self.project = str(uuid.uuid4())
        self.program = runner._sha(source.read_bytes())
        approval = dict(package="whitewh.teams", project=self.project, targets=destinations(self.root, 4),
                        sha256=self.program, expires=int(time.time()) + 600, limit=128)
        self.host = runner.source.session_host.Host.prepare(
            self.root / "host", source, approval, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        self.installation = self.host.generation
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")

    def page(self):
        queries = []
        with self.host._lock(), patch.object(sqlite3, "connect", side_effect=AssertionError), \
                patch.object(self.host, "notify", side_effect=AssertionError):
            self.host.db.set_trace_callback(queries.append)
            try:
                page = measurements.inspect(self.host)
            finally:
                self.host.db.set_trace_callback(None)
                self.assertTrue(all(q.lstrip().startswith("SELECT") for q in queries))
        return page

    def admit(self, task=1, attempt=1, names=("build", "unit", "docs")):
        gate = dict(ticket=test_whitewh.token(), generation=self.host.generation, installation=self.installation,
                    task=task, attempt=attempt, project=self.project, program=self.program)
        steps = [dict(name=name, seconds=4, memoryMiB=128, retries=2 if i else 0, expected=None)
                 for i, name in enumerate(names)]
        scope = dict(gate, source=dict(repository="b" * 64), runner="c" * 64, steps=steps,
                     full=True, fresh=True, selected=0, selection=[], snapshotSha256="d" * 64,
                     recipeSha256="e" * 64, platformSha256="f" * 64, buildCacheSeconds=0, cacheSeconds=0,
                     assets=dict(files=[dict(path="private/source-file")]), reuse=None, buildReuse=None)
        with patch.object(runner.source, "gate", return_value=gate):
            key, _ = runner._reserve(self.host, scope, runner._digest(scope), gate)
        return scope, key

    def test_empty_and_interrupted_then_new_generation(self):
        self.assertEqual(self.page(), {"items": [], "truncated": False})
        scope, key = self.admit()
        first = self.page()["items"][0]
        self.assertEqual(first["status"], "unconfirmed")
        self.assertIsNone(first["measuredAt"])
        self.assertIsNone(first["verdict"])
        self.assertTrue(all(s["state"] == "unconfirmed" and not s["attempts"] for s in first["steps"]))
        self.host.generation = str(uuid.uuid4())
        with self.host.db:
            self.host.db.execute("UPDATE installation SET generation=?", (self.host.generation,))
            self.host._decision("upgrade", "approved", parent=self.installation, version=2)
        self.admit()
        new, old = self.page()["items"]
        self.assertEqual(old, first)
        self.assertEqual((old["generation"], new["generation"]), (self.installation, self.host.generation))
        self.assertNotEqual(old["admissionSha256"], new["admissionSha256"])
        for secret in (key, scope["ticket"], self.project, "private/source-file"):
            self.assertNotIn(secret, json.dumps([old, new]))

    def test_page_stops_before_decoding_older_rows(self):
        names = ["build", *[f"suite{i}" for i in range(8)]]
        old, _ = self.admit(names=names)
        for i in range(1, 65):
            self.admit(1 + i % 64, 1 + i // 64, names)
        with self.host.db:
            self.host.db.execute("UPDATE whitewh_runs SET scope=zeroblob(70000) WHERE ticket=?", (old["ticket"],))
        with patch.object(runner, "_read_result", wraps=runner._read_result) as read:
            page = self.page()
            self.assertTrue(page["truncated"])
            self.assertEqual(read.call_count, 64)
        self.assertEqual([r["task"] for r in page["items"]], [1, *range(64, 1, -1)])
        self.assertEqual(page["items"][0]["attempt"], 2)
        self.assertTrue(all(len(item["steps"]) == 9 for item in page["items"]))

    def test_diagnostic_retry_preserves_failure_and_unknown_delivery(self):
        scope, key = self.admit(4, 2)
        passed = dict(durationMs=9, state="passed", exit=0, stdoutSha256="a" * 64)
        failed = dict(durationMs=10, state="failed", exit=5, stderrSha256="b" * 64)
        record = dict(scopeSha256=runner._digest(scope), request=key, verdict="fail", measuredAt=int(time.time()),
                      steps=[dict(passed, name="build"),
                             dict(name="unit", state="flaky", durationMs=20, attempts=[failed, passed])])
        payload = f"{scope['ticket']} fail {runner._digest(record)}"
        with self.host.db:
            self.host.db.execute("INSERT INTO whitewh_receipts VALUES(?,?,?)",
                                 (scope["ticket"], runner.canonical(record), payload))
        with patch.object(self.host, "_worker", side_effect=runner.source.channel.ProtocolError), \
                self.assertRaises(runner.source.channel.ProtocolError):
            self.host.notify(key, payload)
        row, = self.page()["items"]
        self.assertEqual((row["task"], row["attempt"], row["status"], row["verdict"]), (4, 2, "unknown", "fail"))
        build, unit, docs = row["steps"]
        self.assertEqual((build["durationMs"], unit["durationMs"], docs["durationMs"]), (9, 20, None))
        self.assertEqual((unit["state"], unit["seconds"], unit["memoryMiB"], unit["retries"]), ("flaky", 4, 128, 2))
        self.assertEqual(unit["attempts"], [dict(state="failed", durationMs=10, exit=5),
                                            dict(state="passed", durationMs=9, exit=0)])
        self.assertEqual((docs["state"], docs["attempts"]), ("not_run", []))
        self.assertNotIn("stdout", json.dumps(row))
        self.assertTrue(self.host.unsettled())
        with self.host.db:
            self.host.db.execute("UPDATE notifications SET digest='changed'")
        with self.assertRaisesRegex(ValueError, "Invalid measurement"):
            self.page()

    def test_invalid_budget_labels_count_and_oversize_refuse(self):
        for names in (["build", "private/path"], ["build", *[f"test{i}" for i in range(9)]]):
            scope, _ = self.admit(names=names)
            with self.assertRaisesRegex(ValueError, "Invalid measurement"):
                self.page()
            with self.host.db:
                self.host.db.execute("DELETE FROM whitewh_runs WHERE ticket=?", (scope["ticket"],))
        scope, _ = self.admit()
        scope["steps"][1]["seconds"] = True
        with self.host.db:
            self.host.db.execute("UPDATE whitewh_runs SET scope=?, approved=?, cache_key=?",
                                 (runner.canonical(scope), runner._digest(scope), runner._cache_key(scope)))
        with self.assertRaisesRegex(ValueError, "Invalid measurement"):
            self.page()
        with self.host.db:
            self.host.db.execute("UPDATE whitewh_runs SET scope=zeroblob(65537)")
        with patch.object(runner, "_read_result", side_effect=AssertionError), self.assertRaises(ValueError):
            self.page()

    def gates(self):
        # A real release gate, command sandbox and host journal. Supply the
        # committed source projection in memory instead of creating a repository.
        self.host.state_dir.mkdir(mode=0o700)
        guest = test_whitewh.WhiteWh()
        self.addCleanup(guest.doCleanups)
        guest.setUp()
        guest.path = self.host.state_dir / "checkpoint"
        guest.click("add", "One")
        guest.click("add", "[1] Two")
        for n in (1, 2):
            guest.use(n, "release")
        guest.click("approve")
        fixture = test_worker.Worker()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        files = [("build.py", test_worker.BUILD), ("check.py", test_worker.CHECK), ("data.txt", b"fixture"),
                 ("docs/" + "a" * 110, b"long"), ("lib/é", b"unicode")]
        entries = [(name, 0o644, b"0" * 40, len(data)) for name, data in files]
        manifest = dict(checkout=runner.workspace.identity_of(self.root, self.root.stat()), head="1" * 40,
                        repository="a" * 64, sourceBytes=sum(len(data) for _, data in files))
        answers = {"rev-parse": manifest["head"].encode(), "cat-file": b"commit\n",
                   "merge-base": b"", "diff-tree": b"data.txt\0"}
        self.enterContext(patch.object(runner, "git", side_effect=lambda repo, op, *a, **k: answers[op]))
        self.enterContext(patch.object(runner.source, "manifest", return_value=(manifest, entries)))
        self.enterContext(patch.object(runner.workspace, "_checkout", return_value="b" * 64))
        self.enterContext(patch.object(runner.workspace, "_blobs",
                                       return_value=[(name, 0o644, data) for name, data in files]))
        ticket = guest.state("build")["ticket"]
        return guest, fixture, runner.Job(ticket, self.root, manifest["head"], fixture.job.recipe, base="2" * 40)

    def cached(self, field):
        guest, fixture, job = self.gates()
        fixture.recipe[field] = 600
        fixture.save()
        for n in (1, 2):
            if n == 2:
                job = replace(job, ticket=guest.state("build")["ticket"])
            approval = runner.plan(self.host, job)["scopeSha256"]
            runner.run(self.host, job, approval)
        current, previous = self.page()["items"]
        self.assertEqual((previous["mode"], previous["task"], current["task"]), ("local", 1, 2))
        self.assertEqual(previous["verdict"], "pass")
        self.assertEqual(current["status"], "applied")
        self.assertTrue(all(s["durationMs"] is not None for s in previous["steps"]))
        self.assertNotEqual(previous["admissionSha256"], current["admissionSha256"])
        return current

    @test_worker.isolated
    def test_build_cache_still_runs_tests(self):
        current = self.cached("buildCacheSeconds")
        self.assertEqual(current["mode"], "build_reuse")
        self.assertEqual([s["state"] for s in current["steps"]], ["reused", "passed", "passed"])
        self.assertEqual([len(s["attempts"]) for s in current["steps"]], [0, 1, 1])

    @test_worker.isolated
    def test_verdict_cache_reports_no_new_execution(self):
        current = self.cached("cacheSeconds")
        self.assertEqual(current["mode"], "verdict_reuse")
        self.assertTrue(all(s["state"] == "reused" and not s["attempts"] for s in current["steps"]))

    @test_worker.isolated
    def test_worker_pending_then_real_measured_result(self):
        _, fixture, job = self.gates()
        job = replace(job, base=None, full=True)
        remote = fixture.job
        folder = self.root / "transfer"
        folder.mkdir(mode=0o700)
        params = self.host, job, worker.identity(remote.root), int(time.time()) + 120, folder
        approval = offload.plan(*params)[0]["scopeSha256"]
        req = offload.issue(*params, approval)
        pending, = self.page()["items"]
        self.assertEqual((pending["mode"], pending["verdict"]), ("worker", None))
        remote = replace(remote, request=folder / "request.json", snapshot=folder / "source.tar")
        pin = worker.plan(remote)["scopeSha256"]
        result = worker.run(remote, pin)
        offload.settle(self.host, job, result, pin, result["evidenceSha256"])
        row, = self.page()["items"]
        self.assertEqual(row["admissionSha256"], pending["admissionSha256"])
        self.assertEqual((row["status"], row["mode"], row["verdict"], row["full"]),
                         ("applied", "worker", "pass", True))
        self.assertEqual(row["resourceWaitMs"], result["receipt"]["resourceWaitMs"])
        self.assertEqual([s["name"] for s in row["steps"]], ["build", "unit", "docs"])
        for secret in (job.ticket, req["request"], str(job.recipe), str(job.repo), "build.py",
                       "python3", "argv", "artifact", "stdout", "stderr", "accepted"):
            self.assertNotIn(secret, json.dumps(row))


if __name__ == "__main__":
    unittest.main()
