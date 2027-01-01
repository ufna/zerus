"""Temporary repositories only. Exercise real isolated builds and prepared Git transactions."""

from dataclasses import replace
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import integration as land
from integration import ReviewError, git
import test_runner
from provider_build import fixture


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").exists(), "Linux Git companion")
class WorkAreas(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        source = fixture()
        self.addCleanup(source.__exit__, None, None, None)
        self.repo = source.__enter__().checkout
        self.base = "refs/heads/base"
        self.key = "task-21-1"

    def area(self, create=None):
        return land.area(self.repo, self.base, self.root, self.key, create=create)

    def test_create_from_pinned_base_without_modifying_checked_out_tree(self):
        saved = self.repo / "sum.c"
        saved.write_bytes(b"untouched staged changes")
        git(self.repo, "add", "sum.c")
        saved.write_bytes(b"untouched unstaged changes")
        staged = git(self.repo, "show", ":sum.c")
        before = git(self.repo, "rev-parse", "HEAD")
        pin = self.area()
        work = self.root / self.key
        self.assertFalse(work.exists())
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.area("0" * 64)
        self.assertEqual(self.area(pin["scopeSha256"])["status"], "created")
        self.assertEqual(git(work, "symbolic-ref", "HEAD").strip().decode(), pin["scope"]["branch"])
        self.assertEqual(git(work, "status", "--porcelain"), b"")
        self.assertEqual(git(work, "rev-parse", "HEAD"), git(self.repo, "rev-parse", self.base))
        self.assertEqual(git(self.repo, "rev-parse", "HEAD"), before)
        self.assertEqual(saved.read_bytes(), b"untouched unstaged changes")
        self.assertEqual(git(self.repo, "show", ":sum.c"), staged)
        with self.assertRaisesRegex(ReviewError, "occupied_area"):
            self.area(pin["scopeSha256"])

    def test_parent_swap_symlink_and_changed_ref(self):
        approval = self.area()["scopeSha256"]
        self.root.rename(self.root.with_name(self.root.name + ".saved"))
        try:
            self.root.mkdir(mode=0o700)
            with self.assertRaisesRegex(ReviewError, "different_proposal"):
                self.area(approval)
            self.root.rmdir()
        finally:
            self.root.with_name(self.root.name + ".saved").rename(self.root)
        (self.root / self.key).symlink_to(self.repo)
        with self.assertRaisesRegex(ReviewError, "occupied_area"):
            self.area(approval)
        (self.root / self.key).unlink()
        git(self.repo, "update-ref", self.base, "HEAD")
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.area(approval)

    def test_refuse_hook_and_path_escape(self):
        self.key = "../task-01"
        with self.assertRaisesRegex(ReviewError, "invalid_key"):
            self.area()
        self.key = "worker-a"
        git(self.repo, "config", "hook.example.event", "reference-transaction")
        with self.assertRaisesRegex(ReviewError, "unsupported_config"):
            self.area()


class IntegrationBase(unittest.TestCase):
    def setUp(self):
        f = self.fixture = test_runner.Runner()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.repo, self.host, self.root = f.repo, f.host, f.root
        self.ticket = f.ticket
        self.ref = "refs/heads/integration"
        git(self.repo, "branch", "integration", f.fixture.head)

    def plan(self):
        return land.plan(self.host, self.repo, self.ticket, self.ref)["scopeSha256"]

    def build(self, full=True):
        job = self.fixture.job
        measurement = self.fixture.execute(replace(job, full=True, base=None) if full else job)
        self.assertEqual(measurement["status"], "applied")
        return measurement

    def enqueue(self):
        self.build()
        with self.assertRaisesRegex(ReviewError, "need_accepted_attempt"):
            self.plan()
        self.fixture.fixture.advance("done")
        digest = self.plan()
        queued = land.enqueue(self.host, self.repo, self.ticket, self.ref, digest)
        self.assertEqual(queued["status"], "queued")
        return queued

    def advance(self):
        return land.advance(self.host, self.repo, self.ticket)

    def current(self):
        return land.status(self.root, self.ticket, self.repo)


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Linux Git companion")
class Landing(IntegrationBase):
    def setUp(self):
        with patch.object(test_runner.fixtures.SourceArchive, "pipeline", "publish"):
            super().setUp()

    def gate(self):
        self.build()
        report = self.fixture.fixture.advance("waiting")
        self.assertEqual((report["completed"], report["gate"]), (0, "land"))
        self.assertNotEqual(report["ticket"], self.ticket)
        return report["ticket"]

    def queue(self):
        gate = self.gate()
        row = land.enqueue(self.host, self.repo, self.ticket, self.ref, self.plan())
        self.assertEqual(row["scope"]["build"]["landing"], gate)
        return row

    def deliver(self):
        return land.deliver(self.host, self.ticket)

    def divergent(self, *, extra=False):
        # A feature head and a target head both descend from the fixture.
        # The target adds a file that cannot come from the feature.
        base, feature = self.fixture.fixture.head, self.fixture.head
        git(self.repo, "switch", "--detach", base)
        (self.repo / "release.txt").write_text("Release notes")
        git(self.repo, "add", "release.txt")
        git(self.repo, "commit", "-m", "Record notes")
        old = git(self.repo, "rev-parse", "HEAD").strip().decode()
        git(self.repo, "update-ref", self.ref, old, base)
        git(self.repo, "merge", "--no-commit", "--no-ff", feature)
        if extra:
            (self.repo / "extra.txt").write_text("Not in either parent")
            git(self.repo, "add", "extra.txt")
        git(self.repo, "commit", "-m", "Prepare combined tree")
        result = git(self.repo, "rev-parse", "HEAD").strip().decode()
        self.fixture.job = replace(self.fixture.job, head=result)
        return old, feature, result

    def test_explicit_combined_build_with_two_parents(self):
        old, feature, result = self.divergent()
        gate = self.gate()
        args = self.host, self.repo, self.ticket, self.ref
        with self.assertRaisesRegex(ReviewError, "need_rebased_candidate"):
            self.plan()
        for wrong in (old, result, self.fixture.fixture.head, feature[:8]):
            with self.assertRaisesRegex(ReviewError, "wrong_merge_parents"):
                land.plan(*args, merge_from=wrong)
        approval = land.plan(*args, merge_from=feature)
        self.assertEqual(approval["scope"]["merge"]["tree"], approval["scope"]["build"]["tree"])
        self.assertEqual(approval["scope"]["build"]["landing"], gate)
        pin = approval["scopeSha256"]
        row = land.enqueue(*args, pin, merge_from=feature)
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            land.enqueue(*args, pin)
        self.assertEqual(row["scope"]["old"], old)
        self.assertEqual(self.advance()["status"], "confirmed")
        self.assertEqual(land.tracked(self.repo, self.ref), result)
        self.assertEqual(self.deliver()["status"], "applied")
        self.assertEqual(self.fixture.fixture.advance("done")["completed"], 1)

    def queued_merge(self):
        old, feature, _ = self.divergent()
        self.gate()
        args = self.host, self.repo, self.ticket, self.ref
        review = land.plan(*args, merge_from=feature)
        land.enqueue(*args, review["scopeSha256"], merge_from=feature)
        return old

    def test_slow_merge_comparison_finishes_before_the_git_deadline_starts(self):
        self.queued_merge()
        original = land.combined

        def delayed(*args):
            self.assertEqual(self.current()["status"], "queued")
            time.sleep(5.1)  # Longer than the entire prepared Git transaction.
            return original(*args)

        with patch.object(land, "combined", side_effect=delayed) as compare:
            self.assertEqual(self.advance()["status"], "confirmed")
        compare.assert_called_once()

    def test_expiry_during_tree_comparison_keeps_the_unspent_queue_entry(self):
        old = self.queued_merge()
        original = land.combined

        def expire(*args):
            result = original(*args)
            self.host._until = 0
            return result

        with patch.object(land, "combined", expire), patch.object(land, "_publish") as publish:
            with self.assertRaisesRegex(ReviewError, "stale_generation"):
                self.advance()
        publish.assert_not_called()
        self.assertEqual(land.tracked(self.repo, self.ref), old)
        self.assertEqual(self.current()["status"], "queued")

    def test_approval_expires_with_the_ref_prepared(self):
        old = self.queued_merge()
        publish = land._publish

        def delayed(repo, scope, verify):
            def last_check():
                self.host._until = 0
                return verify()
            publish(repo, scope, last_check)

        with patch.object(land, "_publish", delayed), self.assertRaises(ReviewError):
            self.advance()
        self.assertEqual(land.tracked(self.repo, self.ref), old)
        self.assertEqual(land.status(self.host.root, self.ticket)["status"], "unknown")

    def test_green_build_cannot_add_an_unreviewed_merge_change(self):
        old, feature, _ = self.divergent(extra=True)
        self.gate()
        with self.assertRaisesRegex(ReviewError, "unverified_merge_tree"):
            land.plan(self.host, self.repo, self.ticket, self.ref, merge_from=feature)
        self.assertEqual(land.tracked(self.repo, self.ref), old)
        self.assertEqual(self.current()["status"], "absent")

    def test_merging_after_target_moved_needs_new_evidence(self):
        old, feature, _ = self.divergent()
        self.gate()
        args = self.host, self.repo, self.ticket, self.ref
        pin = land.plan(*args, merge_from=feature)["scopeSha256"]
        land.enqueue(*args, pin, merge_from=feature)
        git(self.repo, "update-ref", self.ref, feature, old)
        with self.assertRaisesRegex(ReviewError, "wrong_merge_parents"):
            self.advance()
        self.assertEqual(land.tracked(self.repo, self.ref), feature)
        self.assertEqual(land.cancel(self.host, self.ticket, pin)["status"], "cancelled")
        self.assertEqual(self.deliver()["decision"], "cancelled")

    def test_failed_merged_run_leaves_the_target_untouched(self):
        old, feature, _ = self.divergent()
        self.fixture.spec["suites"][0]["stdoutSha256"] = "0" * 64
        self.fixture.save()
        self.assertEqual(self.build()["receipt"]["verdict"], "fail")
        with self.assertRaisesRegex(ReviewError, "no_applied_pass"):
            land.plan(self.host, self.repo, self.ticket, self.ref, merge_from=feature)
        self.assertEqual(land.tracked(self.repo, self.ref), old)

    def test_require_committed_full_measurement_before_lead(self):
        with self.assertRaisesRegex(ReviewError, "need_full_committed_run"):
            self.fixture.plan()
        with self.assertRaisesRegex(ReviewError, "need_full_committed_run"):
            land.source.proposal(self.host, self.repo, self.fixture.head, self.ticket)
        self.build()
        with self.assertRaisesRegex(ReviewError, "need_landing_gate"):
            self.plan()

    def test_build_and_land_hold_the_original_version_through_the_last_receipt(self):
        plugin = test_runner.fixtures.whitewh
        checkpoint = self.fixture.fixture.path
        change = {"from": 1, "to": 2}
        with self.assertRaises(plugin.Invalid):
            plugin.migrate(checkpoint, change)
        row = self.queue()
        with self.assertRaises(plugin.Invalid):
            plugin.migrate(checkpoint, change)
        land.cancel(self.host, self.ticket, row["scopeSha256"])
        self.assertEqual(self.deliver()["decision"], "cancelled")
        self.assertEqual(plugin.migrate(checkpoint, change), {"schema": 2})

    def test_queue_does_not_accept_until_receipt_even_on_lost_reply(self):
        self.queue()
        with self.assertRaisesRegex(ReviewError, "no_landing_outcome"):
            self.deliver()
        self.assertEqual(self.advance()["status"], "confirmed")
        self.assertEqual(self.fixture.fixture.advance("waiting")["completed"], 0)
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            land.decline(self.host, self.ticket)
        notify = self.host.notify

        def lose(request, value):
            self.assertEqual(notify(request, value), {"status": "applied"})
            raise TimeoutError

        with patch.object(self.host, "notify", lose), self.assertRaises(TimeoutError):
            self.deliver()
        with patch.object(land, "_publish", side_effect=AssertionError):
            self.assertEqual(self.deliver()["status"], "applied")
            self.assertEqual(self.deliver()["decision"], "confirmed")
        self.assertEqual(self.fixture.fixture.advance("done")["completed"], 1)

    def test_lost_git_outcome_cannot_release_or_return_work(self):
        row = self.queue()
        publish = land._publish

        def lose(*args):
            publish(*args)
            raise TimeoutError

        with patch.object(land, "_publish", lose), self.assertRaises(TimeoutError):
            self.advance()
        self.assertEqual(self.advance()["status"], "unknown")
        self.assertEqual(self.current()["observed"], self.fixture.head)
        with self.assertRaisesRegex(ReviewError, "no_landing_outcome"):
            self.deliver()
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            land.decline(self.host, self.ticket)
        with self.assertRaisesRegex(ReviewError, "not_queued"):
            land.cancel(self.host, self.ticket, row["scopeSha256"])
        self.assertEqual(self.fixture.fixture.advance("waiting")["completed"], 0)

    def test_decline_before_queue_returns_same_task_to_next_attempt(self):
        self.gate()
        self.assertEqual(land.decline(self.host, self.ticket)["status"], "cancelled")
        self.assertEqual(self.deliver()["decision"], "cancelled")
        self.assertEqual(self.fixture.fixture.advance("build")["build_attempt"], 2)
        self.assertEqual(self.advance()["status"], "cancelled")
        self.assertEqual(self.deliver()["status"], "applied")

    def test_cancel_after_changed_tip_and_no_automatic_dispatch(self):
        row = self.queue()
        git(self.repo, "update-ref", self.ref, self.fixture.head)
        with self.assertRaises(ReviewError):
            self.advance()
        self.assertEqual(self.current()["status"], "queued")
        land.cancel(self.host, self.ticket, row["scopeSha256"])
        self.assertEqual(self.deliver()["decision"], "cancelled")
        self.assertEqual(self.fixture.fixture.advance("build")["build_attempt"], 2)


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Linux Git companion")
class Queue(IntegrationBase):
    def test_exact_head_lead_and_fresh_full_build(self):
        queued = self.enqueue()
        self.assertEqual(self.current(), queued)
        self.assertEqual(self.advance()["status"], "confirmed")
        self.assertEqual(self.current()["observed"], self.fixture.head)
        self.assertEqual(self.advance()["status"], "confirmed")
        self.assertEqual(land.enqueue(self.host, self.repo, self.ticket, self.ref,
                                      queued["scopeSha256"])["status"], "confirmed")
        with self.assertRaisesRegex(ReviewError, "not_queued"):
            land.cancel(self.host, self.ticket, queued["scopeSha256"])
        data = subprocess.check_output([sys.executable, "-IB", land.__file__, "status",
                                        "--operator", str(self.root), "--ticket", self.ticket])
        self.assertEqual(json.loads(data)["status"], "confirmed")

    def test_response_lost_after_commit_never_replays_even_after_a_later_move(self):
        self.enqueue()
        publish = land._publish

        def lost(*args):
            publish(*args)
            raise TimeoutError

        with patch.object(land, "_publish", side_effect=lost) as operation:
            with self.assertRaises(TimeoutError):
                self.advance()
            self.assertEqual(self.current()["observed"], self.fixture.head)
            git(self.repo, "update-ref", self.ref, self.fixture.fixture.head)
            self.assertEqual(self.advance()["status"], "unknown")
            self.assertEqual(operation.call_count, 1)
        self.assertEqual(self.current()["observed"], self.fixture.fixture.head)

    def test_refuse_stale_queue_and_cancel(self):
        saved = self.enqueue()
        git(self.repo, "update-ref", self.ref, self.fixture.head)
        with self.assertRaisesRegex(ReviewError, "wrong_repository_or_tip"):
            self.advance()
        self.assertEqual(land.cancel(self.host, self.ticket, saved["scopeSha256"])["status"], "cancelled")
        self.assertEqual(self.advance()["status"], "cancelled")

    def test_recheck_revocation_and_build_evidence(self):
        self.enqueue()
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='closing'")
        with self.assertRaisesRegex(ReviewError, "stale_generation"):
            self.advance()
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")
            self.host.db.execute("UPDATE whitewh_receipts SET payload='tampered'")
        with self.assertRaises(ReviewError):
            self.advance()
        self.assertEqual(land.tracked(self.repo, self.ref), self.fixture.fixture.head)

    def test_checked_out_target_and_symbolic_substitution_are_refused(self):
        self.enqueue()
        other = self.root.parent / "other"
        git(self.repo, "worktree", "add", str(other), "integration")
        with self.assertRaisesRegex(ReviewError, "branch_checked_out"):
            self.advance()
        git(self.repo, "symbolic-ref", self.ref, "refs/heads/candidate")
        with self.assertRaises(ReviewError):
            self.advance()
        self.assertEqual(land.tracked(self.repo, "refs/heads/candidate"), self.fixture.fixture.head)

    def test_scoped_suite_cannot_release(self):
        self.build(full=False)
        self.fixture.fixture.advance("done")
        with self.assertRaisesRegex(ReviewError, "need_full"):
            self.plan()

    def test_detached_worktree_during_rebase_and_missing_review(self):
        self.enqueue()
        common, _ = land.repository(self.repo)
        operation = common / "worktrees" / self.repo.name / "rebase-merge"
        operation.mkdir()
        with self.assertRaisesRegex(ReviewError, "operation_in_progress"):
            self.advance()
        operation.rmdir()
        with land.closing(land.sqlite3.connect(self.fixture.fixture.path)) as db, db:
            db.execute("DELETE FROM stage_run WHERE kind='review'")
        with self.assertRaisesRegex(ReviewError, "need_release_checks"):
            self.advance()
        self.assertEqual(self.current()["status"], "queued")

    def test_abort_at_prepared_lock(self):
        self.enqueue()
        original = land._publish

        def interrupt(repo, scope, verify):
            original(repo, scope, lambda: False)

        with patch.object(land, "_publish", side_effect=interrupt), self.assertRaises(ReviewError):
            self.advance()
        self.assertEqual(self.current()["status"], "unknown")
        self.assertEqual(self.current()["observed"], self.fixture.fixture.head)


if __name__ == "__main__":
    unittest.main()
