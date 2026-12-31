"""Temporary repositories only. Exercise real isolated builds and prepared Git transactions."""

from dataclasses import replace
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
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


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Linux Git companion")
class Queue(unittest.TestCase):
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
