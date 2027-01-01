"""Proposal preparation against private, synthetic operator and Git fixtures."""

from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import stat
import sys
import time
import unittest
from unittest.mock import patch

import console
import launch_gate
from launch_gate import console_gate, control
import test_console_gate
import test_runner


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").exists(), "Linux Git companion")
class LaunchGate(unittest.TestCase):
    def setup_gate(self, **options):
        case = test_console_gate.ConsoleGate()
        self.addCleanup(case.doCleanups)
        case.setup_gate(**options)
        self.case, self.f = case, case.f
        self.inputs = dict(root=case.f.root, generation=case.f.host.generation, repo=case.f.repo,
                           head=case.build.head, until=case.build.until, recipe=case.build.recipe)

    def prepare(self, **changes):
        inputs = dict(self.inputs, **changes)
        with patch.object(console_gate.Gate, "run", side_effect=AssertionError), \
                patch.object(console_gate.runner.sandbox, "execute", side_effect=AssertionError), \
                patch.object(console_gate.integration, "enqueue", side_effect=AssertionError):
            args, review = launch_gate.proposal(**inputs)
            self.assertTrue(all(type(s) is str for s in args))
            self.assertFalse({"--expect", "--panel", "--operator", "--generation"} & set(args))
            self.assertNotIn(self.f.ticket, json.dumps([args, review]))
            self.case.assert_private(review)
            self.assertEqual(console_gate.runner._digest(review["scope"]), review["scopeSha256"])
            output = StringIO()
            with redirect_stdout(output):
                console.execute(console.parse(["review", "--operator", str(inputs["root"]),
                                               "--generation", inputs["generation"], *args]))
            self.assertEqual(json.loads(output.getvalue()), review)
        return args, review

    def test_check_dependencies_without_opening_a_ticket_or_running_a_command(self):
        self.setup_gate()
        root, recipe = self.inputs["root"], self.inputs["recipe"]
        with patch.object(launch_gate, "_capture", side_effect=AssertionError), \
                patch.object(console_gate.runner.sandbox, "execute", side_effect=AssertionError):
            report = launch_gate.prerequisites(root, recipe)
            self.assertIn("No commands were run", report)
            self.assertIn("Recipe SHA-256", report)
            self.assertNotIn(str(recipe), report)
            with self.assertRaises(launch_gate.control.Refused):
                launch_gate.prerequisites(root, recipe.parent)

    def ticket(self, args):
        return Path(args[args.index("--build-file") + 1])

    def test_exact_repeat_reuses_private_capture_and_the_cli_review(self):
        self.setup_gate()
        root = self.f.root
        before = {p: p.read_bytes() for p in root.rglob("*") if p.is_file()}
        args, full = self.prepare()
        self.assertIn("--full", args)
        self.assertTrue(full["scope"]["full"])
        path = self.ticket(args)
        self.assertEqual(path.parent, root.parent)
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        self.assertEqual(path.read_text(), self.f.ticket + "\n")
        pin = console_gate.attention.stamp(path)
        self.assertEqual((args, full), self.prepare())
        changed, affected = self.prepare(base=self.f.fixture.fixture.head)
        self.assertIn("--base", changed)
        self.assertNotIn("--full", changed)
        self.assertEqual(path, self.ticket(changed))
        self.assertNotEqual(full["scopeSha256"], affected["scopeSha256"])
        self.assertEqual(console_gate.attention.stamp(path), pin)
        self.assertEqual({p: p.read_bytes() for p in root.rglob("*") if p.is_file()}, before)

    def test_refuses_occupied_path_and_never_redirects_or_replaces(self):
        self.setup_gate()
        args, _ = self.prepare()
        path = self.ticket(args)
        path.write_text("0" * 32 + "\n")
        with self.assertRaises(control.Refused):
            self.prepare()
        self.assertEqual(path.read_text(), "0" * 32 + "\n")
        path.unlink()
        path.symlink_to(self.case.build.build_file)
        with self.assertRaises(control.Refused):
            self.prepare()
        self.assertTrue(path.is_symlink())
        self.assertEqual(self.case.build.build_file.read_text(), self.f.ticket + "\n")

    def test_invalid_stale_and_wrong_gate_inputs(self):
        self.setup_gate()
        for invalid in (dict(generation="another"), dict(head="--panel"), dict(head="0"*40),
                        dict(until=True), dict(until=int(time.time()) - 1), dict(until=2**52),
                        dict(recipe=None), dict(recipe=None, branch=self.f.ref),
                        dict(policy=self.f.fixture.recipe), dict(branch=self.f.ref),
                        dict(base="HEAD"), dict(repo=Path("."))):
            with self.subTest(fields=list(invalid)), self.assertRaises(control.Refused):
                self.prepare(**invalid)
        self.assertFalse(self.f.host._has("whitewh_runs"))
        with self.f.host.db:
            self.f.host.db.execute("UPDATE installation SET state='revoked'")
        with self.assertRaises(control.Refused):
            self.prepare()

    def test_private_parent_outside_the_kit_and_checkout(self):
        self.setup_gate()
        folder = self.f.root.parent
        folder.chmod(0o750)
        with self.assertRaises(control.Refused):
            self.prepare()
        folder.chmod(0o700)
        with patch.object(control, "KIT", folder), self.assertRaises(control.Refused):
            self.prepare()
        (folder / ".git").touch()
        with self.assertRaises(control.Refused):
            self.prepare()
        self.assertFalse(list(folder.glob("*.ticket")))

    @test_runner.isolated
    def test_different_build_uses_another_file(self):
        self.setup_gate()
        first = self.ticket(self.prepare()[0])
        pin = console_gate.attention.stamp(first)
        # The independent fixture supplies a measured receipt and advances its
        # synthetic team. No proposed console action is ever submitted.
        self.f.build()
        next_ticket = self.f.fixture.next_gate(2)
        args, review = self.prepare()
        second = self.ticket(args)
        self.assertEqual(review["scope"]["task"], 2)
        self.assertNotEqual(first, second)
        self.assertEqual(second.read_text(), next_ticket + "\n")
        self.assertEqual(console_gate.attention.stamp(first), pin)
        self.assertNotIn(next_ticket, json.dumps([args, review]))

    @test_runner.isolated
    def test_land_uses_exact_passed_build_without_exposing_the_land_ticket(self):
        self.setup_gate(policy=True)
        build, measured = self.prepare()
        path = self.ticket(build)
        pin = console_gate.attention.stamp(path)
        self.f.gate()
        before = console_gate.integration.tracked(self.f.repo, self.f.ref)
        with console_gate._inspect(self.f.root) as host:
            land_ticket = console_gate._pending(host)[0]["ticket"]
        with self.assertRaises(control.Refused):
            self.prepare()
        inputs = dict(recipe=None, branch=self.f.ref, policy=self.case.land.land_check)
        args, land = self.prepare(**inputs)
        self.assertEqual(self.prepare(**inputs), (args, land))
        self.assertNotIn(land_ticket, json.dumps([args, land]))
        self.assertIn("--land-check", args)
        self.assertEqual(self.ticket(args), path)
        self.assertEqual(console_gate.attention.stamp(path), pin)
        self.assertEqual(land["kind"], "land")
        self.assertEqual(land["scope"]["buildFileSha256"], measured["scope"]["buildFileSha256"])
        self.assertNotEqual(land["scopeSha256"], measured["scopeSha256"])
        self.assertEqual(self.f.current()["status"], "absent")
        self.assertEqual(console_gate.integration.tracked(self.f.repo, self.f.ref), before)


if __name__ == "__main__":
    unittest.main()
