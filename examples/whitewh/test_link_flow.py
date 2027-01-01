"""Real stdio worker and isolated build gate. No SSH, credentials or live sessions."""
import json
from pathlib import Path
import shutil
import sys
import unittest
from unittest.mock import patch

import link
import runner
import test_offload
import test_runner
import worker


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated worker")
class LinkFlow(unittest.TestCase):
    def setUp(self):
        test_offload.Offload.setUp(self)
        # Give the endpoint its own private copy of the kit and recipe.
        root = Path(__file__).resolve().parents[2]
        for folder in ("examples/whitewh", "examples/provider-build", "examples/revision-desk",
                       "scripts/extensions/provider_lab"):
            target = self.inbox
            for name in Path(folder).parts:
                target /= name
                target.mkdir(mode=0o700, exist_ok=True)
            for script in (root / folder).glob("*.py"):
                if not script.name.startswith("test_"):
                    shutil.copyfile(script, target / script.name)
        self.endpoint = self.inbox / "examples/whitewh/worker_link.py"
        self.bind_recipe(self.job.recipe.read_bytes())
        self.peer = link.Peer("buildbox", self.worker)
        self.args = self.host, self.job, self.peer, self.until, self.out
        command = patch.object(link, "_argv", return_value=[sys.executable, "-IB", str(self.endpoint)])
        command.start()
        self.addCleanup(command.stop)
        launch = patch.object(link, "_channel", wraps=link._channel)
        self.launch = launch.start()
        self.addCleanup(launch.stop)

    def bind_recipe(self, data):
        recipe = self.inbox / "worker-recipe.json"
        recipe.write_bytes(data)
        recipe.chmod(0o600)
        config = self.endpoint.with_name("worker-link.json")
        config.write_bytes(runner.canonical(dict(version=1, root=str(self.node), recipe=str(recipe),
                                                 recipeSha256=runner._sha(data), slots=1, wait=0)))
        config.chmod(0o600)

    def status(self):
        return runner.status(self.host.root, self.job.ticket)

    def approval(self):
        proposed = link.plan(*self.args)
        self.launch.assert_not_called()
        self.assertEqual(self.status()["status"], "missing")
        self.assertEqual(list(self.out.iterdir()), [])
        self.assertEqual(proposed["scopeSha256"], runner._digest(proposed["scope"]))
        return proposed["scopeSha256"]

    def test_concurrent_pump_while_publishing_request_and_approving_transfer(self):
        pin = self.approval()
        with test_runner.fixtures.concurrent_pump(self.host, "whitewh_runs", writes=(1, 2, 3)) as delayed:
            record = link.send(*self.args, pin)
        self.assertEqual(delayed, {1, 2, 3, "notify"})
        self.assertEqual(record["status"], "applied")
        self.assertEqual(record["receipt"]["verdict"], "pass")
        self.assertEqual(self.status(), record)

    def test_send_and_recover_one_build(self):
        record = link.send(*self.args, self.approval())
        self.assertEqual(record["status"], "applied")
        self.assertEqual(record["receipt"]["verdict"], "pass")
        self.assertEqual(self.status(), record)
        result = worker.status(self.node, record["request"])
        request = result["receipt"]["request"]
        self.assertEqual(request["workerSha256"], self.worker)
        self.assertEqual(request["suites"], ["unit", "docs"])
        self.assertNotIn(self.job.ticket, json.dumps(result))
        self.assertNotIn(str(self.host.root), json.dumps(result))
        self.assertEqual(record["receipt"]["offload"]["evidenceSha256"], result["evidenceSha256"])
        self.assertTrue(runner.verified(self.host, self.job.ticket)["full"])
        self.launch.reset_mock()
        with patch.object(self.host, "notify", side_effect=AssertionError):
            self.assertEqual(link.recover(self.host, self.job, self.peer), record)
        self.launch.assert_not_called()
        self.assertEqual(self.fixture.fixture.advance("done")["completed"], 1)

    def test_failed_measurement_cannot_pass_the_gate(self):
        self.fixture.spec["suites"][-1]["stdoutSha256"] = "0" * 64
        self.fixture.save()
        self.bind_recipe(self.job.recipe.read_bytes())
        record = link.send(*self.args, self.approval())
        self.assertEqual((record["status"], record["receipt"]["verdict"]), ("applied", "fail"))
        with self.assertRaises(runner.ReviewError):
            runner.verified(self.host, self.job.ticket)

    def reject_greeting(self):
        expected = self.approval()
        with patch.object(link, "_write", wraps=link._write) as writes:
            with self.assertRaises(runner.ReviewError):
                link.send(*self.args, expected)
            writes.assert_not_called()
        self.assertTrue(self.launch.called)
        self.assertEqual(self.status()["status"], "missing")
        self.assertEqual(list(self.out.iterdir()), [])
        self.assertEqual(list(self.node.glob("*.admitted")), [])

    def test_wrong_worker_refuses_before_source(self):
        self.args = self.host, self.job, link.Peer("buildbox", "1" * 64), self.until, self.out
        self.reject_greeting()

    def test_wrong_recipe_refuses_before_source(self):
        # Valid worker policy, different from the one reviewed by the operator.
        self.bind_recipe(runner.canonical(dict(self.fixture.spec, buildCacheSeconds=0)))
        self.reject_greeting()

    def lose_reply(self):
        expected = self.approval()
        receive = link._read

        def drop_result(process, deadline):
            answer = receive(process, deadline)
            if answer.get("status") == "measured":
                # The worker has committed its receipt and exited. Lose only
                # the final response before the controller can consume it.
                self.assertEqual(process.wait(timeout=10), 0)
                raise OSError("lost response")
            return answer

        with patch.object(link, "_read", drop_result), self.assertRaises(runner.ReviewError):
            link.send(*self.args, expected)
        self.launch.reset_mock()
        saved = self.status()
        self.assertEqual(saved["status"], "unconfirmed")
        self.assertNotIn("receipt", saved)
        self.assertEqual(worker.status(self.node, saved["request"])["status"], "measured")
        return saved

    def test_lost_worker_reply_recovers_without_running_again(self):
        saved = self.lose_reply()
        key = saved["request"]
        proof = worker.status(self.node, key)["evidenceSha256"]
        with self.assertRaises(runner.ReviewError):
            link.send(*self.args, saved["scopeSha256"])
        fresh = self.out.with_name("another-sender")
        fresh.mkdir(mode=0o700)
        with self.assertRaises(runner.ReviewError):
            link.plan(self.host, self.job, self.peer, self.until, fresh)
        self.assertFalse(list(fresh.iterdir()))
        self.launch.assert_not_called()
        with patch.object(link, "_write", wraps=link._write) as writes:
            record = link.recover(self.host, self.job, self.peer)
        wire = b"".join(call.args[1] for call in writes.call_args_list)
        self.assertEqual(json.loads(wire), {"op": "status", "request": key})
        self.assertEqual((record["request"], record["status"]), (key, "applied"))
        self.assertEqual(record["receipt"]["offload"]["evidenceSha256"], proof)
        self.assertEqual([p.stem for p in self.node.glob("*.admitted")], [key])
        self.assertEqual(self.fixture.fixture.advance("done")["completed"], 1)

    def test_worker_admission_without_result_never_allows_another_run(self):
        saved = self.lose_reply()
        key = saved["request"]
        # Model a worker that stopped after admission and before publishing evidence.
        (self.node / (key + ".result")).rename(self.inbox / "withheld.result")
        self.assertEqual(worker.status(self.node, key), {"status": "unknown"})
        with patch.object(self.host, "notify", side_effect=AssertionError), \
                patch.object(link, "_write", wraps=link._write) as writes:
            with self.assertRaises(runner.ReviewError):
                link.recover(self.host, self.job, self.peer)
        wire = b"".join(call.args[1] for call in writes.call_args_list)
        self.assertEqual(json.loads(wire), {"op": "status", "request": key})
        self.assertEqual(self.status(), saved)
        self.assertEqual(worker.status(self.node, key), {"status": "unknown"})

    def test_changed_scope_or_expired_authority_stops_before_launch(self):
        expected = self.approval()
        for peer in (link.Peer("otherbox", self.worker), link.Peer("buildbox", self.worker, slots=2),
                     link.Peer("buildbox", self.worker, wait=1)):
            with self.subTest(peer=peer), self.assertRaises(runner.ReviewError):
                link.send(self.host, self.job, peer, self.until, self.out, expected)
        with patch.object(self.host, "_until", 0), self.assertRaises(runner.ReviewError):
            link.send(*self.args, expected)
        self.launch.assert_not_called()
        self.assertEqual(self.status()["status"], "missing")

    def test_revoke_blocks_send(self):
        expected = self.approval()
        self.host.revoke()
        with self.assertRaises(runner.ReviewError):
            link.send(*self.args, expected)
        self.launch.assert_not_called()
        self.assertEqual(self.status()["status"], "missing")
        self.assertFalse(list(self.out.iterdir()))

    def test_revoke_after_reservation_stops_transfer_and_keeps_ticket_spent(self):
        expected = self.approval()
        original = link.offload.issue

        def revoke(*args, **kwargs):
            request = original(*args, **kwargs)
            self.host.revoke()
            return request

        with patch.object(link.offload, "issue", revoke), patch.object(link, "_write", wraps=link._write) as writes:
            with self.assertRaises(runner.ReviewError):
                link.send(*self.args, expected)
            writes.assert_not_called()
        saved = self.status()
        self.assertEqual(saved["status"], "unconfirmed")
        self.assertEqual(worker.status(self.node, saved["request"]), {"status": "missing"})
        self.launch.reset_mock()
        with self.assertRaises(runner.ReviewError):
            link.recover(self.host, self.job, self.peer)
        self.launch.assert_not_called()
        self.assertEqual(self.status(), saved)

    def test_recovery_requires_original_peer_and_live_authority(self):
        saved = self.lose_reply()
        with patch.object(self.host, "notify", side_effect=AssertionError):
            with self.assertRaises(runner.ReviewError):
                link.recover(self.host, self.job, link.Peer("otherbox", self.worker))
            self.host.revoke()
            with self.assertRaises(runner.ReviewError):
                link.recover(self.host, self.job, self.peer)
        self.launch.assert_not_called()
        self.assertEqual(self.status(), saved)
