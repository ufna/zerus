"""Use the real coordinator and isolated guest with a scripted session owner."""

from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import control
import intake
import stream_service as service
import test_control


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Linux source operator with Bubblewrap")
class StreamService(unittest.TestCase):
    def setUp(self):
        self.cli = test_control.Control()
        self.addCleanup(self.cli.doCleanups)
        self.cli.setUp()
        self.cli.open_free()
        self.generation = self.cli.cli("status")["generation"]
        self.until = int(time.time()) + 120
        self.pin = self.call("plan")["scopeSha256"]

    def arguments(self, action, *, generation=None, until=None, scope=None, revision=None):
        args = self.cli.args(action, "--generation", generation or self.generation)
        if action in ("plan", "serve"):
            args.extend(["--until", str(until or self.until)])
        if action != "plan":
            args.extend(["--scope", scope or self.pin])
        if revision is not None:
            args.extend(["--revision", str(revision)])
        return args

    def call(self, action, **kw):
        result = service.execute(service.parse(self.arguments(action, **kw)))
        self.assertLess(len(control.encode(result)), control.LIMIT)
        for secret in self.cli.secrets:
            self.assertNotIn(secret, str(result))
        return result

    def refused(self, code, action, **kw):
        with self.assertRaisesRegex(control.Refused, code):
            self.call(action, **kw)

    def wait(self, state, timeout=12):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            snapshot = service.execute(service.parse(self.cli.args("status", "--generation", self.generation)))
            if snapshot.get("scopeSha256") == self.pin and snapshot["status"] == state:
                return snapshot
            time.sleep(.05)
        self.fail(f"Expected {state}, got {snapshot}")

    @contextmanager
    def detached(self):
        cmd = [sys.executable, "-IB", service.__file__, *self.arguments("serve")]
        with subprocess.Popen(cmd, cwd=self.cli.root, start_new_session=True,
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL) as child:
            try:
                self.wait("running")
                yield child
            finally:
                if child.poll() is None:
                    child.terminate()
                    child.wait(timeout=10)

    def test_detached_controls_keep_the_lease_and_do_not_take_a_view_offer(self):
        plan = json.loads(subprocess.check_output(
            [sys.executable, "-IB", service.__file__, *self.arguments("plan")],
            cwd=self.cli.root, timeout=10))
        self.assertEqual(plan["scopeSha256"], self.pin)
        self.assertEqual(plan["scope"]["work"], "all-approved")
        self.assertEqual(self.call("status")["status"], "absent")
        with self.detached() as child:
            self.assertEqual(os.getsid(child.pid), child.pid)
            self.refused("coordinator_busy", "serve")
            self.refused("coordinator_busy", "recover")
            self.refused("wrong_service", "stop", scope="a" * 64, revision=0)
            self.refused("wrong_generation", "pause", generation=test_control.ident(), revision=0)
            self.assertEqual(self.call("pause", revision=0)["requested"], "pause")
            paused = self.wait("paused")
            self.assertEqual(paused["revision"], 1)
            for args in (["run"], ["watch", "--seconds", 1]):
                self.assertEqual(self.cli.cli(*args, fail=True), dict(error="coordinator_busy"))
            offer = self.cli.offer()
            self.refused("stale_revision", "resume", revision=0)
            self.assertEqual(self.cli.cli("command", "--id", "phases", "--offer", offer),
                             dict(status="applied"))
            self.assertEqual(self.call("resume", revision=1)["requested"], "run")
            self.wait("running")
            self.refused("stale_revision", "pause", revision=0)
            self.assertEqual(self.call("stop", revision=2)["requested"], "stop")
            self.assertEqual(child.wait(timeout=10), 0)
        final = self.call("status")
        self.assertEqual((final["status"], final["progress"]["stop"]), ("finished", "stop"))
        self.refused("different_proposal", "serve")
        self.assertEqual(self.cli.cli("run")["status"], "open")
        self.assertEqual(self.cli.cli("status")["status"], "active")

    def test_recover_crash_retires_one_launch_without_pumping_or_restarting(self):
        crash = """
import os, sys
sys.path.insert(0, sys.argv[1])
import control, stream_service
control.wait_cycle = lambda *_: os._exit(43)
raise SystemExit(stream_service.main(sys.argv[2:]))
"""
        child = subprocess.run([sys.executable, "-IB", "-c", crash, Path(service.__file__).parent,
                                *self.arguments("serve")], cwd=self.cli.root, start_new_session=True,
                               timeout=15, capture_output=True)
        self.assertEqual((child.returncode, child.stdout, child.stderr), (43, b"", b""))
        self.assertEqual(self.call("status")["status"], "unknown")
        self.refused("check_previous_service", "plan")
        self.refused("not_running", "resume", revision=0)
        with control.coordinator(self.cli.operator / "operator.db"):
            self.assertEqual(self.call("status")["status"], "unknown")
            self.refused("coordinator_busy", "recover")
        self.refused("wrong_service", "recover", scope="b" * 64)
        for _ in range(2):
            self.assertEqual(self.call("recover")["status"], "interrupted")
        self.refused("different_proposal", "serve")
        previous = self.pin
        self.pin = self.call("plan")["scopeSha256"]
        self.assertNotEqual(self.pin, previous)
        with self.detached() as child:
            self.refused("wrong_service", "stop", scope=previous, revision=0)
            self.call("pause", revision=0)
            self.wait("paused")
            child.send_signal(signal.SIGTERM)
            self.assertEqual(child.wait(timeout=10), 0)
        self.assertEqual(self.call("status")["progress"]["stop"], "signal")
        self.assertEqual(self.cli.calls, ["version", "--describe", "authorize"])

    def test_scope_and_expiry_rechecked_before_admission(self):
        self.refused("different_proposal", "serve", until=self.until - 1)
        self.refused("wrong_generation", "serve", generation=test_control.ident())
        self.refused("invalid_deadline", "plan", until=self.cli.scope["expires"] + 1)
        self.refused("invalid_deadline", "serve", until=int(time.time()) - 1)
        self.refused("invalid_scope", "serve", scope="wrong")
        self.cli.click("phases")
        self.cli.click("close")
        self.refused("need_open_free_phase", "serve")
        self.assertEqual(self.call("status")["status"], "absent")
        self.assertEqual(self.cli.calls, ["version", "--describe", "authorize"])

    def test_same_generation_copy_and_redirected_lease_cannot_claim_a_run(self):
        lease = self.cli.operator / "stream.lease"
        lease.symlink_to(self.cli.config)
        original = self.cli.config.read_bytes()
        with self.assertRaises(OSError):
            self.call("serve")
        self.assertEqual(self.cli.config.read_bytes(), original)
        lease.unlink()
        database = self.cli.operator / "operator.db"
        copy = self.cli.operator / "fixture.db"
        copy.touch(mode=0o600)
        copy.write_bytes(database.read_bytes())
        copy.replace(database)
        self.refused("different_proposal", "serve")
        self.assertEqual(self.call("status")["status"], "absent")
        self.assertEqual(self.cli.calls, ["version", "--describe", "authorize"])

    def test_interrupted_predecessor_cannot_block_or_control_a_new_generation(self):
        with patch.object(control, "wait_cycle", side_effect=OSError), self.assertRaises(OSError):
            self.call("serve")
        previous, old_pin = self.generation, self.pin
        self.assertEqual(self.call("status")["status"], "unknown")
        # Model a successor with a fresh operator approval on the same store.
        with closing(control.OperatorHost(self.cli.operator, cli="/usr/bin/false")) as host, host.db:
            row = control.operator(host)
            host.generation = self.generation = test_control.ident()
            host.db.execute("UPDATE installation SET generation=?", (self.generation,))
            binding = control.binding(host, row["cli"], row["cli_sha"], row["scope_sha"])
            host.db.execute("UPDATE whitewh_control SET generation=?,binding=?", (self.generation, binding))
        self.refused("wrong_generation", "recover", generation=previous)
        self.refused("wrong_service", "recover")
        self.assertEqual(self.call("status")["status"], "absent")
        self.pin = self.call("plan")["scopeSha256"]
        self.assertNotEqual(self.pin, old_pin)
        with service.lease(self.cli.operator):
            self.refused("coordinator_busy", "serve")

        def finish(*_):
            self.refused("wrong_generation", "stop", generation=previous, scope=old_pin, revision=0)
            self.refused("wrong_service", "stop", scope=old_pin, revision=0)
            self.call("stop", revision=0)

        with patch.object(control, "wait_cycle", side_effect=finish):
            self.assertEqual(self.call("serve")["stop"], "stop")
        with closing(control.session_host._open(self.cli.operator)) as db, db:
            self.assertEqual(db.execute("SELECT count(*) FROM whitewh_stream").fetchone()[0], 1)
            db.execute("UPDATE whitewh_stream SET progress=zeroblob(?)", (service.MAX_PROGRESS + 1,))
        self.refused("oversize_progress", "status")

    def test_delayed_launch_uses_only_remaining_time_including_validation(self):
        clock = [time.monotonic()]
        original = control.executable

        def delayed(*args):
            clock[0] += 130
            return original(*args)

        with patch.object(time, "monotonic", side_effect=lambda: clock[0]), \
                patch.object(control, "executable", side_effect=delayed):
            self.refused("invalid_deadline", "serve")
        self.assertEqual(self.call("status")["status"], "absent")
        waits = []

        def wait(_, seconds):
            waits.append(seconds)
            clock[0] += seconds

        with patch.object(time, "monotonic", side_effect=lambda: clock[0]), \
                patch.object(time, "time", return_value=self.until - .5), \
                patch.object(control, "wait_cycle", side_effect=wait):
            self.assertEqual(self.call("serve")["stop"], "deadline")
        self.assertEqual(waits, [.5])

    def urgent(self):
        with closing(control.OperatorHost(self.cli.operator, cli="/usr/bin/false")) as host:
            digest = intake.plan(host, "Check alarm", 1, self.until)
            monitor = intake.Watch(host, digest)
            self.cli.secrets.append(monitor.key)
            request = dict(key=monitor.key, request=secrets.token_hex(16))
            for _ in range(2):
                self.assertEqual(monitor.submit(request), {"status": "applied"})

    def test_paused_intake_is_dispatched_once_after_resume_then_closure_drains(self):
        cycles = 0

        def wait(*_):
            nonlocal cycles
            cycles += 1
            self.assertLess(cycles, 24)
            if cycles == 1:
                self.call("pause", revision=0)
            if cycles == 2:
                self.assertEqual(self.call("status")["status"], "paused")
                self.urgent()
            if cycles == 3:
                self.assertNotIn("start", self.cli.calls)
                self.call("resume", revision=1)
            if self.cli.calls.count("receipt") == 2:
                self.cli.click("phases")
                self.cli.click("close")

        with patch.object(control, "wait_cycle", side_effect=wait):
            report = self.call("serve")
        self.assertEqual((report["stop"], report["completed"], report["total"]), ("done", 1, 1))
        self.assertEqual(self.cli.messages, ["codex/fixture/member2", "codex/fixture/member4"])
        self.assertEqual(self.call("status")["progress"]["effects"], 4)

    def test_uncertain_delivery_survives_service_interruption_without_resend(self):
        self.urgent()
        self.cli.failure = "send"

        def interrupt(*_):
            if "send" in self.cli.calls:
                raise OSError("fixture process interrupted")

        with patch.object(control, "wait_cycle", side_effect=interrupt), self.assertRaises(OSError):
            self.call("serve")
        self.assertEqual(self.call("status")["status"], "unknown")
        before = self.cli.calls.copy()
        self.assertEqual(self.call("recover")["status"], "interrupted")
        self.assertEqual(self.cli.calls, before)
        self.pin = self.call("plan")["scopeSha256"]

        def stop(*_):
            self.call("stop", revision=0)

        with patch.object(control, "wait_cycle", side_effect=stop):
            self.assertEqual(self.call("serve")["stop"], "stop")
        self.assertEqual(self.cli.calls.count("send"), 1)
        self.assertIn("action", self.cli.calls)
        self.assertEqual(self.cli.cli("audit")["rows"][-1]["state"], "unknown")

    def test_deadline_and_revocation_still_apply_while_paused(self):
        for reason in ("deadline", "inactive"):
            clock = [time.monotonic()]
            self.pin = self.call("plan")["scopeSha256"]

            def wait(*_):
                if self.call("status")["status"] == "running":
                    self.call("pause", revision=0)
                elif reason == "deadline":
                    clock[0] += 130
                else:
                    self.cli.cli("revoke")

            with patch.object(time, "monotonic", side_effect=lambda: clock[0]), \
                    patch.object(control, "wait_cycle", side_effect=wait):
                self.assertEqual(self.call("serve")["stop"], reason)
        self.assertEqual(self.cli.cli("status")["status"], "revoked")


if __name__ == "__main__":
    unittest.main()
