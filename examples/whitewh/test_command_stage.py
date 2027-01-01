"""Terminal and interruption cases for the private Command stage."""

import json
import subprocess
import sys
import unittest
import uuid
from unittest.mock import patch

import command_stage as command
import test_landing_check
import test_runner
import test_source_archive
import whitewh
from test_whitewh import PAGE, SOURCE_PAGE


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Isolated Linux Command check")
class CommandStage(unittest.TestCase):
    def setUp(self):
        f = self.f = test_source_archive.SourceArchive()
        f.pipeline = "preflight"
        self.addCleanup(f.doCleanups)
        f.setUp()
        (f.repo / "src").mkdir(exist_ok=True)
        (f.repo / "src/input.txt").write_bytes(b"42")
        (f.repo / "ready.py").write_bytes(test_landing_check.COMMAND)
        command.source.git(f.repo, "add", "ready.py", "src/input.txt")
        command.source.git(f.repo, "commit", "--amend", "--no-edit")
        f.head = command.source.git(f.repo, "rev-parse", "HEAD").strip().decode()
        self.policy = f.root.parent / "check.json"
        self.spec = test_landing_check.policy()
        self.save()
        self.args = f.host, f.ticket, f.repo, f.head, self.policy

    def save(self):
        self.policy.write_bytes(command.canonical(self.spec))
        self.policy.chmod(0o600)

    def approval(self):
        return command.plan(*self.args)["scopeSha256"]

    def execute(self, expected=None):
        with patch.object(self.f.host, "_worker", self.f.worker):
            return command.run(*self.args, expected or self.approval())

    def test_operator_program_does_not_expose_manual_accept_or_reuse_build_tickets(self):
        f = self.f
        view = whitewh.view(f.path, SOURCE_PAGE)
        self.assertIn("Waiting for command", str(view))
        with whitewh.store(f.path) as db:
            self.assertEqual(whitewh.checkpoint_version(db), 1801)
            p = whitewh.Project(db)
            self.assertIn("Command", str(whitewh.notices(p)))
            p.goto("waiting")
            p.save()
        for surface in (PAGE, SOURCE_PAGE):
            row = whitewh.view(f.path, surface)
            self.assertIn("exit codes", str(row))
            self.assertNotIn(f.ticket, str(row))
            self.assertFalse({"accept", "pass", "fail", "return"} & {a["id"] for a in row["actions"]})
        with self.assertRaisesRegex(command.ReviewError, "stale_gate"):
            f.plan()
        for text in (f"{f.ticket} pass", f"land {f.ticket} confirmed", "command " + "1"*32 + " accepted"):
            self.assertEqual(whitewh.notify(f.path, dict(request=uuid.uuid4().hex, value=text + " " + "f"*64)),
                             {"status": "stale"})
        self.assertEqual(self.f.advance("waiting")["ticket"], f.ticket)

    def test_real_cli_on_committed_snapshot_no_checkout_writes_no_git_update(self):
        f = self.f
        (f.repo / "untracked").write_bytes(b"untouched")
        (f.repo / "ready.py").write_bytes(b"raise RuntimeError")

        def cli(action, *args):
            selection = ("--task", "1", "--attempt", "1") if action == "plan" else ("--ticket", f.ticket)
            process = subprocess.run([sys.executable, "-IB", command.__file__, action, "--operator", str(f.root),
                                      *selection, *args], capture_output=True, timeout=30)
            self.assertEqual(process.returncode, 0, process.stderr)
            return json.loads(process.stdout)

        selection = ["--repo", str(f.repo), "--head", f.head, "--policy", str(self.policy)]
        proposal = cli("plan", *selection)
        self.assertEqual(proposal["scope"]["ticket"], f.ticket)
        result = cli("run", *selection, "--scope", proposal["scopeSha256"])
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["receipt"]["step"]["exit"], 7)
        self.assertEqual(result["receipt"]["decision"], "accepted")
        self.assertEqual(cli("status"), result)
        self.assertEqual(cli("recover"), result)
        self.assertEqual(f.advance("done")["completed"], 1)
        self.assertEqual(command.source.git(f.repo, "rev-parse", "HEAD").strip().decode(), f.head)
        self.assertEqual((f.repo / "untracked").read_bytes(), b"untouched")
        self.assertEqual((f.repo / "ready.py").read_bytes(), b"raise RuntimeError")
        self.assertEqual(f.host.db.execute("SELECT COUNT(*) FROM effects").fetchone()[0], 0)

    def test_parallel_pump_during_receipt_and_notification(self):
        with test_source_archive.concurrent_pump(self.f.host, "whitewh_commands") as delayed:
            self.assertEqual(self.execute()["status"], "applied")
        self.assertEqual(delayed, {1, "notify"})
        self.assertEqual(self.f.invocations, ["notify"])
        self.assertEqual(command.recover(self.f.host, self.f.ticket)["status"], "applied")
        self.assertEqual(self.f.invocations, ["notify"])

    def test_return_requires_a_new_attempt_and_new_ticket(self):
        f = self.f
        self.spec = test_landing_check.policy(8)
        self.save()
        outcome = self.execute()
        self.assertEqual(outcome["receipt"]["decision"], "returned")
        after = f.advance("waiting")
        self.assertEqual(after["build_attempt"], 2)
        self.assertNotEqual(after["ticket"], f.ticket)
        self.assertEqual(command.recover(f.host, f.ticket), outcome)
        self.assertEqual(len(f.invocations), 1)

    def test_unmapped_code_holds_without_a_second_attempt(self):
        self.spec = test_landing_check.policy(0)
        self.save()
        self.assertEqual(self.execute()["receipt"]["decision"], "held")
        self.assertEqual(self.f.advance("blocked")["held"], [1])

    def test_changed_policy_refused_before_reservation(self):
        expected = self.approval()
        self.spec["exits"]["7"] = "held"
        self.save()
        with self.assertRaisesRegex(command.ReviewError, "different_proposal"):
            self.execute(expected)
        self.assertEqual(command.status(self.f.root, self.f.ticket), {"status": "missing"})

    def test_change_to_remaining_stages_invalidates_approval(self):
        approval = self.approval()
        with whitewh.store(self.f.path) as db:
            p = whitewh.Project(db)
            p.meta["catalog"]["preflight"].append("lead")
            p.save()
        with self.assertRaisesRegex(command.ReviewError, "different_proposal"):
            self.execute(approval)
        with whitewh.store(self.f.path) as db:
            p = whitewh.Project(db)
            p.meta["catalog"]["preflight"].append("build")
            p.save()
        with self.assertRaisesRegex(command.ReviewError, "changed_gate"):
            self.approval()
        self.assertEqual(command.status(self.f.root, self.f.ticket), {"status": "missing"})

    def test_interruption_after_reservation_closes_without_credit_or_rerun(self):
        f = self.f
        with self.assertRaises((ValueError, whitewh.Invalid)):
            whitewh.migrate(f.path, {"from": 1, "to": 2})
        original = command.landing_check.sandbox.execute

        def interrupted(platform, *args, **kwargs):
            if args:
                raise test_source_archive.LostReply
            return original(platform, *args, **kwargs)

        with patch.object(command.landing_check.sandbox, "execute", interrupted):
            with self.assertRaises(test_source_archive.LostReply):
                self.execute()
        self.assertEqual(command.recover(f.host, f.ticket)["status"], "unconfirmed")
        with self.assertRaisesRegex(command.ReviewError, "already_reserved"):
            self.execute()
        with whitewh.store(f.path) as db:
            p = whitewh.Project(db)
            p.goto("waiting")
            p.save()
        view = whitewh.view(f.path, SOURCE_PAGE)
        event = dict(SOURCE_PAGE, revision=view["revision"], request=uuid.uuid4().hex, id="hold-command")
        self.assertEqual(whitewh.command(f.path, event), {"status": "applied"})
        late = dict(request=uuid.uuid4().hex, value=f"command {f.ticket} accepted " + "a"*64)
        self.assertEqual(whitewh.notify(f.path, late), {"status": "stale"})
        self.assertEqual(f.advance("blocked")["held"], [1])
        whitewh.migrate(f.path, {"from": 1, "to": 2})

    def test_reply_lost_after_guest_commit_recovers_only_the_existing_decision(self):
        f = self.f
        invoke = f.invoke

        def lose(*args):
            invoke(*args)
            raise test_source_archive.LostReply

        with patch.object(f, "invoke", lose), self.assertRaises(test_source_archive.LostReply):
            self.execute()
        self.assertEqual(command.status(f.root, f.ticket)["status"], "unknown")
        with patch.object(f.host, "_worker", f.worker):
            self.assertEqual(command.recover(f.host, f.ticket)["status"], "applied")
        self.assertEqual(f.invocations, ["notify", "outcome"])
        self.assertEqual(f.host.db.execute("SELECT COUNT(*) FROM notifications").fetchone()[0], 1)

    def test_lost_before_host_notification(self):
        f = self.f
        with patch.object(f.host, "notify", side_effect=test_source_archive.LostReply):
            with self.assertRaises(test_source_archive.LostReply):
                self.execute()
        self.assertEqual(command.status(f.root, f.ticket)["status"], "measured")
        with self.assertRaisesRegex(command.ReviewError, "already_reserved"):
            self.execute()
        with patch.object(f.host, "_worker", f.worker):
            self.assertEqual(command.recover(f.host, f.ticket)["status"], "applied")
        self.assertEqual(command.recover(f.host, f.ticket)["status"], "applied")
        self.assertEqual(f.invocations, ["notify"])
        with f.host.db:
            f.host.db.execute("UPDATE whitewh_commands SET payload='changed'")
        with self.assertRaisesRegex(command.ReviewError, "changed_receipt"):
            command.status(f.root, f.ticket)
