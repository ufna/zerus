"""Use fresh repositories and private worktrees only. Never invoke a build or a session."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import runner
import selection
import workspace


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Selection(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.repo = self.root / "shared checkout"
        self.repo.mkdir()
        self.git("init", "--template=", "-b", "base")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        (self.repo / "src/deep").mkdir(parents=True)
        self.answer = self.repo / "answer.h"
        self.first = self.repo / "src/one.txt"
        self.second = self.repo / "src/deep/two words.txt"
        self.tool = self.repo / "tool"
        for path in (self.first, self.second, self.tool, self.answer, self.repo / "src2.txt"):
            path.write_bytes(b"base")
        self.tool.chmod(0o755)
        (self.repo / ".gitattributes").write_bytes(b"*.txt filter=custom diff=custom\n")
        self.commit()

    def git(self, *args, **kwargs):
        return workspace.git(self.repo, *args, **kwargs)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-m", "Fixture")
        self.head = self.git("rev-parse", "HEAD").strip().decode()

    def select(self, *paths):
        return selection.select(self.repo, self.head, paths)

    def test_literal_scopes_sorted_unique_and_review_matches_runner_bytes(self):
        self.first.write_bytes(b"prior edit plus this change")
        self.second.write_bytes(b"combined\0bytes")
        self.tool.write_bytes(b"updated executable")
        self.answer.write_bytes(b"unrelated")
        (self.repo / "src2.txt").unlink()
        paths = ["tool", "src/one.txt", "src/"]
        report = selection.review(self.repo, self.head, paths)
        self.assertEqual(report["files"], ["src/deep/two words.txt", "src/one.txt", "tool"])
        self.assertEqual(report["scope"]["matched"], 3)
        self.assertEqual(report["scope"]["changes"][-1]["mode"], "0o755")
        self.assertEqual(report, selection.review(self.repo, self.head, paths[::-1]))
        self.assertEqual(report["scopeSha256"], hashlib.sha256(workspace.canonical(report["scope"])).hexdigest())
        receipts, content = runner._selection(SimpleNamespace(repo=self.repo, files=report["files"]))
        for row, receipt in zip(report["scope"]["changes"], receipts, strict=True):
            self.assertEqual(receipt["identity"], row["identity"])
            self.assertEqual(receipt["sha256"], row["sha256"])
        self.assertEqual(content["src/one.txt"], self.first.read_bytes())

    def test_index_bytes_are_not_the_overlay_and_unrelated_paths_are_excluded(self):
        self.first.write_bytes(b"staged other version")
        self.second.write_bytes(b"staged only")
        self.git("add", "src")
        self.first.write_bytes(b"actual on disk")
        self.second.write_bytes(b"base")
        (self.repo / "other-untracked").write_bytes(b"unrelated")
        self.answer.unlink()
        before = (self.repo / ".git/index").read_bytes()
        refs = self.git("for-each-ref")
        self.assertEqual(self.select("src/"), ["src/one.txt"])
        self.assertEqual((self.repo / ".git/index").read_bytes(), before)
        self.assertEqual(self.git("for-each-ref"), refs)
        self.assertEqual(self.git("show", ":src/one.txt"), b"staged other version")

    def test_linked_worktree_uses_its_own_index_and_working_bytes(self):
        other = self.root / "worktree"
        self.git("worktree", "add", "--detach", str(other), self.head)
        (other / "answer.h").write_bytes(b"new")
        self.assertEqual(selection.select(other, self.head, ["answer.h"]), ["answer.h"])
        with self.assertRaisesRegex(workspace.ReviewError, "no_changes"):
            self.select("answer.h")

    def test_empty_invalid_or_unknown_scopes_never_fall_back_to_head(self):
        self.first.write_bytes(b"change")
        for paths in ([], ["."], ["/"], [None], ["src"], ["src//"], ["src/*"], [".git/index"], ["../"],
                      ["./answer.h"], ["src/one.txt/"], ["src\\one.txt"], ["answer.h", "answer.h"],
                      ["src/", "gone/"], ["src/one.txt", "missing.txt"], ["x"] * 33, "src/"):
            with self.subTest(paths=paths), self.assertRaises(workspace.ReviewError):
                selection.select(self.repo, self.head, paths)
        for head in ("HEAD", self.head[:7], "0" * 40, self.head + "~", None):
            with self.subTest(head=head), self.assertRaises(workspace.ReviewError):
                selection.select(self.repo, head, ["src/"])
        with self.assertRaisesRegex(workspace.ReviewError, "no_changes"):
            self.select("answer.h")

    def test_deleted_untracked_and_staged_additions_refuse_the_whole_prefix(self):
        self.first.write_bytes(b"eligible")
        self.second.unlink()
        with self.assertRaises(workspace.ReviewError):
            self.select("src/")
        self.second.write_bytes(b"base")
        (self.repo / "src/new").write_bytes(b"candidate")
        with self.assertRaisesRegex(workspace.ReviewError, "untracked_path"):
            self.select("src/")
        self.git("add", "src/new")
        with self.assertRaisesRegex(workspace.ReviewError, "uncertain_membership"):
            self.select("src/")
        self.assertEqual(self.select("src/one.txt"), ["src/one.txt"])
        self.git("rm", "--cached", "src/one.txt")
        with self.assertRaises(workspace.ReviewError):
            self.select("src/one.txt")

    def test_mode_changes_special_bits_links_and_nested_checkouts_are_unsafe(self):
        self.first.write_bytes(b"changed")
        for mode in (0o755, 0o4644, 0o2644):
            self.first.chmod(mode)
            with self.subTest(mode=mode), self.assertRaisesRegex(workspace.ReviewError, "unsupported_mode"):
                self.select("src/")
        self.first.chmod(0o644)
        self.tool.chmod(0o644)
        with self.assertRaisesRegex(workspace.ReviewError, "unsupported_mode"):
            self.select("src/", "tool")
        os.link(self.first, self.root / "alias")
        with self.assertRaises(workspace.ReviewError):
            self.select("src/")
        self.first.unlink()
        self.first.symlink_to(self.answer)
        with self.assertRaises(workspace.ReviewError):
            self.select("src/one.txt")
        self.first.unlink()
        self.first.write_bytes(b"candidate")
        (self.repo / "src/.git").mkdir()
        with self.assertRaises(workspace.ReviewError):
            self.select("src/one.txt")

    def test_ignored_outputs_and_untracked_directories_are_outside_the_manifest(self):
        self.first.write_bytes(b"changed")
        (self.repo / ".git/info").mkdir(exist_ok=True)
        (self.repo / ".git/info/exclude").write_text("*.tmp\n")
        ignored = self.repo / "src/junk.tmp"
        ignored.write_bytes(b"generated")
        with self.assertRaisesRegex(workspace.ReviewError, "untracked_path"):
            self.select("src/")
        ignored.unlink()
        (self.repo / "src/build").mkdir()
        with self.assertRaisesRegex(workspace.ReviewError, "untracked_path"):
            self.select("src/")
        self.assertEqual(self.select("src/one.txt"), ["src/one.txt"])

    def test_symlink_parent_and_unsupported_committed_tree_are_rejected(self):
        self.first.write_bytes(b"candidate")
        directory = self.repo / "src"
        other = self.root / "outside"
        directory.rename(other)
        directory.symlink_to(other, target_is_directory=True)
        with self.assertRaises(workspace.ReviewError):
            self.select("src/")
        self.commit()
        self.answer.write_bytes(b"different")
        with self.assertRaisesRegex(workspace.ReviewError, "unsupported_entry"):
            self.select("answer.h")

    def test_flags_conflicts_and_index_lock_block_uncertain_membership(self):
        self.answer.write_bytes(b"candidate")
        lock = self.repo / ".git/index.lock"
        lock.touch()
        with self.assertRaisesRegex(workspace.ReviewError, "busy_index"):
            self.select("answer.h")
        lock.unlink()
        for flag in ("assume-unchanged", "skip-worktree"):
            self.git("update-index", "--" + flag, "answer.h")
            with self.assertRaisesRegex(workspace.ReviewError, "uncertain_membership"):
                self.select("answer.h")
            self.git("update-index", "--no-" + flag, "answer.h")
        blob = self.git("rev-parse", "HEAD:answer.h").strip()
        self.git("update-index", "--force-remove", "answer.h")
        self.git("update-index", "--index-info", data=b"100644 " + blob + b" 2\tanswer.h\n")
        with self.assertRaisesRegex(workspace.ReviewError, "uncertain_membership"):
            self.select("answer.h")

    def test_bounded_prefix_and_16_files_never_truncate(self):
        folder = self.repo / "batch"
        folder.mkdir()
        names = [folder / f"part-{n:03}" for n in range(17)]
        for path in names:
            path.write_bytes(b"initial")
        self.commit()
        for path in names[:-1]:
            path.write_bytes(b"changed")
        self.assertEqual(len(self.select("batch/")), 16)
        names[-1].write_bytes(b"changed")
        with self.assertRaisesRegex(workspace.ReviewError, "change_limit"):
            self.select("batch/")
        with patch.object(selection, "MAX_MATCHES", 16), patch.object(workspace, "_working", side_effect=AssertionError):
            with self.assertRaisesRegex(workspace.ReviewError, "selection_too_broad"):
                self.select("batch/")
        with patch.object(selection, "MAX_INSPECTED", 100):
            with self.assertRaisesRegex(workspace.ReviewError, "selection_too_broad"):
                self.select("batch/")
        with self.answer.open("wb") as stream:
            stream.truncate(workspace.MAX_CHANGE + 1)
        with self.assertRaisesRegex(workspace.ReviewError, "change_limit"):
            self.select("answer.h")

    def test_replaced_clean_member_invalidates_selection_after_first_pass(self):
        self.first.write_bytes(b"changed")
        original = workspace._working

        def working(repo, name):
            data = original(repo, name)
            if name == "src/one.txt":
                replacement = self.root / "clean-replacement"
                replacement.write_bytes(self.second.read_bytes())
                replacement.replace(self.second)
            return data

        with patch.object(workspace, "_working", working):
            with self.assertRaisesRegex(workspace.ReviewError, "changed_working_file"):
                self.select("src/")

    def test_selected_index_change_after_first_pass_requires_fresh_review(self):
        self.answer.write_bytes(b"working bytes")
        original = workspace._working

        def working(repo, name):
            data = original(repo, name)
            self.git("add", "answer.h")
            return data

        with patch.object(workspace, "_working", working):
            with self.assertRaisesRegex(workspace.ReviewError, "changed_membership"):
                self.select("answer.h")

    def test_incomplete_index_listing_and_failed_git_command_cannot_select_a_subset(self):
        self.first.write_bytes(b"changed")
        self.second.write_bytes(b"another change")
        original = selection.git

        def incomplete(repo, *args, **kwargs):
            if "ls-files" in args:
                complete = original(repo, *args, **kwargs)
                return complete.partition(b"\0")[0] + b"\0"
            return original(repo, *args, **kwargs)

        with patch.object(selection, "git", incomplete):
            with self.assertRaisesRegex(workspace.ReviewError, "uncertain_membership"):
                self.select("src/")
        with patch.object(selection, "git", side_effect=workspace.ReviewError("git_timeout")):
            with self.assertRaisesRegex(workspace.ReviewError, "git_timeout"):
                self.select("src/")

    def test_configured_filters_diff_and_fsmonitor_are_never_invoked(self):
        self.first.write_bytes(b"changed")
        marker = self.root / "marker"
        helper = self.root / "helper"
        helper.write_text(f"#!/bin/sh\ntouch '{marker}'\nexit 1\n")
        helper.chmod(0o755)
        for key in ("filter.custom.clean", "filter.custom.smudge", "diff.custom.textconv",
                    "diff.external", "core.fsmonitor"):
            self.git("config", key, str(helper))
        with patch.dict(os.environ, GIT_INDEX_FILE=str(self.root / "bogus"), GIT_EXTERNAL_DIFF=str(helper)):
            self.assertEqual(self.select("src/"), ["src/one.txt"])
        self.assertFalse(marker.exists())

    def test_cli_is_read_only_and_returns_review_data_or_a_bounded_failure(self):
        self.first.write_bytes(b"private bytes")
        (self.repo / "workspace.py").write_text("raise AssertionError('unsafe import')")
        args = [sys.executable, "-IB", selection.__file__, "--repo", self.repo, "--head", self.head, "--path"]
        proc = subprocess.run([*args, "src/"], cwd=self.repo, capture_output=True, timeout=15)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertNotIn(b"private bytes", proc.stdout)
        self.assertEqual(json.loads(proc.stdout), selection.review(self.repo, self.head, ["src/"]))
        proc = subprocess.run([*args, "answer.h"], cwd=self.repo, capture_output=True, timeout=15)
        self.assertEqual((proc.returncode, proc.stdout), (2, b""))
        self.assertEqual(json.loads(proc.stderr), {"error": "no_changes"})


if __name__ == "__main__":
    unittest.main()
