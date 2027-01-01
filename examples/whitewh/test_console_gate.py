"""Use synthetic operators and temporary repositories. No owner CLI or live agents."""

from dataclasses import replace
import json
from pathlib import Path
import sqlite3
import sys
import time
import unittest
from unittest.mock import patch

import console_gate as console
from console_gate import Gate, ReviewError, control, integration, runner
import test_integration
import test_landing_check
import test_runner


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").exists(), "Linux Git companion")
class ConsoleGate(unittest.TestCase):
    def setup_gate(self, publication=False, policy=False):
        if policy:
            fixture = test_landing_check.Command()
        else:
            fixture = test_integration.Landing() if publication else test_integration.IntegrationBase()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.f = fixture.f if policy else fixture
        f = self.f
        host = f.host
        # SourceArchive prepares an active, synthetic session host. Add the
        # source operator's route binding without contacting any owner.
        with host.db:
            host.db.execute("""CREATE TABLE whitewh_control(
                generation TEXT PRIMARY KEY, cli TEXT, cli_sha TEXT, binding TEXT, scope_sha TEXT)""")
            binding = control.binding(host, host.cli, "a"*64, "b"*64)
            host.db.execute("INSERT INTO whitewh_control VALUES(?,?,?,?,?)",
                            (host.generation, host.cli, "a"*64, binding, "b"*64))
        ticket = host.root.parent / "private-build"
        control.save_build(host, str(ticket), f.ticket)
        self.build = Gate(f.root, repo=f.repo, head=f.fixture.head, recipe=f.fixture.recipe,
                          build_file=ticket, full=True, until=int(time.time()) + 300)
        self.land = replace(self.build, recipe=None, full=False, branch=f.ref,
                            land_check=fixture.path if policy else None)

    def assert_private(self, report):
        text = json.dumps(report)
        for secret in (self.f.ticket, str(self.f.root.parent), str(self.f.repo), "Verify source archive",
                       "private diagnostic", "pack.py", "ready.py"):
            self.assertNotIn(secret, text)
        if "rows" in report:
            self.assertLessEqual(len(report["rows"]), 10)
            self.assertIn(report["scopeSha256"], [r["value"] for r in report["rows"]])
            for row in report["rows"]:
                self.assertEqual(set(row), {"label", "value"})
                self.assertTrue(all(0 < len(s) <= 80 and s.isascii() and s.isprintable() for s in row.values()))

    def test_review_is_read_only_and_binds_the_original_recipe_and_deadline(self):
        self.setup_gate()
        f = self.f
        affected = replace(self.build, base=f.fixture.fixture.head, full=False)

        def snapshot():
            return {p: (p.stat().st_mtime_ns, p.read_bytes()) for p in f.root.parent.rglob("*") if p.is_file()}

        before = snapshot()
        with patch.object(runner.sandbox, "execute", side_effect=AssertionError), \
                patch.object(console.source.session_host.Host, "__init__", side_effect=AssertionError):
            proposal = affected.review()
            public = affected.plan()
            self.assert_private(proposal)
            self.assert_private(public)
            scope = proposal.pop("scope")
            self.assertEqual(public, proposal)
            self.assertEqual(runner._digest(scope), public["scopeSha256"])
            self.assertEqual(scope["base"], f.fixture.fixture.head)
            self.assertEqual(scope["actionSha256"], f.fixture.plan()["scopeSha256"])
            self.assertNotEqual(public["scopeSha256"], self.build.plan()["scopeSha256"])
        self.assertEqual(snapshot(), before)
        for changed in (self.build, replace(affected, until=affected.until - 1), replace(affected, fresh=True)):
            with self.assertRaises(ReviewError):
                changed.run(public["scopeSha256"])
        f.fixture.spec["suites"][0]["seconds"] += 1
        f.fixture.save()
        with self.assertRaises(ReviewError):
            affected.run(public["scopeSha256"])
        self.assertFalse(f.host._has("whitewh_runs"))

    def test_reject_stale_private_ticket_revoked_and_inactive_operator(self):
        self.setup_gate()
        ticket = self.build.build_file
        public = self.build.plan()
        for wrong in (self.land, replace(self.build, until=int(time.time()) - 1),
                      replace(self.build, head="0"*40), replace(self.build, branch=self.f.ref)):
            with self.assertRaisesRegex(ReviewError, "^gate_unavailable$"):
                wrong.plan()
        ticket.chmod(0o644)
        with self.assertRaises(ReviewError):
            self.build.plan()
        ticket.chmod(0o600)
        ticket.write_text("0"*32 + "\n")
        with self.assertRaises(ReviewError):
            self.build.plan()
        ticket.write_text(self.f.ticket + "\n")
        with self.assertRaises(ReviewError):
            self.build.run(public["scopeSha256"])
        fresh = self.build.plan()
        with self.f.host.db:
            self.f.host.db.execute("UPDATE installation SET state='revoked'")
        with self.assertRaises(ReviewError):
            self.build.run(fresh["scopeSha256"])
        self.assertFalse(self.f.host._has("whitewh_runs"))

    @test_runner.isolated
    def test_one_real_affected_build_no_replay_after_a_lost_reply(self):
        self.setup_gate()
        build = replace(self.build, full=False, base=self.f.fixture.fixture.head)
        proposal = build.plan()
        original = runner.run

        def lost(*args, **kwargs):
            self.assertEqual(original(*args, **kwargs)["status"], "applied")
            raise EOFError("private diagnostic")

        with patch.object(runner, "run", side_effect=lost) as invoke:
            for _ in range(2):
                with self.assertRaisesRegex(ReviewError, "^inspect_original_gate$"):
                    build.run(proposal["scopeSha256"])
            invoke.assert_called_once()
        self.assertEqual(runner.status(self.f.root, self.f.ticket)["status"], "applied")

    @test_runner.isolated
    def test_full_build_and_local_land_with_policy(self):
        self.setup_gate(policy=True)
        result = self.build.run(self.build.plan()["scopeSha256"])
        self.assertEqual((result["status"], result["result"]), ("applied", "pass"))
        self.assert_private(result)
        land_ticket = self.f.fixture.fixture.advance("waiting")["ticket"]
        private = self.land.review()
        self.assert_private(private)
        self.assertNotIn(land_ticket, json.dumps(private))
        self.assertEqual(private["scope"]["actionSha256"],
                         integration.plan(self.f.host, self.f.repo, self.f.ticket, self.f.ref,
                                          land_check=self.land.land_check)["scopeSha256"])
        self.assertEqual(self.f.current()["status"], "absent")
        proposal = self.land.plan()
        with self.assertRaises(ReviewError):
            replace(self.land, land_check=None).run(proposal["scopeSha256"])
        result = self.land.run(proposal["scopeSha256"])
        self.assertEqual((result["status"], result["result"]), ("applied", "confirmed"))
        self.assert_private(result)
        self.assertEqual(integration.tracked(self.f.repo, self.f.ref), self.build.head)
        with self.assertRaises(ReviewError):
            self.land.run(proposal["scopeSha256"])

    @test_runner.isolated
    def test_existing_queued_land_never_advances_on_desktop_approval(self):
        self.setup_gate(publication=True)
        self.f.gate()
        proposal = self.land.plan()
        integration.enqueue(self.f.host, self.f.repo, self.f.ticket, self.f.ref, self.f.plan())
        with self.assertRaises(ReviewError):
            self.land.run(proposal["scopeSha256"])
        self.assertEqual(self.f.current()["status"], "queued")

    @test_runner.isolated
    def test_pause_between_build_preflight_and_reservation(self):
        self.setup_gate()
        proposal = self.build.plan()
        reserve = runner._reserve

        def delayed(*args, **kwargs):
            db = sqlite3.connect(self.f.fixture.fixture.path)
            try:
                with db:
                    team = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
                    db.execute("UPDATE team SET data=?", (json.dumps(dict(team, paused=True)),))
            finally:
                db.close()
            return reserve(*args, **kwargs)

        with patch.object(runner, "_reserve", delayed), patch.object(runner, "_measure") as measure:
            with self.assertRaises(ReviewError):
                self.build.run(proposal["scopeSha256"])
            measure.assert_not_called()
        self.assertFalse(self.f.host._has("whitewh_runs"))

    @test_runner.isolated
    def test_competing_enqueue_does_not_authorize_advancing_its_row(self):
        self.setup_gate(publication=True)
        self.f.gate()
        proposal = self.land.plan()
        enqueue = integration.enqueue

        def competing(host, *args, **kwargs):
            enqueue(self.f.host, *args, **kwargs)
            return enqueue(host, *args, **kwargs)

        with patch.object(integration, "enqueue", competing), patch.object(integration, "advance") as advance:
            with self.assertRaises(ReviewError):
                self.land.run(proposal["scopeSha256"])
            advance.assert_not_called()
        self.assertEqual(self.f.current()["status"], "queued")

    @test_runner.isolated
    def test_expiry_under_git_ref_lock_never_commits_or_replays(self):
        self.setup_gate(publication=True)
        self.f.gate()
        proposal = self.land.review()
        publish = integration._publish

        def delayed(repo, scope, verify):
            def expired():
                with patch.object(console, "time") as clock:
                    clock.monotonic.return_value = time.monotonic()
                    clock.time.return_value = self.land.until
                    return verify()
            return publish(repo, scope, expired)

        with patch.object(integration, "_publish", side_effect=delayed) as action:
            for _ in range(2):
                with self.assertRaises(ReviewError):
                    self.land.run(proposal["scopeSha256"])
            action.assert_called_once()
        self.assertEqual(self.f.current()["status"], "unknown")
        self.assertEqual(integration.tracked(self.f.repo, self.f.ref), proposal["scope"]["old"])
        self.assertTrue(self.f.host.active(self.f.host.generation))


if __name__ == "__main__":
    unittest.main()
