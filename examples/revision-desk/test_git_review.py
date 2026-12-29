"""Independent operator and Git race tests without a live Zerus profile."""
import hashlib
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

import git_review as tool
from review_git import git, packet, ReviewError


class CompanionTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.repo = self.root / "source"
        self.repo.mkdir()
        self.ref = "refs/heads/main"
        self.setup_git("sha1")
        self.module = "4a" * 32
        self.generation = str(uuid.uuid4())
        self.token = str(uuid.uuid4())
        self.result = tool.result_ref(self.token)

    def cli(self, *cmd):
        return git(self.repo, *cmd).decode().strip()

    def setup_git(self, fmt):
        self.cli("init", "--template=", "-b", "main", "--object-format=" + fmt)
        self.cli("config", "user.name", "Operator")
        self.cli("config", "user.email", "test@example.invalid")
        self.file = self.repo / "seats.txt"
        self.file.write_bytes(b"60\n")
        self.base = self.commit()
        self.cli("switch", "-c", "candidate")
        self.file.write_bytes(b"61\n")
        self.oid = self.commit()
        self.cli("switch", "main")
        self.raw = packet(self.repo, self.ref, self.oid)
        self.doc = json.loads(self.raw)
        self.digest = hashlib.sha256(self.raw).hexdigest()

    def commit(self):
        self.cli("add", "seats.txt")
        self.cli("commit", "-m", "Seats")
        return self.cli("rev-parse", "HEAD")

    def options(self, action):
        return SimpleNamespace(action=action, commit=self.oid, ref=self.ref, token=self.token, reference=False,
                               module_sha256=self.module, generation=self.generation,
                               expect_sha256=self.digest)

    def test_change_at_the_byte_limit(self):
        def size(n):
            self.file.write_bytes(b"x" * n)
            self.cli("add", "seats.txt")
            tree = self.cli("write-tree")
            oid = self.cli("commit-tree", tree, "-p", self.base, "-m", "Seats")
            return len(packet(self.repo, self.ref, oid))

        fit = 1024 - size(1) + 1
        self.assertEqual(size(fit), 1024)
        with self.assertRaisesRegex(ReviewError, "packet_too_large"):
            size(fit + 1)

    def test_reference_checks_both_local_snapshots_and_exposes_no_contents(self):
        private = b"private sample" * 100000
        self.cli("switch", "candidate")
        self.file.write_bytes(private)
        self.cli("commit", "--amend", "-am", "Internal title")
        candidate = self.cli("rev-parse", "HEAD")
        with self.assertRaisesRegex(ReviewError, "packet_too_large"):
            packet(self.repo, self.ref, candidate)
        reference = packet(self.repo, self.ref, candidate, reference=True)
        self.assertLessEqual(len(reference), 1024)
        doc = json.loads(reference)
        self.assertEqual(set(doc), {"kind", "repo", "ref", "base", "commit", "tree"})
        self.assertEqual(doc["kind"], "revision-desk.git-tree/1")
        self.assertNotIn(b"private", reference)
        self.assertNotIn(b"Internal title", reference)
        self.assertNotIn(b"seats.txt", reference)
        args = self.options("inspect-reference")
        args.commit = candidate
        with self.assertRaisesRegex(ReviewError, "wrong_packet"):
            tool.run(args, self.repo)
        args.expect_sha256 = hashlib.sha256(reference).hexdigest()
        self.assertEqual(tool.run(args, self.repo)["status"], "available")
        for tip in [self.base, candidate]:
            oid = self.cli("rev-parse", tip + ":seats.txt")
            blob = self.repo / ".git" / "objects" / oid[:2] / oid[2:]
            saved = blob.with_suffix(".missing")
            blob.rename(saved)
            try:
                with self.assertRaisesRegex(ReviewError, "missing_object"):
                    tool.run(args, self.repo)
            finally:
                saved.rename(blob)

    def test_reference_allows_first_parent_comparison_but_never_prepares_a_merge(self):
        tree = self.cli("rev-parse", "candidate^{tree}")
        candidate = self.cli("commit-tree", tree, "-p", self.base, "-p", self.oid, "-m", "Merge")
        with self.assertRaisesRegex(ReviewError, "not_direct_child"):
            packet(self.repo, self.ref, candidate)
        ref = packet(self.repo, self.ref, candidate, reference=True)
        args = self.options("prepare")
        args.reference, args.commit = True, candidate
        args.expect_sha256 = hashlib.sha256(ref).hexdigest()
        with patch.object(tool, "proof") as request, self.assertRaisesRegex(ReviewError, "not_direct_child"):
            tool.run(args, self.repo)
        request.assert_not_called()
        swapped = self.cli("commit-tree", tree, "-p", self.oid, "-p", self.base, "-m", "Other")
        with self.assertRaisesRegex(ReviewError, "not_direct_child"):
            packet(self.repo, self.ref, swapped, reference=True)

    def test_reference_binds_repository_and_mode_before_any_effect(self):
        args = self.options("prepare")
        args.reference = True
        with patch.object(tool, "proof") as request, self.assertRaisesRegex(ReviewError, "wrong_packet"):
            tool.run(args, self.repo)
        request.assert_not_called()
        raw = packet(self.repo, self.ref, self.oid, reference=True)
        args.expect_sha256 = hashlib.sha256(raw).hexdigest()
        other = self.root / "different"
        self.repo.rename(other)
        with patch.object(tool, "proof") as request, self.assertRaisesRegex(ReviewError, "wrong_packet"):
            tool.run(args, other)
        request.assert_not_called()
        self.assertFalse(tool.observe(other, self.result, self.oid))

    def test_sha256_and_linked_dirty_checkout(self):
        self.repo = self.root / "sha256"
        self.repo.mkdir()
        self.setup_git("sha256")
        self.assertEqual(len(self.oid), 64)
        linked = self.root / "linked"
        self.cli("worktree", "add", "--detach", str(linked), self.base)
        (linked / "draft.txt").write_bytes(b"private")
        (linked / "seats.txt").write_bytes(b"draft")
        self.assertEqual(packet(linked, self.ref, self.oid), self.raw)
        self.assertEqual(packet(linked, self.ref, self.oid, reference=True),
                         packet(self.repo, self.ref, self.oid, reference=True))
        tool.prepare(linked, self.doc, self.result)
        self.assertTrue(tool.observe(self.repo, self.result, self.oid))
        self.assertEqual(self.cli("rev-parse", self.ref), self.base)
        self.assertEqual((linked / "draft.txt").read_bytes(), b"private")
        self.assertEqual((linked / "seats.txt").read_bytes(), b"draft")

    def test_extra_file_changes_digest_even_with_same_seats(self):
        self.cli("switch", "candidate")
        (self.repo / "also.txt").write_bytes(b"new")
        self.cli("add", "also.txt")
        self.cli("commit", "--amend", "--no-edit")
        change = self.cli("rev-parse", "HEAD")
        new = packet(self.repo, self.ref, change)
        self.assertEqual(len(json.loads(new)["changes"]), 2)
        args = self.options("prepare")
        args.commit = change
        with patch.object(tool, "proof") as request, self.assertRaisesRegex(ReviewError, "wrong_packet"):
            tool.run(args, self.repo)
        request.assert_not_called()

    def test_ref_races_and_unknown_outcome(self):
        def moved(*a, **kw):
            if "update-ref" in a:
                self.cli("update-ref", self.ref, self.oid, self.base)
            return git(*a, **kw)

        with patch.object(tool, "git", moved), self.assertRaisesRegex(ReviewError, "unknown_check_status"):
            tool.prepare(self.repo, self.doc, self.result)
        self.assertEqual(self.cli("rev-parse", self.ref), self.oid)
        self.assertFalse(tool.observe(self.repo, self.result, self.oid))
        self.cli("update-ref", self.ref, self.base, self.oid)

        attempts = []

        def lost(*a, **kw):
            if "update-ref" in a:
                attempts.append(1)
                git(*a, **kw)
                raise ReviewError("git_timeout")
            return git(*a, **kw)

        with patch.object(tool, "git", lost), self.assertRaisesRegex(ReviewError, "unknown_check_status"):
            tool.prepare(self.repo, self.doc, self.result)
        self.assertEqual(tool.run(self.options("status"), self.repo)["status"], "present")
        self.assertEqual(attempts, [1])

    def test_symbolic_base_at_same_commit_cannot_authorize_creation(self):
        self.cli("branch", "alias", self.base)

        def redirected(*a, **kw):
            if "update-ref" in a:
                self.cli("symbolic-ref", self.ref, "refs/heads/alias")
            return git(*a, **kw)

        with patch.object(tool, "git", redirected), self.assertRaises(ReviewError):
            tool.prepare(self.repo, self.doc, self.result)
        self.assertEqual(self.cli("symbolic-ref", self.ref), "refs/heads/alias")
        self.assertFalse(self.cli("for-each-ref", self.result))
        self.assertFalse(list((self.repo / ".git/refs").rglob("*.lock")))

    def test_existing_dangling_symbolic_destination_is_preserved(self):
        self.cli("symbolic-ref", self.result, "refs/heads/missing")
        with self.assertRaises(ReviewError):
            tool.prepare(self.repo, self.doc, self.result)
        self.assertEqual(self.cli("symbolic-ref", self.result), "refs/heads/missing")
        self.assertFalse(self.cli("for-each-ref", "refs/heads/missing"))

    def test_changed_directory_and_hooks(self):
        other = self.root / "other"
        self.repo.rename(other)
        with self.assertRaisesRegex(ReviewError, "wrong_repository"):
            tool.prepare(other, self.doc, self.result)
        other.rename(self.repo)
        self.cli("config", "hook.example.event", "reference-transaction")
        self.cli("config", "hook.example.command", "touch marker")
        with self.assertRaises(ReviewError):
            tool.prepare(self.repo, self.doc, self.result)
        self.assertFalse(self.cli("for-each-ref", self.result))

    def test_only_exact_primary_reply_from_pinned_module_counts(self):
        proof = dict(id="example.revision-desk", moduleSha256=self.module, generation=self.generation,
                     token=self.token, recipient="primary", apiVersion=1, matched=True,
                     replyCode=1, snapshotSha256=self.digest, target={"runId": str(uuid.uuid4())})
        with patch.object(tool.shutil, "which", return_value="/usr/bin/hgs"), \
                patch.object(tool, "run_bounded") as respond:
            args = self.options("check")
            respond.return_value = json.dumps(proof)
            self.assertEqual(tool.run(args, self.repo)["status"], "checked")
            for key, value in (("matched", 1), ("replyCode", True), ("replyCode", 2),
                               ("recipient", "secondary"), ("generation", str(uuid.uuid4())),
                               ("id", "example.imitation"), ("token", str(uuid.uuid4())),
                               ("snapshotSha256", "0" * 64), ("moduleSha256", "0" * 64)):
                respond.return_value = json.dumps({**proof, key: value})
                with self.subTest(key), self.assertRaisesRegex(ReviewError, "wrong_match"):
                    tool.proof(self.repo, args, self.digest)
            for raw in ('{"id":"a","id":"b"}', 'not json', '[]',
                        json.dumps({**proof, "target": {}}),
                        json.dumps({**proof, "target": {"runId": None}})):
                respond.return_value = raw
                with self.assertRaises(ReviewError):
                    tool.proof(self.repo, args, self.digest)
        self.assertFalse(self.cli("for-each-ref", self.result))


if __name__ == "__main__":
    unittest.main()
