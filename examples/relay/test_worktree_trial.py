"""Run python3 -B -m unittest discover -s examples/relay -p test_worktree_trial.py"""

from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from qualify import build as build_sample
from worktree_trial import Trial, build


class WorktreeTrial(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR") or "/tmp")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def trial(self, rid="relay.52"):
        return Trial(self.root, rid, build_sample)

    def test_driver_is_single_use_and_rejects_nonidentifiers(self):
        with self.assertRaises(ValueError):
            self.trial("../outside")
        self.assertEqual(list(self.root.iterdir()), [])
        report = build(self.root, "relay.52", build_sample)
        self.assertEqual(report["status"], "confirmed")
        self.assertEqual(report["request"], "relay.52")
        self.assertTrue(report["verified"])
        self.assertNotEqual(report["head"], report["base"])
        with self.assertRaises(FileExistsError):
            self.trial()

    def test_result_binds_checkout_source_artifact_and_check(self):
        trial = self.trial()
        ticket = trial.result()
        self.assertEqual(trial.git("branch", "--show-current", worker=True), b"")
        self.assertEqual(trial.git("rev-parse", "HEAD^", worker=True).strip().decode(), ticket["base"])
        self.assertIsNone(trial.observed_head())
        self.assertEqual(trial.publish(ticket), dict(ticket, status="confirmed"))
        self.assertEqual(trial.observed_head(), ticket["head"])
        self.assertEqual(trial.git("rev-parse", "HEAD").strip().decode(), ticket["base"])
        self.assertEqual(trial.git("status", "--porcelain"), b"")
        message = json.loads(trial.git("show", "-s", "--format=%B", ticket["resultRef"]))
        self.assertEqual(dict(message, head=trial.head), ticket)
        self.assertEqual(message["check"], "stdout=465")
        for name, field in (("sample.py", "input"), ("sample.pyc", "artifact")):
            data = trial.git("show", trial.ref + ":" + name)
            self.assertEqual(sha256(data).hexdigest(), message[field])

    def test_base_moves_at_publication(self):
        trial = self.trial()
        git = trial.git

        def move(*args, **kwargs):
            if args[0] == "update-ref":
                git("commit", "--allow-empty", "-m", "Concurrent base change")
            return git(*args, **kwargs)

        with patch.object(trial, "git", move), self.assertRaises(RuntimeError):
            trial.publish(trial.result())
        self.assertIsNone(trial.observed_head())
        self.assertNotEqual(git("rev-parse", "HEAD").strip().decode(), trial.base)

    def test_never_overwrites_a_competing_ref(self):
        trial = self.trial()
        trial.git("update-ref", trial.ref, trial.base)
        with self.assertRaises(RuntimeError):
            trial.publish(trial.result())
        self.assertEqual(trial.observed_head(), trial.base)

    def test_rejects_foreign_result_even_for_same_request_and_bytecode(self):
        trial = self.trial()
        other = self.root / "other"
        other.mkdir()
        foreign = Trial(other, "relay.52", build_sample).result()
        self.assertEqual(foreign["artifact"], trial.result()["artifact"])
        for record in [foreign, dict(trial.result(), request="relay.42"),
                       dict(trial.result(), verified=False), dict(trial.result(), head=trial.base)]:
            with self.assertRaises(ValueError):
                trial.publish(record)
        self.assertIsNone(trial.observed_head())

    def test_rejects_changed_artifact_or_candidate(self):
        trial = self.trial()
        (trial.checkout / "sample.pyc").write_bytes(b"damaged")
        with self.assertRaisesRegex(ValueError, "bytes changed"):
            trial.publish(trial.result())
        self.assertIsNone(trial.observed_head())
        other = self.trial("relay.53")
        other.git("commit", "--allow-empty", "-m", "Replacement", worker=True)
        with self.assertRaisesRegex(ValueError, "candidate changed"):
            other.publish(other.result())
        self.assertIsNone(other.observed_head())

    def test_lost_reply_never_replays_even_when_ref_is_absent(self):
        for submitted in (True, False):
            trial = self.trial("sent" if submitted else "missing")
            git = trial.git
            calls = []

            def lose(*args, **kwargs):
                if args[0] != "update-ref":
                    return git(*args, **kwargs)
                calls.append(args)
                if submitted:
                    git(*args, **kwargs)
                raise subprocess.TimeoutExpired("git", 5)

            with patch.object(trial, "git", lose):
                with self.assertRaisesRegex(RuntimeError, "do not retry"):
                    trial.publish(trial.result())
                self.assertEqual(trial.observed_head(), trial.head if submitted else None)
                with self.assertRaises(FileExistsError):
                    trial.publish(trial.result())
                self.assertEqual(len(calls), 1)


if __name__ == "__main__":
    unittest.main()
