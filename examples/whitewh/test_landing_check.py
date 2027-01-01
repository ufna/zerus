"""One reviewed sandbox check before an exact local Git update. Synthetic commits only."""

from dataclasses import replace
import json
import subprocess
import sys
import unittest
from unittest.mock import patch

import integration as land
import landing_check
import test_integration
import test_runner


COMMAND = b"""
from pathlib import Path
import sys
assert Path.cwd() == Path('/src')
assert not Path('.git').exists() and not Path('untracked').exists()
assert Path('src/input.txt').read_bytes() == b'42'
try:
    Path('changed').write_bytes(b'changed')
except OSError:
    pass
else:
    raise AssertionError
print(sys.argv[2])
raise SystemExit(int(sys.argv[1]))
"""


def policy(exit_code=7):
    return dict(version=1, argv=["/usr/bin/python3", "-ISB", "ready.py", str(exit_code), "checked"],
                seconds=5, memoryMiB=128, stdoutSha256=land._sha(b"checked\n"),
                exits={"7": "accepted", "8": "returned", "9": "held"})


class Decisions(unittest.TestCase):
    def test_only_ordinary_mapped_exit_with_exact_output_can_release(self):
        spec = policy()
        event = dict(state="failed", exit=7, stdoutSha256=spec["stdoutSha256"], stderrSha256=land._sha(b""),
                     stdoutBytes=8, stderrBytes=0, durationMs=50)
        self.assertEqual(landing_check.decision(spec, event), "accepted")
        self.assertEqual(landing_check.decision(spec, dict(event, exit=8)), "returned")
        for value in (dict(event, exit=9), dict(event, exit=10), dict(event, state="passed", exit=0),
                      dict(event, state="crashed"), dict(event, stdoutSha256="1"*64),
                      dict(event, stderrBytes=1, stderrSha256=land._sha(b"x")),
                      dict(state="timeout", durationMs=5000)):
            self.assertEqual(landing_check.decision(spec, value), "held")


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated Linux Land command")
class Command(unittest.TestCase):
    def setUp(self):
        self.f = f = test_integration.Landing()
        self.addCleanup(f.doCleanups)
        f.setUp()
        (f.repo / "ready.py").write_bytes(COMMAND)
        land.git(f.repo, "add", "ready.py")
        land.git(f.repo, "commit", "--amend", "--no-edit")
        f.fixture.head = land.git(f.repo, "rev-parse", "HEAD").strip().decode()
        f.fixture.job = replace(f.fixture.job, head=f.fixture.head)
        self.args = f.host, f.repo, f.ticket, f.ref
        self.path = f.root.parent / "land.json"
        self.spec = policy()
        self.save()

    def save(self):
        self.path.write_bytes(land.canonical(self.spec))
        self.path.chmod(0o600)

    def plan(self):
        return land.plan(*self.args, land_check=self.path)["scopeSha256"]

    def enqueue(self, digest):
        return land.enqueue(*self.args, digest, land_check=self.path)

    def advance(self):
        return land.advance(*self.args[:3], land_check=self.path)

    def test_cli_measures_pinned_source_once_then_uses_prepared_git_transaction(self):
        f = self.f
        f.gate()
        (f.repo / "untracked").write_bytes(b"working copy only")
        (f.repo / "ready.py").write_text("raise SystemExit(99)")
        args = ["--operator", str(f.root), "--repo", str(f.repo), "--ticket", f.ticket,
                "--land-check", str(self.path)]

        def cli(action, *extra):
            return json.loads(subprocess.check_output([sys.executable, "-IB", land.__file__, action, *args, *extra],
                                                      timeout=15))

        proposal = cli("plan", "--branch", f.ref)
        self.assertEqual(f.current(), dict(status="absent"))
        digest = proposal["scopeSha256"]
        result = cli("queue", "--branch", f.ref, "--scope", digest)
        self.assertEqual((result["status"], result["check"]["decision"]), ("queued", "accepted"))
        self.assertEqual(result["check"]["step"]["exit"], 7)
        self.assertNotIn("checked", json.dumps(result))
        self.assertNotIn(str(self.path), json.dumps(result))
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.fixture.head)
        with patch.object(landing_check.sandbox, "execute", side_effect=AssertionError):
            self.assertEqual(self.enqueue(digest), result)
            with self.assertRaisesRegex(land.ReviewError, "changed_proposal"):
                f.advance()
        self.assertEqual(cli("advance")["status"], "confirmed")
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.head)
        self.assertEqual(f.deliver()["status"], "applied")
        self.assertEqual(f.fixture.fixture.advance("done")["completed"], 1)

    def test_return_is_durable_and_only_releases_a_fresh_attempt(self):
        f = self.f
        f.gate()
        self.spec = policy(8)
        self.save()
        row = self.enqueue(self.plan())
        self.assertEqual((row["status"], row["check"]["decision"]), ("cancelled", "returned"))
        self.assertEqual(self.advance(), row)
        self.assertEqual(f.deliver()["decision"], "cancelled")
        self.assertEqual(f.fixture.fixture.advance("build")["build_attempt"], 2)
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.fixture.head)

    def test_unmapped_exit_is_held_even_if_the_script_exits_zero(self):
        f = self.f
        f.gate()
        self.spec = policy(0)
        self.save()
        digest = self.plan()
        row = self.enqueue(digest)
        self.assertEqual((row["status"], row["check"]["decision"]), ("held", "held"))
        self.assertEqual(self.advance(), row)
        with self.assertRaisesRegex(land.ReviewError, "no_landing_outcome"):
            f.deliver()
        with f.host.db:
            f.host.db.execute("UPDATE whitewh_land SET state='queued'")
            with self.assertRaisesRegex(land.ReviewError, "changed_land_measurement"):
                land.find(f.host.db, f.ticket)
            f.host.db.execute("UPDATE whitewh_land SET state='held'")
        self.assertEqual(land.cancel(f.host, f.ticket, digest)["status"], "cancelled")
        self.assertEqual(f.deliver()["decision"], "cancelled")

    def test_wrong_output_and_changed_policy_cannot_be_substituted(self):
        f = self.f
        f.gate()
        digest = self.plan()
        self.spec["argv"][-1] = "different"
        self.save()
        with self.assertRaisesRegex(land.ReviewError, "different_proposal"):
            self.enqueue(digest)
        self.assertEqual(f.current()["status"], "absent")
        row = self.enqueue(self.plan())
        self.assertEqual((row["status"], row["check"]["decision"]), ("held", "held"))
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.fixture.head)

    def test_no_direct_command_or_unmeasured_script_or_ambiguous_exit(self):
        self.f.gate()
        original = self.spec
        for changes in (dict(argv=["/bin/sh", "-c", "anything"]), dict(argv=["/usr/bin/python3", "-ISB", "-c"]),
                        dict(argv=["/usr/bin/python3", "-ISB", "../outside.py"]),
                        dict(argv=["/usr/bin/python3", "-ISB", "missing.py"]), dict(seconds=True),
                        dict(stdoutSha256=land._sha(b"")), dict(exits={"129": "accepted"}),
                        dict(exits={"00": "accepted"}), dict(exits={"1": "ignore"}), dict(exits={})):
            self.spec = dict(original, **changes)
            self.save()
            with self.subTest(changes=changes), self.assertRaises(land.ReviewError):
                self.plan()
        self.assertEqual(self.f.current()["status"], "absent")

    def test_post_reservation_change_stops_dispatch_and_does_not_authorize_replay(self):
        f = self.f
        f.gate()
        pin, reserve, execute = self.plan(), land._put, landing_check.sandbox.execute

        def changed(*args):
            row = reserve(*args)
            self.spec["exits"]["7"] = "held"
            self.save()
            return row

        with patch.object(land, "_put", changed), patch.object(landing_check.sandbox, "execute", wraps=execute) as run:
            with self.assertRaisesRegex(land.ReviewError, "changed_proposal"):
                self.enqueue(pin)
            self.assertEqual(run.call_count, 1)
            self.assertEqual(len(run.call_args.args), 1)  # Only the sandbox probe.
        self.assertEqual(f.current()["status"], "checking")
        self.assertEqual(self.enqueue(pin)["check"]["decision"], "unknown")
        self.assertEqual(land.cancel(f.host, f.ticket, pin)["status"], "cancelled")
        self.assertEqual(f.deliver()["decision"], "cancelled")

    def test_lost_exit_after_execution_never_queues_or_runs_again(self):
        f = self.f
        f.gate()
        pin, execute = self.plan(), landing_check.sandbox.execute

        def interrupted(*args, **kwargs):
            result = execute(*args, **kwargs)
            if len(args) > 1:
                raise TimeoutError
            return result

        with patch.object(landing_check.sandbox, "execute", interrupted), self.assertRaises(TimeoutError):
            self.enqueue(pin)
        with patch.object(landing_check.sandbox, "execute", side_effect=AssertionError):
            self.assertEqual(self.enqueue(pin)["status"], "checking")
            self.assertEqual(self.advance()["status"], "checking")
            with self.assertRaises(land.ReviewError):
                f.deliver()
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.fixture.head)
        self.assertEqual(land.cancel(f.host, f.ticket, pin)["status"], "cancelled")

    def test_changed_evidence_or_policy_at_advance_prevents_publication(self):
        f = self.f
        f.gate()
        self.enqueue(self.plan())
        self.spec["seconds"] += 1
        self.save()
        with self.assertRaisesRegex(land.ReviewError, "changed_proposal"):
            self.advance()
        with f.host.db:
            f.host.db.execute("UPDATE whitewh_land_checks SET digest='changed'")
        with self.assertRaisesRegex(land.ReviewError, "changed_land_measurement"):
            self.advance()
        self.assertEqual(land.tracked(f.repo, f.ref), f.fixture.fixture.head)


if __name__ == "__main__":
    unittest.main()
