"""Single-use Build grants on a real private operator and disposable Git repository."""

import json
import sqlite3
import subprocess
import sys
import time
import unittest
from contextlib import closing
from unittest.mock import patch

import auto
import control
import runner
import test_auto
import test_runner


class Boundaries(unittest.TestCase):
    def test_policy_requires_full_and_refuses_other_operations(self):
        args = ["policy-plan", "--operator", "/example/operator", "--repo", "/example/repo",
                "--head", "a" * 40, "--recipe", "/example/build", "--pair", "4:1", "--until", "1234"]
        for extra in ([], ["--full", "--path", "changed"], ["--base", "a" * 40], ["--full", "--prior", "x"]):
            with self.assertRaisesRegex(control.Refused, "invalid_arguments"):
                auto.parse(args + extra)
        task = dict(n=4, ordinal=1, phase=1, state="queued", index=0, pipeline="manual", text="Four")
        for stage in ("land", "command"):
            team = dict(paused=False, error="", phases=[dict(released=True)],
                        catalog={"manual": ["review", "build", stage]})
            with self.assertRaisesRegex(control.Refused, "unsupported_policy_task"):
                auto.policy_assignment(team, task, 4, 1)


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class BuildPolicy(unittest.TestCase):
    def setUp(self):
        case = test_auto.Follow()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.cli, self.build = case.cli, case.build
        self.root = ["--operator", str(self.cli.operator)]
        self.until = int(time.time()) + 240
        self.options = ["--repo", str(self.build.repo), "--head", self.build.head,
                        "--recipe", str(self.build.recipe), "--full", "--until", str(self.until),
                        "--pair", "1:1"]

    def call(self, action, *, external=False, pin=None):
        args = ["policy-" + action, *self.root]
        if action in ("plan", "enable"):
            args.extend(self.options)
        if action != "plan":
            args.extend(["--scope", pin or self.pin])
        if external:
            data = subprocess.check_output([sys.executable, "-IB", auto.__file__, *args],
                                           cwd=self.cli.root, timeout=30)
            return json.loads(data)
        return auto.execute(auto.parse(args))

    def enable(self):
        review = self.call("plan")
        self.pin = review["scopeSha256"]
        self.assertEqual(self.call("enable")["status"], "active")
        return review["scope"]

    def gate(self, n=1):
        step = self.cli.cli("watch", "--seconds", "60", "--until-done")
        self.assertEqual((step["stop"], step["gate"], step["build_task"]), ("gate", "build", n))

    def second(self):
        for action, value in (("phases", None), ("extend", "Follow-up"), ("add", "[1] Check again"),
                              ("open", "2"), ("pipeline", "release"), ("home", None), ("approve", None)):
            self.cli.click(action, value)

    def test_explicit_scope_bounds_revoke_and_no_dispatch(self):
        before = self.cli.calls.copy()
        plan = self.call("plan", external=True)
        self.pin = plan["scopeSha256"]
        self.assertEqual(self.pin, runner._digest(plan["scope"]))
        self.assertTrue(plan["scope"]["inputs"]["full"])
        self.assertTrue(plan["scope"]["inputs"]["fresh"])
        self.assertEqual(plan["scope"]["inputs"]["selection"], [])
        self.assertEqual(len(plan["scope"]["inputs"]["steps"]), 3)
        with self.assertRaisesRegex(control.Refused, "unknown_policy"):
            self.call("run")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.call("enable", pin="0" * 64)
        self.assertEqual(self.call("enable", external=True), self.call("enable"))
        self.assertEqual(self.call("run"), {"status": "waiting"})
        self.assertEqual(self.call("revoke", external=True)["status"], "revoked")
        self.assertEqual(self.call("revoke")["status"], "revoked")
        for action in ("enable", "run"):
            with self.assertRaisesRegex(control.Refused, "policy_inactive"):
                self.call(action)
        self.assertEqual(self.call("status")["status"], "revoked")
        self.assertEqual(self.cli.calls, before)
        self.assertEqual(self.cli.messages, [])
        for pairs in (["1:1", "1:2"], ["1:0"], ["65:1"], ["1:1"] * 17, ["*"], ["1:2"]):
            self.options = self.options[:9] + [v for pair in pairs for v in ("--pair", pair)]
            with self.assertRaises(control.Refused):
                self.call("plan")

    @test_runner.isolated
    def test_two_independent_reservations_only_at_the_named_gates(self):
        self.second()
        self.options.extend(["--pair", "2:1"])
        scope = self.enable()
        self.assertEqual([a["task"] for a in scope["attempts"]], [1, 2])
        (self.build.repo / "other/half.txt").write_bytes(b"unfinished private edit")
        (self.build.repo / "src/input.txt").write_bytes(b"uncommitted")
        for n in (1, 2):
            self.gate(n)
            calls = self.cli.calls.copy()
            measured = self.call("run", external=True)
            self.assertEqual((measured["status"], measured["verdict"], measured["task"]), ("applied", "pass", n))
            self.assertEqual(self.call("run"), {"status": "waiting"})
            history = self.call("status", external=True)
            self.assertNotIn("ticket", str(history))
            self.assertNotIn("private edit", str(history))
            self.assertEqual(history["attempts"][n - 1]["evidenceSha256"], measured["evidenceSha256"])
            self.assertEqual(self.cli.calls, calls)
        self.assertEqual(self.cli.cli("watch", "--seconds", "60", "--until-done")["stop"], "done")
        with runner._reader(self.cli.operator) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM whitewh_build_uses").fetchone()[0], 2)
            self.assertEqual(db.execute("SELECT SUM(measured) FROM whitewh_runs").fetchone()[0], 2)

    def test_different_gate_or_recipe_gets_no_reservation(self):
        self.second()
        self.options[-1] = "2:1"
        self.enable()
        self.gate()
        with self.assertRaisesRegex(control.Refused, "unapproved_gate"):
            self.call("run")
        self.options[-1] = "1:1"
        self.enable()
        self.build.spec["suites"][0]["seconds"] += 1
        self.build.save()
        with self.assertRaisesRegex(control.Refused, "changed_inputs"):
            self.call("run")
        self.assertEqual(self.call("status")["attempts"][0]["status"], "unused")
        self.enable()
        (self.build.repo / "src/input.txt").write_bytes(b"new")
        self.build.commit()
        with self.assertRaisesRegex(runner.ReviewError, "changed_head"):
            self.call("run")
        self.assertEqual(self.call("status")["attempts"][0]["status"], "unused")
        self.cli.cli("revoke")
        self.assertEqual(self.call("status")["status"], "inactive")
        with self.assertRaisesRegex(control.Refused, "policy_inactive"):
            self.call("run")

    @test_runner.isolated
    def test_expiry_and_revocation_rechecked_at_admission(self):
        self.enable()
        self.gate()
        check = runner._check_inputs

        def intervene(*args, **kwargs):
            check(*args, **kwargs)
            cancel()

        with patch.object(runner, "_check_inputs", intervene), patch.object(runner, "_reserve") as reserve:
            with patch.object(auto, "time", wraps=time) as clock:
                def cancel():
                    clock.time.return_value = self.until
                with self.assertRaisesRegex(control.Refused, "policy_inactive"):
                    self.call("run")
                self.assertEqual(self.call("status")["status"], "expired")

            def cancel():
                self.call("revoke")
            with self.assertRaisesRegex(control.Refused, "policy_inactive"):
                self.call("run")
            reserve.assert_not_called()
        self.assertEqual(self.call("status")["attempts"][0]["status"], "unused")

    @test_runner.isolated
    def test_lost_admission_cannot_be_replayed_under_any_policy(self):
        self.enable()
        self.gate()
        with patch.object(runner, "_reserve", side_effect=OSError), self.assertRaises(OSError):
            self.call("run")
        self.assertEqual(self.call("status", external=True)["attempts"][0]["status"], "reserved")
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.call("run")
        self.call("revoke")
        self.options[8] = str(self.until - 1)
        self.enable()
        self.assertEqual(self.call("status")["attempts"][0]["status"], "reserved_elsewhere")
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.call("run")
        with closing(sqlite3.connect(self.cli.operator / "operator.db")) as db, db:
            db.execute("DROP TABLE whitewh_build_uses")
        with self.assertRaisesRegex(control.Refused, "incomplete_policy_journal"):
            self.call("enable")

    @test_runner.isolated
    def test_interrupted_measurement_and_lost_notification_are_never_repeated(self):
        self.second()
        self.options.extend(["--pair", "2:1"])
        self.enable()
        self.gate()
        original = control.session_host.Host.notify

        def lose(host, request, payload):
            original(host, request, payload)
            raise OSError("lost")

        with patch.object(control.session_host.Host, "notify", lose), self.assertRaises(OSError):
            self.call("run")
        self.assertEqual(self.call("status")["attempts"][0]["status"], "applied")
        self.assertEqual(self.call("run"), {"status": "waiting"})
        self.gate(2)
        with patch.object(runner, "_measure", side_effect=OSError), self.assertRaises(OSError):
            self.call("run")
        self.assertEqual(self.call("status")["attempts"][1]["status"], "unconfirmed")
        with self.assertRaisesRegex(control.Refused, "already_reserved"):
            self.call("run")


if __name__ == "__main__":
    unittest.main()
