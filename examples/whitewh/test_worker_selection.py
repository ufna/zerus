"""Approve a bounded worker list, probe capacity and pin a single Build request."""

from copy import deepcopy
from dataclasses import replace
import io
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch

import link
import runner
import test_link_flow
import test_runner
import test_worker
import worker


@unittest.skipUnless(sys.platform == "linux", "Linux controller")
class Enrollment(unittest.TestCase):
    def test_strict_private_list_no_duplicate_identities_or_command_fields(self):
        with tempfile.TemporaryDirectory() as d:
            config = Path(d).resolve() / "workers.json"
            row = dict(alias="chosen", workerSha256="a" * 64, platform="macos")

            def load(rows):
                test_worker.private(config, runner.canonical(dict(version=1, workers=rows)))
                return link.load_pool(config, "macos")

            self.assertEqual(load([row]), link.Pool("macos", (link.Peer("chosen", "a" * 64, platform="macos"),)))
            config.chmod(0o644)
            with self.assertRaises(runner.ReviewError):
                link.load_pool(config, "macos")
            for rows in ([], [row] * 9, [row, dict(row, alias="other")],
                         [row, dict(row, workerSha256="b" * 64, alias="CHOSEN")],
                         [dict(row, command="not permitted")], [dict(row, platform="unknown")],
                         [dict(row, slots=True)], [dict(row, profile="relative")]):
                with self.subTest(rows=rows), self.assertRaises(runner.ReviewError):
                    load(rows)

    def test_available_slots_respect_waiters_and_never_admit_or_remove_anyone(self):
        with tempfile.TemporaryDirectory() as directory:
            pool = test_runner.resource_pool(Path(directory).resolve())
            info = runner.pool_info(pool)
            self.assertEqual(runner.available_slots(pool, info), 2)
            with runner.slots(pool):
                self.assertEqual(runner.available_slots(pool, info), 1)
                other = test_runner.Resources()
                other.pool = pool
                self.addCleanup(other.doCleanups)
                waiter = other.hold(2)
                try:
                    test_runner.wait_for(pool, "wait-*", 1)
                    self.assertEqual(runner.available_slots(pool, info), 0)
                    waiter.kill()
                    waiter.wait(timeout=5)
                    self.assertEqual(runner.available_slots(pool, info), 1)
                    self.assertEqual(len(list(pool.glob("wait-*"))), 1)
                finally:
                    other.doCleanups()

    def test_legacy_linux_receipt_remains_verifiable(self):
        scope = dict(full=True, selected=0, reuse=None, buildReuse=None, cacheSeconds=0, buildCacheSeconds=0,
                     recipeSha256="a" * 64, snapshotSha256="b" * 64, steps=[dict(name="build"), dict(name="test")],
                     offload=dict(expires=100, workerSha256="c" * 64))
        req = runner.worker_request(scope, "a" * 32)
        self.assertEqual(req["version"], 1)
        self.assertNotIn("platform", req)
        binding = dict(workerScopeSha256="d" * 64, platformSha256="e" * 64, resourceWaitMs=0)
        record = dict(artifactBytes=0, artifactSha256=None, measuredAt=1, verdict="fail",
                      steps=[dict(name="build", state="timeout", durationMs=20)])
        receipt = dict(version=1, request=req, workerSha256=req["workerSha256"], **record, **binding)
        binding["evidenceSha256"] = worker._digest(receipt)
        reply = dict(status="measured", receipt=receipt, evidenceSha256=binding["evidenceSha256"])
        self.assertEqual(worker.verified(reply, req, reply["evidenceSha256"]), receipt)
        runner._check_worker(scope, dict(record, request=req["request"], offload=binding))


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated worker endpoints")
class Selection(unittest.TestCase):
    def setUp(self):
        self.f = f = test_link_flow.LinkFlow()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.other = f.node.with_name("second-worker")
        self.other.mkdir(mode=0o700)
        test_runner.resource_pool(self.other, capacity=3)
        second = f.inbox.with_name("second-kit")
        shutil.copytree(f.inbox, second)
        endpoint = second / f.endpoint.relative_to(f.inbox)
        cfg = endpoint.with_name("worker-link.json")
        test_worker.private(cfg, runner.canonical(dict(json.loads(cfg.read_bytes()), root=str(self.other))))
        self.second = link.Peer("other", worker.identity(self.other))
        self.wrong = link.Peer("different-platform", "d" * 64, platform="macos")
        self.offline = link.Peer("offline", "e" * 64)
        self.pool = link.Pool("linux", (self.wrong, self.offline, f.peer, self.second))
        self.attempted = []

        def argv(peer):
            self.attempted.append(peer.alias)
            if peer == self.offline:
                return [sys.executable, "-IB", "-c", "raise SystemExit(2)"]
            return [sys.executable, "-IB", str({f.peer: f.endpoint, self.second: endpoint}[peer])]

        command = patch.object(link, "_argv", side_effect=argv)
        command.start()
        self.addCleanup(command.stop)

    def args(self, pool=None):
        f = self.f
        return f.host, f.job, pool or self.pool, f.until, f.out

    def approve(self, pool=None):
        proposal = link.plan(*self.args(pool))
        self.assertNotIn("workerSha256", proposal["scope"]["offload"])
        self.assertEqual(proposal["scope"]["offload"]["platform"], (pool or self.pool).platform)
        self.assertFalse(self.attempted)
        return proposal["scopeSha256"]

    def test_most_spare_slots_on_eligible_worker_and_receipt_platform(self):
        f = self.f
        pin = self.approve()
        saved = link.send(*self.args(), pin)
        target = saved["scope"]["offload"]
        self.assertEqual(target["selectionSha256"], pin)
        self.assertEqual(target["workerSha256"], self.second.worker_sha256)
        self.assertEqual(saved["receipt"]["offload"]["platform"], "linux")
        self.assertEqual(saved["status"], "applied")
        self.assertNotIn(self.wrong.alias, self.attempted)
        self.assertEqual(self.attempted.count(f.peer.alias), 1)
        self.assertEqual(worker.status(f.node, saved["request"]), dict(status="missing"))
        proof = worker.status(self.other, saved["request"])
        req = proof["receipt"]["request"]
        self.assertEqual((req["version"], req["platform"]), (2, "linux"))
        changed = deepcopy(proof)
        changed["receipt"]["platform"] = "macos"
        changed["evidenceSha256"] = worker._digest(changed["receipt"])
        with self.assertRaisesRegex(runner.ReviewError, "wrong_worker_platform"):
            worker.verified(changed, req, changed["evidenceSha256"])
        changed = deepcopy(saved["receipt"])
        changed["offload"]["platform"] = "macos"
        with self.assertRaisesRegex(runner.ReviewError, "invalid_worker_platform"):
            runner._check_worker(saved["scope"], changed)
        with self.assertRaisesRegex(runner.ReviewError, "changed_peer"):
            link.recover(f.host, f.job, replace(self.pool, peers=tuple(reversed(self.pool.peers))))

    def test_tied_capacity_keeps_list_order_and_ignores_busy_worker(self):
        f = self.f
        pin = self.approve()
        with runner.slots(self.other / "pool"):
            saved = link.send(*self.args(), pin)
        self.assertEqual(saved["scope"]["offload"]["workerSha256"], f.worker)
        self.assertFalse(list(self.other.glob("*.admitted")))

    def test_unavailable_candidates_never_reserve_or_receive_source(self):
        f = self.f
        for reason, peers in (("no_compatible_worker", (self.wrong,)), ("workers_unavailable", (self.offline,)),
                              ("workers_busy", (f.peer, self.second))):
            self.attempted.clear()
            pool = link.Pool("linux", peers)
            pin = self.approve(pool)
            with self.subTest(reason=reason), runner.slots(f.node / "pool", count=2), \
                    runner.slots(self.other / "pool", count=3), patch.object(link, "_write") as send:
                with self.assertRaisesRegex(runner.ReviewError, reason):
                    link.send(*self.args(pool), pin)
                send.assert_not_called()
            self.assertEqual(f.status()["status"], "missing")
            self.assertFalse(list(f.out.iterdir()))
        with runner.slots(self.other / "pool", count=3):
            saved = link.send(*self.args(pool), pin)
        self.assertEqual(saved["scope"]["offload"]["workerSha256"], f.worker)

    def test_cli_reports_waiting_without_contacting_other_platform(self):
        f = self.f
        path = f.out.parent / "workers.json"
        test_worker.private(path, runner.canonical(dict(version=1, workers=[
            dict(alias=self.wrong.alias, platform="macos", workerSha256=self.wrong.worker_sha256)])))
        options = ["--workers", str(path), "--platform", "linux", "--operator", str(f.host.root),
                   "--recipe", str(f.job.recipe), "--repo", str(f.job.repo), "--head", f.job.head,
                   "--ticket", f.job.ticket, "--folder", str(f.out), "--until", str(f.until)]
        with patch.object(sys, "argv", ["link.py", "plan", *options]), patch.object(sys, "stdout", io.StringIO()) as out:
            self.assertEqual(link.main(), 0)
            pin = json.loads(out.getvalue())["scopeSha256"]
        with patch.object(sys, "argv", ["link.py", "send", *options, "--scope", pin]), \
                patch.object(sys, "stdout", io.StringIO()) as out:
            self.assertEqual(link.main(), 1)
            self.assertEqual(json.loads(out.getvalue()), dict(status="waiting", reason="no_compatible_worker"))
        self.assertEqual(self.attempted, [])
        self.assertEqual(f.status()["status"], "missing")

    def test_approval_pins_whole_list_and_target_platform_before_connecting(self):
        pin = self.approve()
        for changed in (replace(self.pool, platform="macos"), replace(self.pool, peers=self.pool.peers[1:]),
                        replace(self.pool, peers=tuple(reversed(self.pool.peers)))):
            with self.assertRaisesRegex(runner.ReviewError, "different_proposal"):
                link.send(*self.args(changed), pin)
        self.assertEqual(self.attempted, [])

    def test_unknown_run_can_only_read_the_selected_receipt(self):
        f = self.f
        pin = self.approve()
        original = link._read

        def lost(proc, deadline):
            result = original(proc, deadline)
            if result.get("status") == "measured":
                raise OSError("reply lost")
            return result

        with patch.object(link, "_read", lost), self.assertRaises(runner.ReviewError):
            link.send(*self.args(), pin)
        saved = f.status()
        self.assertEqual(saved["status"], "unconfirmed")
        self.assertFalse(list(f.node.glob("*.admitted")))
        self.assertEqual(worker.status(self.other, saved["request"])["status"], "measured")
        self.attempted.clear()
        with self.assertRaises(runner.ReviewError):
            link.send(*self.args(), pin)
        self.assertEqual(self.attempted, [])
        with patch.object(link, "_write", wraps=link._write) as sent:
            result = link.recover(f.host, f.job, self.pool)
        self.assertEqual(result["status"], "applied")
        self.assertEqual(self.attempted, [self.second.alias])
        self.assertEqual(json.loads(sent.call_args.args[1]), dict(op="status", request=saved["request"]))
        self.assertEqual(sent.call_count, 1)
        self.assertEqual(len(list(self.other.glob("*.admitted"))), 1)

    def test_wrong_reported_platform_in_greeting_or_plan_never_runs(self):
        f = self.f
        read = link._read
        pin = self.approve()

        def hello(proc, deadline):
            answer = read(proc, deadline)
            answer["platform"] = "macos"
            return answer

        with patch.object(link, "_read", hello), patch.object(link, "_write") as sent:
            with self.assertRaisesRegex(runner.ReviewError, "workers_unavailable"):
                link.send(*self.args(), pin)
            sent.assert_not_called()
        self.assertEqual(f.status()["status"], "missing")

        def plan(proc, deadline):
            answer = read(proc, deadline)
            if "scope" in answer:
                answer["scope"]["platform"] = "macos"
                answer["scopeSha256"] = runner._digest(answer["scope"])
            return answer

        with patch.object(link, "_read", plan), self.assertRaisesRegex(runner.ReviewError, "wrong_worker_plan"):
            link.send(*self.args(), pin)
        self.assertEqual(f.status()["status"], "unconfirmed")
        self.assertFalse(list(self.other.glob("*.admitted")))
        self.assertFalse(list(f.node.glob("*.admitted")))


if __name__ == "__main__":
    unittest.main()
