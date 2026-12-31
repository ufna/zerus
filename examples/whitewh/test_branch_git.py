"""Task switches use real Git and entirely disposable linked checkouts."""

import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import branch_git as branches
from branch_git import ReviewError, git, integration
from provider_build import fixture


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class BranchGit(unittest.TestCase):
    def setUp(self):
        project = fixture()
        self.addCleanup(project.__exit__, None, None, None)
        self.repo = project.__enter__().checkout
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.base = "refs/heads/base"
        self.head = integration.tracked(self.repo, self.base)
        self.other = integration.tracked(self.repo, "refs/heads/candidate")
        key = "sample-slot-2"
        proposal = integration.area(self.repo, self.base, self.root, key)
        integration.area(self.repo, self.base, self.root, key, create=proposal["scopeSha256"])
        self.folder = self.root / key
        self.file = self.folder / "sum.c"
        self.marker = self.root / (".whitewh-" + key)
        self.common = integration.repository(self.folder)[0]
        self.admin = self.common / "worktrees" / key
        self.home = "refs/heads/whitewh/" + key
        self.a, self.b = self.home + "-task-1", self.home + "-task-64"
        self.options = dict(home_ref=self.home, base_ref=self.base, base_head=self.head, allowed=[self.b, self.a])
        self.pin = branches.inspect_slot(self.folder, **self.options)
        self.assertEqual(self.pin["areaScopeSha256"], proposal["scopeSha256"])

    def ready(self, target):
        return branches.check_ready(self.folder, pin=self.pin, target=target, **self.options)

    def switch(self, target, **kwargs):
        return branches.switch(self.folder, pin=self.pin, target=target, **self.options, **kwargs)

    def verify(self, target, head):
        return branches.verify_landing(self.folder, pin=self.pin, target=target, head=head, **self.options)

    def review(self, target):
        return branches.review_commit(self.folder, pin=self.pin, target=target, **self.options)

    def commit(self, text):
        self.file.write_text(text)
        git(self.folder, "commit", "-am", text)
        return git(self.folder, "rev-parse", "--verify", "HEAD").decode().strip()

    def snapshot(self):
        return ((self.admin / "HEAD").read_bytes(), (self.admin / "index").read_bytes(),
                git(self.folder, "for-each-ref", "--format=%(refname) %(objectname) %(symref)"))

    def refuses(self, target=None):
        target = target or self.a
        original = self.snapshot()
        with self.assertRaises(ReviewError):
            self.ready(target)
        with self.assertRaises(ReviewError):
            self.switch(target)
        self.assertEqual(self.snapshot(), original)

    def test_review_pins_the_latest_correction_without_refresh_or_switch(self):
        self.switch(self.a)
        first = self.commit("First task commit")
        self.assertEqual(self.review(self.a), first)
        self.switch(self.b)
        self.commit("Independent task")
        self.switch(self.a)
        correction = self.commit("Correct the original work")
        self.assertNotEqual(correction, first)
        files = [self.admin / "HEAD", self.admin / "index", self.file]
        before = self.snapshot(), [p.stat().st_ctime_ns for p in files]
        self.assertEqual(self.review(self.a), correction)
        self.assertEqual((self.snapshot(), [p.stat().st_ctime_ns for p in files]), before)

    def test_review_requires_the_selected_task_pin_and_a_new_commit(self):
        self.commit("Commit on home")
        with self.assertRaisesRegex(ReviewError, "wrong_task_branch"):
            self.review(self.home)
        self.switch(self.a)
        with self.assertRaisesRegex(ReviewError, "missing_task_commit"):
            self.review(self.a)
        self.commit("Task commit")
        with self.assertRaisesRegex(ReviewError, "wrong_task_branch"):
            self.review(self.b)
        with self.assertRaisesRegex(ReviewError, "changed_slot"):
            branches.review_commit(self.folder, **self.options, pin=dict(self.pin, admin="wrong"), target=self.a)
        git(self.repo, "update-ref", self.base, self.other, self.head)
        with self.assertRaisesRegex(ReviewError, "changed_base"):
            self.review(self.a)

    def test_review_rejects_unrelated_history_even_with_matching_tree_or_fabricated_ancestry(self):
        self.switch(self.a)
        tree = git(self.repo, "rev-parse", self.head + "^{tree}").decode().strip()
        orphan = git(self.repo, "commit-tree", tree, "-m", "Unrelated root").decode().strip()
        git(self.repo, "update-ref", self.a, orphan, self.head)
        with self.assertRaisesRegex(ReviewError, "unverified_task_ancestry"):
            self.review(self.a)
        grafts = self.common / "info" / "grafts"
        grafts.parent.mkdir(exist_ok=True)
        grafts.write_text(f"{orphan} {self.head}\n")
        with self.assertRaisesRegex(ReviewError, "unsupported_repository"):
            self.review(self.a)
        grafts.unlink()
        git(self.repo, "update-ref", "refs/replace/" + orphan, self.other)
        with self.assertRaisesRegex(ReviewError, "replacement_objects"):
            self.review(self.a)

    def test_review_needs_real_parent_objects_even_when_a_commit_graph_is_cached(self):
        self.switch(self.a)
        parent = self.commit("Intermediate commit")
        self.commit("Task tip")
        git(self.folder, "commit-graph", "write", "--reachable")
        (self.common / "objects" / parent[:2] / parent[2:]).rename(self.root / "missing")
        with self.assertRaisesRegex(ReviewError, "unverified_task_ancestry"):
            self.review(self.a)

    def test_review_preserves_and_refuses_working_staged_ignored_and_unsupported_inputs(self):
        self.switch(self.a)
        tip = self.commit("Reviewed version")
        self.file.write_text("Personal changes")
        with self.assertRaises(ReviewError):
            self.review(self.a)
        git(self.folder, "add", "sum.c")
        self.file.write_text("Reviewed version")
        before = self.snapshot()
        with self.assertRaisesRegex(ReviewError, "changed_index"):
            self.review(self.a)
        self.assertEqual(self.snapshot(), before)
        git(self.folder, "add", "sum.c")
        exclude = self.common / "info" / "exclude"
        exclude.parent.mkdir(exist_ok=True)
        exclude.write_text("ignored\n")
        ignored = self.folder / "ignored"
        ignored.write_text("keep this file")
        with self.assertRaisesRegex(ReviewError, "unexpected_file"):
            self.review(self.a)
        self.assertEqual(ignored.read_text(), "keep this file")
        ignored.rename(self.root / "retained")
        self.assertEqual(self.review(self.a), tip)
        (self.common / "info" / "attributes").write_text("sum.c text\n")
        with self.assertRaisesRegex(ReviewError, "unsupported_attributes"):
            self.review(self.a)

    def test_review_rechecks_the_head_after_the_ancestry_query(self):
        self.switch(self.a)
        tip = self.commit("First tip")

        def move_after_check(folder, *args, **kwargs):
            reply = git(folder, *args, **kwargs)
            if "merge-base" in args:
                git(self.repo, "update-ref", self.a, self.head, tip)
            return reply

        with patch.object(branches, "git", move_after_check):
            with self.assertRaisesRegex(ReviewError, "changed_task_commit"):
                self.review(self.a)

    def test_create_from_base_after_other_commits_then_revisit_both_tips(self):
        initial = self.snapshot()
        original = self.file.read_bytes()
        source = self.repo / "sum.c"
        source.write_text("unrelated source edit")
        first = self.ready(self.a)
        self.assertEqual(first, dict(current=self.home, head=self.head, destination=None))
        self.assertEqual(self.snapshot(), initial)
        self.assertEqual(self.switch(self.a, expected=first), dict(branch=self.a, head=self.head))
        self.file.write_text("work on task one")
        (self.folder / "tools").mkdir()
        script = self.folder / "tools" / "test"
        script.write_text("fixture")
        script.chmod(0o700)
        git(self.folder, "add", "sum.c", "tools/test")
        git(self.folder, "commit", "-m", "Record task one")
        a = integration.tracked(self.folder, self.a)
        self.assertEqual(self.switch(self.b), dict(branch=self.b, head=self.head))
        self.assertEqual(self.file.read_bytes(), original)
        self.assertFalse(script.exists())
        self.file.write_text("a different task")
        git(self.folder, "commit", "-am", "Record task two")
        b = integration.tracked(self.folder, self.b)
        git(self.folder, "pack-refs", "--all")
        self.assertEqual(self.ready(self.a), dict(current=self.b, head=b, destination=a))
        self.assertEqual(self.switch(self.a), dict(branch=self.a, head=a))
        self.assertEqual(self.file.read_text(), "work on task one")
        self.assertEqual(script.read_text(), "fixture")
        self.assertTrue(script.stat().st_mode & 0o100)
        self.assertEqual(self.switch(self.b), dict(branch=self.b, head=b))
        self.assertEqual(self.file.read_text(), "a different task")
        self.assertEqual(self.switch(self.home), dict(branch=self.home, head=self.head))
        self.assertEqual(integration.tracked(self.folder, self.a), a)
        self.assertEqual(integration.tracked(self.folder, self.b), b)
        self.assertEqual(integration.tracked(self.folder, self.base), self.head)
        self.assertEqual(source.read_text(), "unrelated source edit")
        self.options["allowed"].reverse()
        self.assertEqual(branches.inspect_slot(self.folder, **self.options), self.pin)

    def test_dirty_and_staged_files_are_left_alone_even_if_the_working_blob_matches(self):
        self.switch(self.a)
        original = self.file.read_bytes()
        self.file.write_text("unsaved local work")
        self.refuses(self.b)
        self.assertEqual(self.switch(self.a), dict(branch=self.a, head=self.head))
        self.assertEqual(self.file.read_text(), "unsaved local work")
        with self.assertRaises(ReviewError):
            self.verify(self.a, self.head)
        git(self.folder, "add", "sum.c")
        self.file.write_bytes(original)
        self.refuses(self.b)
        self.assertEqual(git(self.folder, "show", ":sum.c"), b"unsaved local work")
        self.assertEqual(self.file.read_bytes(), original)

    def test_untracked_ignored_hidden_files_and_extra_directories_block_before_creation(self):
        (self.common / "info").mkdir(exist_ok=True)
        (self.common / "info" / "exclude").write_text("*.local\n")
        for name in ("notes", ".ignored.local", ".gitattributes"):
            extra = self.folder / name
            extra.write_text("do not remove")
            self.refuses()
            self.assertEqual(extra.read_text(), "do not remove")
            extra.unlink()
        (self.folder / "empty").mkdir()
        self.refuses()
        self.assertTrue((self.folder / "empty").is_dir())

    def test_index_flags_substituted_links_and_mode_changes_block(self):
        for flag in ("assume-unchanged", "skip-worktree"):
            git(self.folder, "update-index", "--" + flag, "sum.c")
            self.refuses()
            git(self.folder, "update-index", "--no-" + flag, "sum.c")
        self.file.chmod(0o755)
        self.refuses()
        self.file.chmod(0o644)
        saved = self.root / "original"
        self.file.rename(saved)
        self.file.symlink_to(saved)
        self.refuses()
        self.assertEqual(self.file.readlink(), saved)
        self.file.unlink()
        os.link(saved, self.file)
        self.refuses()
        self.assertTrue(saved.samefile(self.file))

    def test_unsafe_destination_trees_are_refused_before_writing_files(self):
        blob = git(self.repo, "rev-parse", self.head + ":sum.c").strip().decode()
        original = self.file.read_bytes()
        for name, mode, kind, oid in (("link", "120000", "blob", blob),
                                      ("module", "160000", "commit", self.head),
                                      (".gitattributes", "100644", "blob", blob),
                                      (".gitmodules", "100644", "blob", blob)):
            row = f"{mode} {kind} {oid}\t{name}\n".encode()
            tree = git(self.repo, "mktree", data=row).decode().strip()
            tip = git(self.repo, "commit-tree", tree, "-p", self.head, "-m", "Unsafe input").decode().strip()
            git(self.repo, "update-ref", self.a, tip)
            self.refuses()
            self.assertEqual(self.file.read_bytes(), original)

    def test_hook_and_attribute_configuration_cannot_run_a_checkout_command(self):
        marker = self.root / "unexpected"
        hooks = self.common / "hooks"
        hooks.mkdir(exist_ok=True)
        hook = hooks / "post-checkout"
        hook.write_text(f"#!/bin/sh\n: > '{marker}'\n")
        hook.chmod(0o700)
        self.switch(self.a)
        self.assertFalse(marker.exists())
        (self.common / "info").mkdir(exist_ok=True)
        attributes = self.common / "info" / "attributes"
        attributes.write_text("sum.c filter=fixture\n")
        self.refuses(self.b)
        attributes.unlink()
        git(self.repo, "config", "filter.fixture.smudge", f": > '{marker}'")
        self.refuses(self.b)
        self.assertFalse(marker.exists())

    def test_invalid_names_other_slots_or_unregistered_checkout_have_no_authority(self):
        for target in (self.base, self.home + "-task-2", self.home + "-task-0", "refs/heads/whitewh/sample-slot-3"):
            self.refuses(target)
        for allowed in ([self.a, self.a], [self.base], [self.home + "-task-65"], [self.home + "-task-1.lock"]):
            with self.assertRaises(ReviewError):
                branches.inspect_slot(self.folder, **dict(self.options, allowed=allowed))
        with self.assertRaises(ReviewError):
            branches.inspect_slot(self.repo, **self.options)
        self.marker.rename(self.root / "saved")
        self.refuses()

    def test_slot_swap_with_original_admin_and_branch_is_stale(self):
        saved = self.root / "saved"
        self.folder.rename(saved)
        self.folder.mkdir(mode=0o700)
        for child in saved.iterdir():
            child.rename(self.folder / child.name)
        self.refuses()
        self.assertNotEqual(branches.inspect_slot(self.folder, **self.options), self.pin)

    def test_changed_branch_base_or_another_checkout_owning_the_ref_blocks(self):
        other = self.root / "occupied"
        git(self.repo, "worktree", "add", "-b", self.a.removeprefix("refs/heads/"), str(other), self.head)
        self.refuses()
        git(other, "switch", "--detach", self.head)
        git(other, "symbolic-ref", "HEAD", self.home)
        self.refuses()
        git(other, "switch", "--detach", self.head)
        git(self.folder, "symbolic-ref", "HEAD", self.base)
        self.refuses()
        git(self.folder, "symbolic-ref", "HEAD", self.home)
        git(self.repo, "update-ref", self.base, self.other, self.head)
        self.refuses()

    def test_dangling_and_live_symrefs_and_detached_rebase_block(self):
        git(self.repo, "symbolic-ref", self.a, "refs/heads/absent")
        with self.assertRaisesRegex(ReviewError, "invalid_task_ref"):
            branches.inspect_slot(self.folder, **self.options)
        self.refuses()
        self.refuses(self.b)
        git(self.repo, "symbolic-ref", self.a, self.base)
        self.refuses()
        git(self.repo, "symbolic-ref", "--delete", self.a)
        (self.common / "rebase-merge").mkdir()
        self.refuses(self.b)

    def test_incomplete_registration_cannot_hide_an_occupied_branch(self):
        other = self.root / "other"
        git(self.repo, "worktree", "add", "-b", self.a.removeprefix("refs/heads/"), str(other), self.head)
        marker = self.common / "worktrees" / "other" / "gitdir"
        marker.rename(marker.with_name("saved"))
        with self.assertRaisesRegex(ReviewError, "incomplete_registration"):
            self.ready(self.a)
        self.refuses()

    def test_changed_destination_between_plan_and_reservation_is_never_used(self):
        expected = self.ready(self.a)
        git(self.repo, "update-ref", self.a, self.other)
        original = self.snapshot()
        with self.assertRaisesRegex(ReviewError, "changed_transition"):
            self.switch(self.a, expected=expected)
        self.assertEqual(original, self.snapshot())
        self.assertEqual(integration.tracked(self.repo, self.a), self.other)

    def test_lost_reply_is_resolved_by_exact_clean_landing_only(self):
        switches = []

        def lose_reply(folder, *args, **kwargs):
            answer = git(folder, *args, **kwargs)
            if "switch" in args:
                switches.append(args)
                raise ReviewError("lost_reply")
            return answer

        with patch.object(branches, "git", lose_reply):
            with self.assertRaisesRegex(ReviewError, "lost_reply"):
                self.switch(self.a)
            before = self.snapshot()
            for branch, head in [(self.home, self.head), (self.a, self.other)]:
                with self.assertRaises(ReviewError):
                    self.verify(branch, head)
            self.assertEqual(self.verify(self.a, self.head), dict(branch=self.a, head=self.head))
            self.assertEqual(self.snapshot(), before)
            self.assertEqual(len(switches), 1)
