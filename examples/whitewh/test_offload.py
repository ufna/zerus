"""A separate worker runs an immutable full suite without the operator directory."""
from copy import deepcopy
from dataclasses import replace
import json
import shutil
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import offload
import runner
import test_runner
import worker


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated worker")
class Offload(unittest.TestCase):
    def setUp(self):
        f = self.fixture = test_runner.Runner()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.host = f.host
        self.job = replace(f.job, base=None, full=True)
        self.until = int(time.time()) + 120
        self.out, self.inbox, self.node = (f.root.parent / n for n in ("sender", "recipient", "node"))
        for path in (self.out, self.inbox, self.node):
            path.mkdir(mode=0o700)
        test_runner.resource_pool(self.node)
        self.worker = worker.identity(self.node)
        self.args = self.host, self.job, self.worker, self.until, self.out

    def send(self):
        approval = offload.plan(*self.args)[0]["scopeSha256"]
        self.assertEqual(list(self.out.iterdir()), [])
        req = offload.issue(*self.args, approval)
        self.assertEqual(req["suites"], ["unit", "docs"])
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), ["request.json", "source.tar"])
        self.assertNotIn(str(self.fixture.root.parent), json.dumps(req))
        self.assertNotIn(self.job.ticket, json.dumps(req))
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "unconfirmed")
        self.request = req
        for path in self.out.iterdir():
            shutil.copy(path, self.inbox / path.name)
        recipe = self.fixture.root.parent / "approved-local.json"
        shutil.copy(self.job.recipe, recipe)
        self.work = worker.Job(self.node, self.inbox / "request.json", self.inbox / "source.tar", recipe)
        self.scope = worker.plan(self.work)["scopeSha256"]
        self.result = worker.run(self.work, self.scope)
        self.proof = worker.status(self.node, req["request"])["evidenceSha256"]

    def accept(self):
        return offload.settle(self.host, self.job, self.result, self.scope, self.proof)

    def settlement_command(self):
        reply = self.out / "worker-result.json"
        reply.write_text(json.dumps(self.result))
        reply.chmod(0o600)
        return [sys.executable, "-IB", offload.__file__, "settle", "--operator", self.host.root,
                "--ticket", self.job.ticket, "--repo", self.job.repo, "--head", self.job.head,
                "--recipe", self.job.recipe, "--receipt", reply, "--worker-scope", self.scope, "--evidence"]

    def test_isolated_cli_delivery_and_read_only_duplicate(self):
        self.send()
        cmd = self.settlement_command()
        wrong = subprocess.run(cmd + ["1" * 64], capture_output=True)
        self.assertEqual(wrong.returncode, 2)
        self.assertEqual(json.loads(wrong.stderr), {"error": "inspect_original_ticket"})
        record = json.loads(subprocess.check_output(cmd + [self.proof]))
        self.assertEqual(record["status"], "applied")
        self.assertEqual(record["receipt"]["verdict"], "pass")
        self.assertEqual(record["receipt"]["offload"]["evidenceSha256"], self.proof)
        with patch.object(self.host, "notify", side_effect=AssertionError):
            self.assertEqual(self.accept(), record)
        self.assertTrue(runner.verified(self.host, self.job.ticket)["full"])
        self.assertEqual(self.fixture.fixture.advance("done")["completed"], 1)

    def test_reject_substitutions_and_revocation(self):
        self.send()
        good = self.result
        for key in ("workerSha256", "workerScopeSha256", "request", "steps"):
            self.result = deepcopy(good)
            self.result["receipt"][key] = "f" * 64
            self.proof = self.result["evidenceSha256"] = worker._digest(self.result["receipt"])
            with self.assertRaises(runner.ReviewError):
                self.accept()
        self.result = good
        self.proof = good["evidenceSha256"]
        self.host.revoke()
        with self.assertRaises((runner.ReviewError, ValueError, RuntimeError)):
            self.accept()
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "unconfirmed")

    def test_failure_does_not_authorize_landing(self):
        self.fixture.spec["suites"][-1]["stdoutSha256"] = "0" * 64
        self.fixture.save()
        self.send()
        record = self.accept()
        self.assertEqual(record["receipt"]["verdict"], "fail")
        repeated = subprocess.run(self.settlement_command() + [self.proof], capture_output=True)
        self.assertEqual(repeated.returncode, 1)
        self.assertEqual(json.loads(repeated.stdout), record)
        with self.assertRaises(runner.ReviewError):
            runner.verified(self.host, self.job.ticket)

    def test_local_execution_never_replaces_dispatched_ticket(self):
        self.send()
        with self.assertRaisesRegex(runner.ReviewError, "already_reserved"):
            runner.run(self.host, self.job, runner.plan(self.host, self.job)["scopeSha256"])
        with self.assertRaises(runner.ReviewError):
            offload.plan(*self.args)
        with patch.object(self.host, "notify", side_effect=OSError):
            with self.assertRaises(OSError):
                self.accept()
        self.assertEqual(self.accept()["status"], "unconfirmed")
        # A lost notification before admission stays unconfirmed. This is
        # different from a lost reply *after* a recorded notification.
        self.assertEqual(runner.recover(self.host, self.job.ticket)["status"], "unconfirmed")

    def test_lost_reply_after_worker_pass_queries_only_the_original_outcome(self):
        self.send()
        fixture = self.fixture.fixture
        invoke = fixture.invoke

        def lost(*args):
            invoke(*args)
            raise test_runner.fixtures.LostReply()

        with patch.object(self.host, "_worker", fixture.worker):
            with patch.object(fixture, "invoke", lost), self.assertRaises(test_runner.fixtures.LostReply):
                self.accept()
            self.assertEqual(self.accept()["status"], "unknown")
            with patch.object(runner.sandbox, "execute", side_effect=AssertionError):
                self.assertEqual(runner.recover(self.host, self.job.ticket)["status"], "applied")
                self.assertEqual(self.accept()["status"], "applied")
        self.assertEqual(fixture.invocations, ["notify", "outcome"])

    def test_expiry_inside_reservation_prevents_request_publication(self):
        approval = offload.plan(*self.args)[0]["scopeSha256"]
        reserve = runner._reserve

        def expired(*args):
            with patch.object(self.host, "_until", 0):
                return reserve(*args)

        with patch.object(runner, "_reserve", expired), self.assertRaises(runner.ReviewError):
            offload.issue(*self.args, approval)
        self.assertFalse((self.out / "request.json").exists())
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "missing")

    def test_revoke_after_reservation_stops_publication_and_keeps_ticket_spent(self):
        approval = offload.plan(*self.args)[0]["scopeSha256"]
        reserve = runner._reserve

        def closed(*args):
            receipt = reserve(*args)
            self.host.revoke()
            return receipt

        with patch.object(runner, "_reserve", closed), self.assertRaises((runner.ReviewError, RuntimeError)):
            offload.issue(*self.args, approval)
        self.assertFalse((self.out / "request.json").exists())
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "unconfirmed")
        with self.assertRaisesRegex(runner.ReviewError, "already_reserved"):
            offload.plan(*self.args[:-1], self.inbox)
        self.assertFalse(list(self.inbox.iterdir()))

    def test_controller_never_requires_the_workers_compiler(self):
        with patch.object(runner.sandbox, "toolchain", side_effect=AssertionError):
            proposal = offload.plan(*self.args)[0]
            req = offload.issue(*self.args, proposal["scopeSha256"])
        self.assertEqual(req["suites"], ["unit", "docs"])

    def test_substituted_outbox_refuses_before_reservation(self):
        approval = offload.plan(*self.args)[0]["scopeSha256"]
        check = runner._check_inputs

        def changed(*args, **kwargs):
            check(*args, **kwargs)
            (self.out / "source.tar").write_bytes(b"changed")

        with patch.object(runner, "_check_inputs", changed), self.assertRaisesRegex(runner.ReviewError,
                                                                                    "changed_transfer"):
            offload.issue(*self.args, approval)
        self.assertFalse((self.out / "request.json").exists())
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "missing")

    def test_changed_checkout_or_expiry(self):
        self.send()
        with patch.object(self.host, "_until", 0), self.assertRaises((runner.ReviewError, RuntimeError)):
            self.accept()
        (self.job.repo / "later").write_text("new file")
        self.fixture.commit()
        with self.assertRaises(runner.ReviewError):
            self.accept()
        self.assertEqual(runner.status(self.host.root, self.job.ticket)["status"], "unconfirmed")
