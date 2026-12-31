"""Merge-candidate plumbing in temporary local repositories only."""

from dataclasses import replace
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import candidate
from candidate import ReviewError, git, source
import test_runner


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Candidates(unittest.TestCase):
    branch = "refs/heads/integration"
    key = "task-21"

    def setUp(self):
        area = tempfile.TemporaryDirectory()
        self.addCleanup(area.cleanup)
        self.home = Path(area.name).resolve()
        self.root = self.home / "candidates"
        self.root.mkdir(mode=0o700)
        self.repository("sha1")

    def repository(self, algorithm):
        self.repo = self.home / algorithm
        self.repo.mkdir()
        git(self.repo, "init", "-q", "--object-format=" + algorithm, "-b", "local")
        git(self.repo, "config", "user.name", "Fixture")
        git(self.repo, "config", "user.email", "fixture@example.invalid")
        self.base = self.commit({"src/input": b"base", "src.c": b"C", "doc": b"original",
                                 "same": b"same", "notes/more/guide": b"hello",
                                 ".gitattributes": b"* filter=unavailable merge=unavailable\n"})
        self.old = self.commit({"doc": b"advanced", "same": b"both"}, self.base)
        self.feature = self.commit({"same": b"both", "src/input": b"feature",
                                    "src/executable": (b"example", "100755")}, self.base)
        git(self.repo, "update-ref", self.branch, self.old)
        git(self.repo, "update-ref", "refs/heads/local", self.feature)
        source.checkout(self.repo, source.manifest(self.repo, self.feature)[1], self.repo)

    def commit(self, changes, *parents):
        git(self.repo, "read-tree", parents[0] if parents else "--empty")
        for path, value in changes.items():
            if value is None:
                git(self.repo, "update-index", "--force-remove", "--", path)
                continue
            data, mode = value if type(value) is tuple else (value, "100644")
            oid = git(self.repo, "hash-object", "-w", "--stdin", data=data).decode().strip()
            git(self.repo, "update-index", "--add", "--cacheinfo", mode, oid, path)
        tree = git(self.repo, "write-tree").decode().strip()
        options = [arg for parent in parents for arg in ("-p", parent)]
        return git(self.repo, "commit-tree", tree, *options, data=b"Fixture\n").decode().strip()

    def prepare(self, create=None):
        return candidate.prepare(self.repo, self.branch, self.feature, self.root, self.key, create=create)

    def command(self, action, *options):
        command = [sys.executable, "-IB", candidate.__file__, action, "--repo", str(self.repo),
                   "--root", str(self.root), "--feature", self.feature, "--key", self.key,
                   "--branch", self.branch, *options]
        return json.loads(subprocess.check_output(command, timeout=20))

    def test_cli_preserves_source_index_branches_and_worktree_without_filters_or_identity(self):
        repo = self.repo
        (repo / "src/input").write_bytes(b"staged here")
        git(repo, "add", "src/input")
        (repo / "src/input").write_bytes(b"private unfinished work")
        (repo / "untracked").write_bytes(b"not in candidate")
        git(repo, "config", "--unset", "user.name")
        git(repo, "config", "--unset", "user.email")
        for key in ("filter.unavailable.smudge", "filter.unavailable.clean", "merge.unavailable.driver"):
            git(repo, "config", key, "/nonexistent/fixture")
        git(repo, "config", "filter.unavailable.required", "true")
        git(repo, "config", "commit.gpgsign", "true")
        index = (repo / ".git/index").read_bytes()
        refs = git(repo, "show-ref")
        objects = git(repo, "count-objects")
        review = self.command("plan")
        scope = review["scope"]
        self.assertEqual(list(self.root.iterdir()), [])
        self.assertEqual(git(repo, "count-objects"), objects)
        self.assertEqual((scope["old"], scope["feature"], scope["merge"]["base"]),
                         (self.old, self.feature, self.base))
        self.assertEqual((scope["merge"]["applied"], scope["merge"]["identical"]), (2, 1))
        result = self.command("create", "--scope", review["scopeSha256"])
        self.assertEqual(result, dict(status="created", **review))
        path = self.root / self.key
        self.assertEqual(git(path, "rev-list", "--parents", "--max-count=1", "HEAD").decode().split(),
                         [scope["head"], self.old, self.feature])
        self.assertEqual(git(path, "rev-parse", "HEAD^{tree}").decode().strip(), scope["merge"]["tree"])
        self.assertEqual(git(path, "rev-parse", "--abbrev-ref", "HEAD"), b"HEAD\n")
        self.assertEqual((path / "src/input").read_bytes(), b"feature")
        self.assertEqual((path / "doc").read_bytes(), b"advanced")
        self.assertEqual((path / "notes/more/guide").read_bytes(), b"hello")
        self.assertTrue(os.access(path / "src/executable", os.X_OK))
        self.assertFalse((path / "untracked").exists())
        self.assertEqual((repo / "src/input").read_bytes(), b"private unfinished work")
        self.assertEqual((repo / "untracked").read_bytes(), b"not in candidate")
        self.assertEqual((repo / ".git/index").read_bytes(), index)
        self.assertEqual(git(repo, "show-ref"), refs)
        with self.assertRaisesRegex(ReviewError, "occupied_area"):
            self.prepare(review["scopeSha256"])

    def test_sha256_and_exact_sorted_entries(self):
        self.repository("sha256")
        rows, details = candidate.combined(self.repo, self.old, self.feature)
        self.assertEqual(rows, sorted(rows))
        self.assertEqual(len(details["tree"]), 64)
        scope = self.prepare()["scopeSha256"]
        created = self.prepare(scope)["scope"]
        self.assertEqual(created["merge"], details)
        info, written = source.manifest(Path(created["path"]), created["head"])
        self.assertEqual(sorted(written), rows)
        self.assertEqual(info["tree"], details["tree"])

    @test_runner.isolated
    def test_detached_candidate_is_measured_before_the_original_branch_moves(self):
        from test_integration import Landing

        release = Landing()
        self.addCleanup(release.doCleanups)
        release.setUp()
        self.repo, self.branch = release.repo, release.ref
        self.feature = release.fixture.head
        base = release.fixture.fixture.head
        old = self.commit({"release.txt": b"target change"}, base)
        git(self.repo, "update-ref", self.branch, old, base)
        plan = self.command("plan")
        candidate_scope = self.command("create", "--scope", plan["scopeSha256"])["scope"]
        work, head = Path(candidate_scope["path"]), candidate_scope["head"]
        self.assertEqual((work / "release.txt").read_bytes(), b"target change")
        release.fixture.job = replace(release.fixture.job, repo=work, head=head)
        gate = release.gate()
        self.assertEqual(git(self.repo, "rev-parse", self.branch).decode().strip(), old)

        def land(action, *extra):
            command = [sys.executable, "-IB", str(Path(candidate.__file__).with_name("integration.py")), action,
                       "--operator", str(release.root), "--repo", str(self.repo), "--ticket", release.ticket, *extra]
            return json.loads(subprocess.check_output(command, timeout=30))

        selection = ("--branch", self.branch, "--merge-from", self.feature)
        review = land("plan", *selection)
        self.assertEqual(review["scope"]["build"]["landing"], gate)
        self.assertEqual(review["scope"]["merge"], candidate_scope["merge"])
        self.assertEqual(land("queue", *selection, "--scope", review["scopeSha256"])["status"], "queued")
        self.assertEqual(land("advance")["status"], "confirmed")
        self.assertEqual(git(self.repo, "rev-parse", self.branch).decode().strip(), head)
        self.assertEqual(release.deliver()["status"], "applied")
        self.assertEqual(release.fixture.fixture.advance("done")["completed"], 1)

    def test_disjoint_deletion_and_file_mode_change(self):
        feature = self.commit({"src/input": None, "src.c": (b"C", "100755")}, self.base)
        rows, details = candidate.combined(self.repo, self.old, feature)
        result = {name: mode for name, mode, *_ in rows}
        self.assertNotIn("src/input", result)
        self.assertEqual(result["src.c"], 0o755)
        self.assertEqual(details["applied"], 2)

    def test_conflicts_renames_collisions_and_invalid_source_are_refused(self):
        cases = [
            ({"doc": b"other"}, "path_conflict"),
            ({"doc": None}, "path_conflict"),
            ({"doc": (b"original", "100755")}, "path_conflict"),
            ({"same": b"both"}, "no_feature_change"),
            ({"src/input": None, "renamed": b"base"}, "possible_rename"),
            ({"src/Input": b"collision"}, "ambiguous_path"),
            ({"link": (b"doc", "120000")}, "unsupported_entry"),
        ]
        for changes, error in cases:
            with self.subTest(error=error):
                feature = self.commit(changes, self.base)
                with self.assertRaisesRegex(ReviewError, error):
                    candidate.combined(self.repo, self.old, feature)
        for old_path, feature_path in (("x", "x/y"), ("A/one", "a/two"), ("caf\u00e9", "cafe\u0301")):
            target = self.commit({old_path: b"a"}, self.base)
            feature = self.commit({feature_path: b"b"}, self.base)
            with self.assertRaisesRegex(ReviewError, "ambiguous_path"):
                candidate.combined(self.repo, target, feature)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_ancestry_and_approval_movement(self):
        second = self.commit({"doc": b"later"}, self.feature)
        foreign = self.commit({"other": b"no relation"})
        merged = self.commit({}, self.feature, foreign)
        for feature in (self.base, self.old, second, foreign, merged, "HEAD", self.feature[:12]):
            with self.subTest(feature=feature), self.assertRaises(ReviewError):
                candidate.combined(self.repo, self.old, feature)
        left = self.commit({}, self.old, self.feature)
        right = self.commit({}, self.feature, self.old)
        with self.assertRaisesRegex(ReviewError, "need_divergent_tips"):
            candidate.combined(self.repo, left, right)
        digest = self.prepare()["scopeSha256"]
        git(self.repo, "update-ref", self.branch, self.commit({"another": b"value"}, self.old))
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.prepare(digest)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_unsafe_destination_and_config(self):
        self.key = "../folder"
        with self.assertRaisesRegex(ReviewError, "invalid_key"):
            self.prepare()
        self.key = "task"
        (self.root / self.key).symlink_to(self.repo)
        with self.assertRaisesRegex(ReviewError, "occupied_area"):
            self.prepare()
        (self.root / self.key).unlink()
        digest = self.prepare()["scopeSha256"]
        self.root.rename(self.home / "before")
        self.root.mkdir(mode=0o700)
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.prepare(digest)
        git(self.repo, "config", "hook.example.event", "reference-transaction")
        with self.assertRaisesRegex(ReviewError, "unsupported_config"):
            self.prepare()

    def test_interrupted_creation_is_never_replayed(self):
        proposal = self.prepare()
        with patch.object(candidate, "_materialize", side_effect=OSError("interrupted")) as write:
            with self.assertRaisesRegex(ReviewError, "inspect_candidate_no_retry"):
                self.prepare(proposal["scopeSha256"])
            with self.assertRaisesRegex(ReviewError, "occupied_area"):
                self.prepare(proposal["scopeSha256"])
        write.assert_called_once()
        marker = self.root / (".whitewh-" + self.key)
        self.assertEqual(json.loads(marker.read_bytes()), proposal)
        self.assertEqual(git(self.repo, "rev-parse", self.branch).decode().strip(), self.old)

    def test_external_move_during_creation_does_not_restore_the_target_or_retry(self):
        moved = self.commit({"more": b"other change"}, self.old)
        proposal = self.prepare()
        materialize = candidate._materialize

        def intervene(*args):
            materialize(*args)
            git(self.repo, "update-ref", self.branch, moved, self.old)

        with patch.object(candidate, "_materialize", side_effect=intervene), self.assertRaisesRegex(
                ReviewError, "inspect_candidate_no_retry"):
            self.prepare(proposal["scopeSha256"])
        self.assertEqual(git(self.repo, "rev-parse", self.branch).decode().strip(), moved)
        self.assertEqual(git(self.root / self.key, "rev-parse", "HEAD").decode().strip(), proposal["scope"]["head"])
        with self.assertRaisesRegex(ReviewError, "occupied_area"):
            self.prepare(proposal["scopeSha256"])
