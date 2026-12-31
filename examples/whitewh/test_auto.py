"""Run a private coordinator, real Git and measured builds with scripted session owners."""

import json
from contextlib import contextmanager
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import auto
import control
import runner
import test_control
import test_runner


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Follow(unittest.TestCase):
    def setUp(self):
        self.cli = test_control.Control()
        self.addCleanup(self.cli.doCleanups)
        self.cli.setUp()
        build = self.build = test_runner.Runner()
        self.addCleanup(build.doCleanups)
        build.setUp()
        self.cli.install()
        click = self.cli.click
        click("add", "Test the selected change")
        click("open", "1")
        click("pipeline", "release")
        click("home")
        click("approve")
        self.saved = self.cli.root / "build-1-1"
        self.opts = self.cli.args("plan", "--repo", build.repo, "--head", build.head, "--recipe", build.recipe,
                                  "--build-file", self.saved,
                                  "--task", 1, "--attempt", 1, "--until", int(time.time()) + 240)
        waits = patch.object(control, "wait_cycle", return_value=None)
        waits.start()
        self.addCleanup(waits.stop)

    def plan(self, *args):
        return auto.execute(auto.parse([*self.opts, *args]))["scopeSha256"]

    def follow(self, pin, *args):
        return auto.execute(auto.parse(["watch", *self.opts[1:], *args, "--scope", pin]))

    def test_isolated_invocation_and_no_dispatch_before_review(self):
        owner_calls = self.cli.calls.copy()
        digest = self.plan("--full")
        raw = subprocess.check_output([sys.executable, "-IB", auto.__file__, *self.opts, "--full"],
                                      cwd=self.cli.root, timeout=10)
        plan = json.loads(raw)
        self.assertEqual(digest, plan["scopeSha256"])
        self.assertEqual(plan["scope"]["task"]["text"], "Test the selected change")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(digest, "--base", self.build.fixture.head)
        self.build.spec["suites"][0]["seconds"] += 1
        self.build.save()
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(digest, "--full")
        self.assertEqual(self.cli.calls, owner_calls)
        self.assertFalse(self.cli.messages)

    def test_wrong_attempt_and_inactive_operator(self):
        pin = self.plan("--full")
        self.opts[self.opts.index("--attempt") + 1] = "2"
        with self.assertRaisesRegex(control.Refused, "inactive_attempt"):
            self.plan("--full")
        self.cli.cli("revoke")
        with self.assertRaises(control.Refused):
            self.follow(pin, "--full")
        self.assertFalse(self.cli.messages)

    def test_changed_recipe_while_awaiting_gate(self):
        pin = self.plan("--full")
        original = auto.watch

        def change(*args):
            report = original(*args)
            self.build.spec["suites"][0]["seconds"] += 1
            self.build.save()
            return report

        with patch.object(auto, "watch", change), patch.object(runner, "run") as run:
            with self.assertRaisesRegex(control.Refused, "changed_plan"):
                self.follow(pin, "--full")
            run.assert_not_called()
        self.assertEqual(self.cli.cli("run")["status"], "build")

    def test_unknown_paths_or_no_test_before_start(self):
        for path in ("../src/", "other/missing", ""):
            with self.assertRaises(runner.ReviewError):
                self.plan("--base", self.build.head, "--path", path)
        self.assertFalse(self.cli.messages)

    def test_existing_recovery_file_refuses_before_work(self):
        pin = self.plan("--full")
        self.saved.write_text("kept")
        with self.assertRaisesRegex(control.Refused, "occupied_path"):
            self.follow(pin, "--full")
        self.assertEqual(self.saved.read_text(), "kept")
        self.assertFalse(self.cli.messages)

    @test_runner.isolated
    def test_lost_build_response_after_gate_can_be_queried(self):
        pin = self.plan("--full")
        notify = control.session_host.Host.notify

        def lose(host, request, payload):
            self.assertEqual(self.saved.stat().st_mode & 0o777, 0o600)
            self.assertEqual(self.saved.read_text().strip(), payload.split()[0])
            notify(host, request, payload)
            raise OSError("lost")

        with patch.object(control.session_host.Host, "notify", lose), self.assertRaises(OSError):
            self.follow(pin, "--full")
        result = runner.status(self.cli.operator, self.saved.read_text().strip())
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["receipt"]["verdict"], "pass")

    def pool(self):
        pool = self.cli.root / "shared"
        pool.mkdir(mode=0o700)
        (pool / "capacity").write_bytes(b"2\n")
        (pool / "capacity").chmod(0o600)
        return str(pool)

    @test_runner.isolated
    def test_revoke_after_queue_wait_stops_before_reservation(self):
        args = ["--full", "--pool", self.pool()]
        pin = self.plan(*args)
        original = runner.slots

        @contextmanager
        def acquire(*a, **kw):
            with original(*a, **kw) as lease:
                self.cli.cli("revoke")
                yield lease

        with patch.object(runner, "slots", acquire), patch.object(runner, "_reserve") as reserve:
            with self.assertRaises((runner.ReviewError, control.Refused)):
                self.follow(pin, *args)
            reserve.assert_not_called()
        self.assertEqual(self.cli.cli("status")["status"], "revoked")

    @test_runner.isolated
    def test_new_change_in_allowed_directory_during_wait(self):
        (self.build.repo / "src/second").write_text("initial")
        self.build.commit()
        self.opts[self.opts.index("--head") + 1] = self.build.head
        args = ["--base", self.build.head, "--path", "src/", "--pool", self.pool()]
        pin = self.plan(*args)
        (self.build.repo / "src/input.txt").write_text("43")
        original = runner.slots

        @contextmanager
        def acquire(*a, **kw):
            with original(*a, **kw) as lease:
                (self.build.repo / "src/second").write_text("another change")
                yield lease

        with patch.object(runner, "slots", acquire), patch.object(runner, "_reserve") as reserve:
            with self.assertRaises((runner.ReviewError, control.Refused)):
                self.follow(pin, *args)
            reserve.assert_not_called()
        self.assertEqual(self.cli.cli("run")["status"], "build")

    @test_runner.isolated
    def test_full_build_lead_and_no_second_build(self):
        pin = self.plan("--full")
        result = self.follow(pin, "--full")
        self.assertEqual(result["session"]["stop"], "done")
        self.assertEqual(result["build"]["verdict"], "pass")
        self.assertEqual(result["build"]["suites"], 2)
        self.assertEqual(len(self.cli.messages), 3)
        self.assertNotIn("ticket", str(result))
        with self.assertRaises(control.Refused):
            self.follow(pin, "--full")
        self.assertEqual(len(self.cli.messages), 3)

    @test_runner.isolated
    def test_changes_after_plan_and_unrelated_broken_file(self):
        args = ["--base", self.build.head, "--path", "src/", "--pool", self.pool(), "--slots", "2"]
        pin = self.plan(*args)
        (self.build.repo / "other/half.txt").write_bytes(b"unfinished")
        (self.build.repo / "src/input.txt").write_bytes(b"43")
        result = self.follow(pin, *args)
        self.assertEqual(result["session"]["stop"], "build_failed")
        self.assertEqual(result["build"]["selected"], 1)
        self.assertEqual(result["build"]["suites"], 1)
        self.assertEqual(len(self.cli.messages), 2)
        # No authority to measure another attempt after a failed build.
        with self.assertRaisesRegex(control.Refused, "inactive_attempt"):
            self.follow(pin, *args)
