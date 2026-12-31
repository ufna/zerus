"""Use disposable repositories. Never run a project build or a live operator."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import workspace


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Workspace(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.repo = self.root / "shared project"
        self.repo.mkdir()
        self.out = self.root / "candidate.tar"
        self.selected = ["src/one.txt", "tool"]
        self.git("init", "--template=", "-b", "base")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        (self.repo / "src").mkdir()
        self.first = self.repo / self.selected[0]
        self.first.write_bytes(b"original\n")
        self.tool = self.repo / "tool"
        self.tool.write_bytes(b"original script")
        self.tool.chmod(0o755)
        (self.repo / "src/two.txt").write_bytes(b"stable")
        (self.repo / "other").write_bytes(b"retained")
        (self.repo / ".gitattributes").write_bytes(b"*.txt export-ignore filter=custom\n")
        self.commit()
        self.first.write_bytes(b"reviewed\0file\n")
        self.tool.write_bytes(b"selected script")
        self.tool.chmod(0o644)

    def git(self, *args):
        return workspace.git(self.repo, *args)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-m", "Local fixture")
        self.head = self.git("rev-parse", "HEAD").decode().strip()

    def snapshot(self, expected=None, **changes):
        args = dict(repo=self.repo, head=self.head, files=self.selected, out=self.out)
        args.update(changes)
        return workspace.snapshot(**args, expected=expected)

    def test_selective_export_uses_only_head_and_exact_working_bytes(self):
        # Stage a different version of the selected file and an unrelated edit.
        self.first.write_bytes(b"unapproved index")
        (self.repo / "src/two.txt").write_bytes(b"unfinished in index")
        self.git("add", ".")
        self.first.write_bytes(b"reviewed\0file\n")
        (self.repo / "src/two.txt").write_bytes(b"unfinished on disk")
        (self.repo / "other").unlink()
        (self.repo / "untracked").symlink_to(self.first)
        self.git("config", "filter.custom.required", "true")
        self.git("config", "filter.custom.smudge", "/nonexistent")
        self.git("config", "filter.custom.clean", "/nonexistent")
        before = (self.repo / ".git/index").read_bytes()
        refs = self.git("for-each-ref")
        proposal = self.snapshot()
        self.assertFalse(self.out.exists())
        scope = proposal["scope"]
        self.assertEqual(scope["source"]["head"], self.head)
        self.assertEqual([row["path"] for row in scope["changes"]], self.selected)
        self.assertEqual(scope["changes"][0]["sha256"], hashlib.sha256(self.first.read_bytes()).hexdigest())
        # Noisy concurrent edits to unselected paths cannot change the approved tar.
        (self.repo / "src/two.txt").write_text("another draft")
        (self.repo / "src/untracked").write_text("other worker")
        self.assertEqual(self.snapshot(proposal["scopeSha256"], files=self.selected[::-1]), proposal)
        self.assertEqual(self.out.stat().st_mode & 0o777, 0o600)
        self.assertEqual(hashlib.sha256(self.out.read_bytes()).hexdigest(), scope["artifactSha256"])
        self.assertEqual(self.out.stat().st_size, scope["artifactBytes"])
        with tarfile.open(self.out, mode="r:") as archive:
            files = {item.name: archive.extractfile(item).read() for item in archive}
            self.assertEqual(files, {".gitattributes": b"*.txt export-ignore filter=custom\n",
                                    "other": b"retained", "src/one.txt": b"reviewed\0file\n",
                                    "src/two.txt": b"stable", "tool": b"selected script"})
            self.assertEqual(archive.getmember("tool").mode, 0o755)
            self.assertTrue(all(i.isfile() and not (i.mtime or i.uid or i.gid) for i in archive))
        self.assertEqual(self.git("for-each-ref"), refs)
        self.assertEqual((self.repo / ".git/index").read_bytes(), before)
        self.assertEqual((self.repo / "src/two.txt").read_text(), "another draft")
        self.assertFalse((self.repo / "other").exists())
        other = self.root / "other.tar"
        second = self.snapshot(out=other)
        self.assertNotEqual(second["scopeSha256"], proposal["scopeSha256"])
        self.snapshot(second["scopeSha256"], out=other)
        self.assertEqual(other.read_bytes(), self.out.read_bytes())

    def test_cli_requires_review_and_exclusive_output(self):
        (self.repo / "source_archive.py").write_text("raise AssertionError('untrusted checkout import')")

        def run(action, *extra, code=0):
            cmd = [sys.executable, "-IB", workspace.__file__, action, "--repo", self.repo,
                   "--head", self.head, "--file", self.selected[0], "--out", self.out, *extra]
            proc = subprocess.run(cmd, capture_output=True, timeout=15, cwd=self.repo,
                                  env={"PATH": "/usr/bin:/bin", "HOME": str(self.root)})
            self.assertEqual(proc.returncode, code, proc.stderr)
            return proc.stderr if code else json.loads(proc.stdout)

        proposal = run("plan")
        scope = proposal["scopeSha256"]
        run("write", code=2)
        self.assertIn(b"different_proposal", run("write", "--scope", "0" * 64, code=2))
        self.assertEqual(list(self.root.iterdir()), [self.repo])
        self.assertEqual(run("write", "--scope", scope), proposal)
        original = self.out.read_bytes()
        self.assertIn(b"destination_exists", run("write", "--scope", scope, code=2))
        self.assertEqual(self.out.read_bytes(), original)

    def test_wrong_head_selection_and_unsafe_names(self):
        for head in ("HEAD", self.head[:12], "0" * 40, self.head + "^{tree}"):
            with self.subTest(head=head), self.assertRaises(workspace.ReviewError):
                self.snapshot(head=head)
        (self.repo / "new").write_text("untracked")
        for names in ([], ["tool", "tool"], ["/tool"], ["../tool"], ["./tool"], [".git/config"],
                      ["src"], ["src/*.txt"], ["new"], ["src/two.txt"], ["tool\0"], ["src//one.txt"],
                      list(map(str, range(workspace.MAX_CHANGES + 1)))):
            with self.subTest(names=names), self.assertRaises(workspace.ReviewError):
                self.snapshot(files=names)
        self.assertFalse(self.out.exists())

    def test_changed_approval_or_replaced_file_with_same_bytes(self):
        digest = self.snapshot()["scopeSha256"]
        for changes in (dict(files=["tool"]), dict(out=self.root / "elsewhere.tar")):
            with self.assertRaisesRegex(workspace.ReviewError, "different_proposal"):
                self.snapshot(digest, **changes)
        replacement = self.root / "replacement"
        replacement.write_bytes(self.first.read_bytes())
        replacement.replace(self.first)
        with self.assertRaisesRegex(workspace.ReviewError, "different_proposal"):
            self.snapshot(digest)
        self.assertFalse(self.out.exists())

    def test_changed_file_during_write_discards_staging_file(self):
        digest = self.snapshot()["scopeSha256"]
        archive = workspace._archive

        def write(*args):
            value = archive(*args)
            if len(args) == 4:
                self.first.write_bytes(b"interrupted edit")
            return value

        with patch.object(workspace, "_archive", write), self.assertRaisesRegex(
                workspace.ReviewError, "changed_inputs"):
            self.snapshot(digest)
        self.assertEqual(list(self.root.iterdir()), [self.repo])

    def test_file_replaced_after_open_is_refused(self):
        open_fd = os.fdopen
        replacement = self.root / "replacement"
        replacement.write_bytes(self.first.read_bytes())

        def swap(fd, mode):
            stream = open_fd(fd, mode)
            if os.path.samestat(self.first.stat(), os.fstat(fd)):
                replacement.replace(self.first)
            return stream

        with patch.object(os, "fdopen", swap), self.assertRaises(workspace.ReviewError):
            self.snapshot()
        self.assertFalse(replacement.exists())
        self.assertFalse(self.out.exists())

    def test_head_changes_during_plan(self):
        archive = workspace._archive

        def move(*args):
            value = archive(*args)
            self.git("commit", "--allow-empty", "-m", "Different HEAD")
            return value

        with patch.object(workspace, "_archive", move), self.assertRaisesRegex(workspace.ReviewError, "changed_head"):
            self.snapshot()
        self.assertFalse(self.out.exists())

    def test_corrupt_output_and_racing_destination(self):
        digest = self.snapshot()["scopeSha256"]
        archive = workspace._archive

        def mutate(*args):
            value = archive(*args)
            if len(args) == 4:
                args[-1].seek(0)
                args[-1].write(b"unexpected data")
            return value

        with patch.object(workspace, "_archive", mutate), self.assertRaisesRegex(
                workspace.ReviewError, "changed_archive"):
            self.snapshot(digest)
        self.assertFalse(self.out.exists())
        link = os.link

        def race(*args, **kwargs):
            self.out.write_bytes(b"keep")
            link(*args, **kwargs)

        with patch.object(os, "link", race), self.assertRaises(FileExistsError):
            self.snapshot(digest)
        self.assertEqual(self.out.read_bytes(), b"keep")
        self.assertCountEqual(self.root.iterdir(), [self.repo, self.out])

    def test_unsafe_destination(self):
        public = self.root / "public"
        public.mkdir()
        public.chmod(0o755)
        alias = self.root / "alias"
        alias.symlink_to(self.root)
        self.out.symlink_to("dangling")
        for out in (public / "result.tar", self.out, self.repo / "new.tar", alias / "new.tar",
                    self.repo / ".git/new.tar", Path("result.tar"), self.root / "not-tar"):
            with self.subTest(out=out), self.assertRaises(workspace.ReviewError):
                self.snapshot(out=out)

    def test_symlinks_hardlinks_fifos_and_directories_rejected(self):
        self.first.unlink()
        for create in (lambda: self.first.symlink_to(self.tool), lambda: os.link(self.tool, self.first),
                       lambda: os.mkfifo(self.first), self.first.mkdir):
            create()
            with self.assertRaisesRegex(workspace.ReviewError, "unsafe_working_file"):
                self.snapshot()
            if self.first.is_dir():
                self.first.rmdir()
            else:
                self.first.unlink()
        (self.repo / "src").rename(self.root / "other")
        (self.repo / "src").symlink_to(self.root / "other")
        with self.assertRaises(OSError):
            self.snapshot()

    def test_gitlinks_symlink_and_ambiguous_names_rejected(self):
        (self.repo / "link").symlink_to("tool")
        self.commit()
        with self.assertRaisesRegex(workspace.ReviewError, "unsupported_entry"):
            self.snapshot()
        (self.repo / "link").unlink()
        (self.repo / "TOOL").write_text("ambiguous")
        self.commit()
        with self.assertRaisesRegex(workspace.ReviewError, "ambiguous_path"):
            self.snapshot()
        self.git("update-index", "--add", "--cacheinfo", "160000", self.head, "module")
        self.git("commit", "-m", "Gitlink")
        self.head = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(workspace.ReviewError, "unsupported_entry"):
            self.snapshot()

    def test_unsupported_git_features_and_limits(self):
        for field, value, reason in (("MAX_CHANGE", 1, "change_limit"), ("MAX_CHANGED_BYTES", 15, "change_limit"),
                                     ("MAX_ARCHIVE", 512, "archive_limit")):
            with patch.object(workspace, field, value), self.assertRaisesRegex(workspace.ReviewError, reason):
                self.snapshot()
        for path in ("objects/info/alternates", "info/grafts", "shallow"):
            side = self.repo / ".git" / path
            side.parent.mkdir(exist_ok=True, parents=True)
            side.touch()
            with self.assertRaisesRegex(workspace.ReviewError, "unsupported_repository"):
                self.snapshot()
            side.unlink()
        self.git("config", "remote.origin.promisor", "true")
        with self.assertRaisesRegex(workspace.ReviewError, "unsupported_config"):
            self.snapshot()

    def test_nested_repository_and_replacement_refs(self):
        alias = self.root / "alias"
        alias.symlink_to(self.repo)
        with self.assertRaisesRegex(workspace.ReviewError, "noncanonical_repo"):
            self.snapshot(repo=alias)
        marker = self.repo / "src/.git"
        marker.mkdir()
        with self.assertRaisesRegex(workspace.ReviewError, "nested_checkout"):
            self.snapshot()
        marker.rmdir()
        self.git("update-ref", "refs/replace/" + self.head, self.head)
        with self.assertRaisesRegex(workspace.ReviewError, "replacement_objects"):
            self.snapshot()

    def test_batched_sha256_objects_with_long_utf8_names(self):
        self.repo = self.root / "sha256"
        self.repo.mkdir()
        self.git("init", "--template=", "-b", "base", "--object-format=sha256")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        for i in range(513):
            (self.repo / f"part-{i}").write_bytes(str(i).encode())
        name = "résumé-" + "x" * 100
        (self.repo / name).write_bytes(b"original")
        self.commit()
        self.assertEqual(len(self.head), 64)
        self.selected = [name]
        (self.repo / name).write_bytes(b"changed")
        self.snapshot(self.snapshot()["scopeSha256"])
        with tarfile.open(self.out, mode="r:") as archive:
            self.assertEqual(len(archive.getmembers()), 514)
            self.assertEqual(archive.extractfile(name).read(), b"changed")
            self.assertEqual(archive.extractfile("part-512").read(), b"512")

    def test_linked_checkout_uses_its_own_identity(self):
        other = self.root / "linked"
        self.git("worktree", "add", "--detach", str(other), self.head)
        (other / self.selected[0]).write_bytes(self.first.read_bytes())
        (other / "tool").write_bytes(self.tool.read_bytes())
        proposal = self.snapshot()
        linked = self.snapshot(repo=other)
        self.assertEqual(linked["scope"]["artifactSha256"], proposal["scope"]["artifactSha256"])
        self.assertNotEqual(linked["scope"]["source"]["checkout"], proposal["scope"]["source"]["checkout"])
        with self.assertRaisesRegex(workspace.ReviewError, "different_proposal"):
            self.snapshot(proposal["scopeSha256"], repo=other)


if __name__ == "__main__":
    unittest.main()
