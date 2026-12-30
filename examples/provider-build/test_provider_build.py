from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import corpus
import provider_build as builder
from provider_build import BASE, ReviewError, fixture, git, packet


class FixtureTests(unittest.TestCase):
    def test_build_once_with_two_contenders_and_lost_reply(self):
        with fixture() as job, patch.object(builder, "_compile", wraps=builder._compile) as compiler:
            with ThreadPoolExecutor(max_workers=2) as pool:
                first, second = pool.map(job.build, ["same", "same"])
            self.assertEqual(compiler.call_count, 1)
            self.assertEqual(first, second)
            self.assertEqual(job.verify("same", json.loads(json.dumps(second))), 9455)
            self.assertNotIn("same", json.dumps(first))
            first["value"] = 0
            with self.assertRaises(ReviewError):
                job.verify("same", first)
            with self.assertRaises(ReviewError):
                job.verify("same", dict(second, value=9455.0))
            with self.assertRaises(ReviewError):
                job.verify("new", second)
            with self.assertRaises(ReviewError):
                job.build("new")
            self.assertEqual(job.verify("same", second), 9455)
        with self.assertRaisesRegex(ReviewError, "lease_closed"):
            job.verify("same", second)
        self.assertFalse(job.checkout.exists())
        self.assertFalse(job.artifact.exists())

    def test_restart_rejects_receipt_even_with_identical_request_and_file_bytes(self):
        with fixture() as old:
            previous = old.build("work")
        with fixture() as new:
            current = new.build("work")
            self.assertNotEqual(previous["lease"], current["lease"])
            with self.assertRaisesRegex(ReviewError, "stale_result"):
                new.verify("work", previous)
            self.assertEqual(new.verify("work", current), 9455)

    def test_interrupted_or_competing_publish_cannot_confirm_or_overwrite(self):
        with fixture() as job:
            job.artifact.write_bytes(b"other")
            with self.assertRaises(FileExistsError):
                job.build("work")
            self.assertEqual(job.artifact.read_bytes(), b"other")
            job.artifact.unlink()
            with self.assertRaisesRegex(ReviewError, "unconfirmed_build"):
                job.build("work")
            self.assertFalse(job.artifact.exists())

    def test_changed_head_or_ref_cannot_advance(self):
        with fixture() as job:
            proof = job.build("work")
            git(job.checkout, "switch", "--detach", BASE)
            with self.assertRaisesRegex(ReviewError, "changed_head"):
                job.verify("work", proof)
            git(job.checkout, "switch", "--detach", proof["head"])
            git(job.checkout, "update-ref", BASE, proof["head"])
            with self.assertRaises(ReviewError):
                job.verify("work", proof)

    def test_replaced_linked_checkout_even_at_same_head(self):
        with fixture() as job:
            proof = job.build("work")
            root = job.checkout.parent
            git(root / "project", "worktree", "move", str(job.checkout), str(root / "old"))
            git(root / "project", "worktree", "add", "--detach", str(job.checkout), proof["head"])
            self.assertEqual(git(job.checkout, "rev-parse", "HEAD").decode().strip(), proof["head"])
            with self.assertRaisesRegex(ReviewError, "changed_checkout"):
                job.verify("work", proof)

    def test_linked_checkout_metadata_cannot_move_to_sibling_at_same_head(self):
        for operation in ("pointer", "backlink", "admin"):
            with self.subTest(operation=operation), fixture() as job:
                proof = job.build("work")
                sibling = job.checkout.parent / "second"
                git(job.checkout.parent / "project", "worktree", "add", "--detach",
                    str(sibling), proof["head"])
                if operation == "pointer":
                    (job.checkout / ".git").write_bytes((sibling / ".git").read_bytes())
                elif operation == "backlink":
                    (job._admin / "gitdir").write_bytes(os.fsencode(sibling / ".git") + b"\n")
                else:
                    old = job._admin.rename(job.checkout.parent / "old")
                    shutil.copytree(old, job._admin)
                with self.assertRaisesRegex(ReviewError, "changed_checkout"):
                    job.verify("work", proof)

    def test_artifact_replaced_with_identical_bytes_or_edited(self):
        for operation in ("replace", "edit", "link", "chmod"):
            with self.subTest(operation=operation), fixture() as job:
                proof = job.build("work")
                if operation == "edit":
                    job.artifact.write_bytes(b"wrong")
                elif operation == "chmod":
                    job.artifact.chmod(0o600)
                else:
                    old = job.artifact.rename(job.artifact.with_name("old"))
                    if operation == "replace":
                        shutil.copy2(old, job.artifact)
                    else:
                        job.artifact.symlink_to(old)
                with self.assertRaises((ReviewError, OSError)):
                    job.verify("work", proof)

    def test_source_change_never_reaches_compiler_or_result(self):
        with fixture() as job, patch.object(builder, "_compile") as compiler:
            (job.checkout / "sum.c").write_bytes(b"untrusted")
            with self.assertRaises(ReviewError):
                job.build("work")
            compiler.assert_not_called()
        with fixture() as job:
            proof = job.build("work")
            (job.checkout / "untracked").touch()
            with self.assertRaisesRegex(ReviewError, "dirty_checkout"):
                job.verify("work", proof)

    def test_changed_during_build_stops_publication(self):
        compile_once = builder._compile
        with fixture() as job:
            def change(folder, source, stack):
                value = compile_once(folder, source, stack)
                git(job.checkout, "switch", "--detach", BASE)
                return value

            with patch.object(builder, "_compile", change), self.assertRaises(ReviewError):
                job.build("work")
            self.assertFalse(job.artifact.exists())
            git(job.checkout, "switch", "--detach", job._head)
            with self.assertRaisesRegex(ReviewError, "unconfirmed_build"):
                job.build("work")

    def test_artifact_changed_while_running_is_rejected(self):
        run = builder.run_bounded
        with fixture() as job:
            def tamper(folder, argv, *args):
                result = run(folder, argv, *args)
                if argv == ["./sum"]:
                    (folder / "sum").write_bytes(b"replacement")
                return result

            with patch.object(builder, "run_bounded", tamper), self.assertRaises(ReviewError):
                job.build("work")
            self.assertFalse(job.artifact.exists())


class CorpusTests(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.repo = Path(root.name).resolve()
        git(self.repo, "init", "--template=", "-b", "base")
        git(self.repo, "config", "user.name", "Fixture")
        git(self.repo, "config", "user.email", "fixture@example.invalid")
        (self.repo / ".gitattributes").write_bytes(b"* -diff\n")
        (self.repo / "binary").write_bytes(b"a\0b")
        self.commit()
        git(self.repo, "switch", "-c", "candidate")
        (self.repo / "binary").write_bytes(b"hidden\0change")
        (self.repo / "x").write_bytes(b"new")
        self.candidate = self.commit()
        self.expected = packet(self.repo, BASE, self.candidate, reference=True)

    def commit(self):
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-m", "Fixture")
        return git(self.repo, "rev-parse", "HEAD").decode().strip()

    def test_counts_changed_bytes_even_when_diff_attributes_hide_them(self):
        with patch.dict(os.environ, {"GIT_DIR": "/invalid", "GIT_EXTERNAL_DIFF": "/invalid"}):
            proof = corpus.inspect(self.repo, self.candidate, self.expected)
        self.assertEqual((proof["paths"], proof["blobs"]), (2, 3))
        self.assertEqual(proof["bytes"], len(b"a\0bhidden\0changenew"))

    def test_missing_blob_or_new_candidate_never_matches_old_review(self):
        (self.repo / "x").write_bytes(b"other")
        moved = self.commit()
        with self.assertRaises(ReviewError):
            corpus.inspect(self.repo, moved, self.expected)
        blob = git(self.repo, "rev-parse", self.candidate + ":binary").decode().strip()
        (self.repo / ".git/objects" / blob[:2] / blob[2:]).unlink()
        with self.assertRaises(ReviewError):
            corpus.inspect(self.repo, self.candidate, self.expected)

    def test_short_history_cannot_pass_as_a_full_sample(self):
        with patch.dict(corpus.SAMPLES, {"short": (self.candidate, "")}), \
                self.assertRaisesRegex(ReviewError, "different_corpus"):
            corpus.measure(self.repo, "short")
