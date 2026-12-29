import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from review_git import ReviewError, git, packet


MAIN = "refs/heads/main"


class ReviewGitTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.repo = Path(scratch.name) / "repo"
        self.repo.mkdir()
        self.run_git("init", "--template=", "-b", "main")
        self.run_git("config", "user.name", "Fixture")
        self.run_git("config", "user.email", "fixture@example.invalid")
        (self.repo / "heading.txt").write_bytes(b"Seats\n")
        (self.repo / "seats.txt").write_bytes(b"North 18\nSouth 42\nTotal 60\n")
        self.base = self.commit("First report")
        self.run_git("switch", "-c", "candidate")

    def run_git(self, *args, data=b""):
        return git(self.repo, *args, data=data).decode().strip()

    def commit(self, message):
        self.run_git("add", "-A")
        self.run_git("commit", "-m", message)
        return self.run_git("rev-parse", "HEAD")

    def revised(self):
        (self.repo / "heading.txt").write_bytes(b"Seats by region\n")
        (self.repo / "seats.txt").write_bytes(b"North 18\nSouth 43\nTotal 61\n")
        return self.commit("Update the seat report")

    def test_exact_packet_ignores_worktree_attributes_and_replacements(self):
        candidate = self.revised()
        original = packet(self.repo, MAIN, candidate)
        (self.repo / ".gitattributes").write_bytes(b"*.txt -diff\n")
        (self.repo / "seats.txt").write_bytes(b"dirty\n")
        self.run_git("replace", candidate, self.base)
        with patch.dict(os.environ, {"GIT_DIR": "/invalid", "PATH": "/invalid",
                                     "GIT_CONFIG_COUNT": "999", "GIT_TRACE": "1"}):
            self.assertEqual(packet(self.repo, MAIN, candidate), original)
        self.assertEqual((self.repo / "seats.txt").read_bytes(), b"dirty\n")
        doc = json.loads(original)
        self.assertRegex(doc["repo"], "^[a-f0-9]{64}$")
        self.assertEqual(doc, {
            "base": self.base, "commit": candidate, "tree": self.run_git("rev-parse", "HEAD^{tree}"),
            "v": 1, "repo": doc["repo"], "ref": MAIN, "message": "Update the seat report\n",
            "changes": [
                {"path": "heading.txt", "before": "Seats\n", "after": "Seats by region\n"},
                {"path": "seats.txt", "before": "North 18\nSouth 42\nTotal 60\n",
                 "after": "North 18\nSouth 43\nTotal 61\n"},
            ],
        })
        self.assertEqual(next(iter(doc)), "changes")
        self.assertEqual(list(doc["changes"][0]), ["path", "before", "after"])
        self.assertEqual(original, json.dumps(doc, indent=2).encode() + b"\n")

    def test_add_delete_empty_and_exact_utf8(self):
        (self.repo / "added").mkdir()
        (self.repo / "added/empty").touch()
        (self.repo / "added/title").write_bytes("Зал\r\n\t".encode())
        (self.repo / "heading.txt").unlink()
        result = packet(self.repo, MAIN, self.commit("A title\n\nFull message"))
        self.assertIn("Зал".encode(), result)
        self.assertEqual(json.loads(result)["message"], "A title\n\nFull message\n")
        self.assertEqual(json.loads(result)["changes"], [
            {"path": "added/empty", "before": None, "after": ""},
            {"path": "added/title", "before": None, "after": "Зал\r\n\t"},
            {"path": "heading.txt", "before": "Seats\n", "after": None},
        ])

    def test_common_directory_and_exact_worktree_root(self):
        candidate = self.revised()
        expected = packet(self.repo, MAIN, candidate)
        copy = self.repo.parent / "copy"
        shutil.copytree(self.repo, copy)
        self.assertNotEqual(packet(copy, MAIN, candidate), expected)
        linked = self.repo.parent / "linked"
        self.run_git("worktree", "add", "--detach", str(linked), self.base)
        self.assertEqual(packet(linked, MAIN, candidate), expected)
        (self.repo / "sub").mkdir()
        with self.assertRaisesRegex(ReviewError, "^invalid_repository$"):
            packet(self.repo / "sub", MAIN, candidate)

    def test_direct_ref_full_commit_and_one_parent(self):
        candidate = self.revised()
        self.run_git("symbolic-ref", "refs/heads/alias", MAIN)
        self.run_git("tag", "-a", "label", candidate, "-m", "Indirect")
        for ref in ("main", "HEAD", "refs/tags/label", MAIN + "~1", "refs/heads/alias"):
            with self.subTest(ref), self.assertRaisesRegex(ReviewError, "^invalid_ref$"):
                packet(self.repo, ref, candidate)
        for oid in (candidate[:12], candidate.upper(), self.run_git("rev-parse", "label"), "0" * 40):
            with self.subTest(oid), self.assertRaisesRegex(ReviewError, "^invalid_commit$"):
                packet(self.repo, MAIN, oid)
        for parents in (["-p", candidate], ["-p", self.base, "-p", candidate]):
            oid = self.run_git("commit-tree", "HEAD^{tree}", *parents, "-m", "Indirect")
            with self.assertRaisesRegex(ReviewError, "^not_direct_child$"):
                packet(self.repo, MAIN, oid)

    def test_invalid_text_messages_and_size_are_never_truncated(self):
        for data, code in ((b"\x00", "unsafe_text"), (b"\xff", "unsafe_text"),
                           ("\u202e".encode(), "unsafe_text"), (b"x" * 700, "packet_too_large"),
                           (b"y" * 20000, "packet_too_large")):
            (self.repo / "heading.txt").write_bytes(data)
            self.run_git("add", "heading.txt")
            candidate = self.run_git("commit-tree", self.run_git("write-tree"), "-p", self.base,
                                     "-m", "Changed")
            with self.subTest(code), self.assertRaisesRegex(ReviewError, f"^{code}$"):
                packet(self.repo, MAIN, candidate)
        (self.repo / "heading.txt").write_bytes(b"Valid title\n")
        with self.assertRaisesRegex(ReviewError, "^unsafe_text$"):
            packet(self.repo, MAIN, self.commit("Hidden\u200btext"))

    def test_raw_tree_rejects_bad_modes_paths_and_empty_subtrees(self):
        blob = self.run_git("rev-parse", "HEAD:seats.txt")
        empty = self.run_git("mktree")
        for mode, name, oid, code in (
            ("100755", "run", blob, "unsupported_change"),
            ("100664", "odd-mode", blob, "unsupported_change"),
            ("120000", "link", blob, "unsupported_change"),
            ("160000", "module", self.base, "unsupported_change"),
            ("40000", "empty", empty, "unsupported_change"),
            ("100644", ".GiT", blob, "unsafe_path"),
            ("100644", "a\nb", blob, "unsafe_path"),
            ("100644", "..", blob, "unsafe_path"),
        ):
            raw = f"{mode} {name}\0".encode() + bytes.fromhex(oid)
            tree = self.run_git("hash-object", "--literally", "-w", "-t", "tree", "--stdin", data=raw)
            oid = self.run_git("commit-tree", tree, "-p", self.base, "-m", "Unsupported")
            with self.subTest(name), self.assertRaisesRegex(ReviewError, f"^{code}$"):
                packet(self.repo, MAIN, oid)

    def test_bound_output_timeout_and_suppress_hooks(self):
        with self.assertRaisesRegex(ReviewError, "^git_output_limit$"):
            git(self.repo, "rev-parse", "HEAD", limit=8)
        with self.assertRaisesRegex(ReviewError, "^git_timeout$"):
            git(self.repo, "rev-parse", "HEAD", timeout=0)
        marker = self.repo / "fired"
        hook = self.repo / ".git/hooks/reference-transaction"
        hook.parent.mkdir(exist_ok=True)
        hook.write_bytes(b"#!/bin/sh\ntouch fired\n")
        hook.chmod(0o755)
        command = f"create refs/heads/test {self.base}\n".encode()
        git(self.repo, "update-ref", "--stdin", data=command)
        self.run_git("config", "hook.example.event", "reference-transaction")
        self.run_git("config", "hook.example.command", "touch fired")
        with self.assertRaisesRegex(ReviewError, "^git_failed$"):
            git(self.repo, "update-ref", "--stdin", data=command.replace(b"test", b"second"))
        self.assertFalse(marker.exists())
        self.assertEqual(self.run_git("for-each-ref", "refs/heads/second"), "")


if __name__ == "__main__":
    unittest.main()
