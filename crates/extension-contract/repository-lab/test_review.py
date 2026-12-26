"""Cross-layer checks, including the boundary between two rollback histories."""

import fcntl
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from editions import Publisher, tool_path
from loopback import Mirror
from rehearsal import rehearse
from repository import Repository
from review import Refused, refresh


class ReviewTests(unittest.TestCase):
    def setUp(self):
        self.home = Path(self.enterContext(TemporaryDirectory()))
        self.author = Publisher()
        self.repo = Repository()
        self.first = self.author.issue(tool_path(), 1)
        self.files = self.repo.publish(self.first)
        self.mirror = self.enterContext(Mirror(self.files))
        self.history = self.home / "last.json"

    def refresh(self):
        return refresh(self.home, self.mirror.origin, self.repo.bootstrap, self.author.key)

    def test_refused_first_use_never_trusts_the_mirror_root(self):
        other = Repository()
        self.mirror.files = other.publish(self.first)
        with self.assertRaisesRegex(Refused, "metadata"):
            self.refresh()
        self.assertNotIn("/metadata/1.root.json", self.mirror.requests)
        self.assertEqual(json.loads(self.history.read_bytes())["sequence"], 0)
        self.mirror.files = self.files
        self.assertEqual(self.refresh(), self.first)

    def test_anchor_changes_require_a_new_fixture(self):
        self.refresh()
        self.mirror.requests.clear()
        for root, key in [(Repository().bootstrap, self.author.key),
                          (self.repo.bootstrap, Publisher().key)]:
            with self.assertRaisesRegex(Refused, "source"):
                refresh(self.home, self.mirror.origin, root, key)
        self.assertEqual(self.mirror.requests, [])

    def test_malformed_or_lost_receipt_fails_before_network(self):
        self.refresh()
        self.mirror.requests.clear()
        for broken in (b"{}", b"x" * 2048, b"false", None):
            if broken is None:
                self.history.unlink()
            else:
                self.history.write_bytes(broken)
            with self.assertRaisesRegex(Refused, "history"):
                self.refresh()
        self.assertEqual(self.mirror.requests, [])

    def test_second_writer_does_not_start_a_refresh(self):
        with (self.home / "writer.lock").open("a+b") as owner:
            fcntl.flock(owner, fcntl.LOCK_EX)
            with self.assertRaisesRegex(Refused, "busy"):
                self.refresh()
        self.assertEqual(self.mirror.requests, [])
        self.assertEqual(self.refresh(), self.first)

    def test_commit_failure_preserves_edition_and_newer_metadata(self):
        self.refresh()
        before = self.history.read_bytes()
        second = self.author.issue(tool_path(), 2)
        update = self.repo.publish(second)
        self.mirror.files = update
        replace = os.replace

        def fail_receipt(src, dst, *args, **kwargs):
            if dst == self.history:
                raise OSError("fixture refuses receipt replacement")
            return replace(src, dst, *args, **kwargs)

        with patch("review.os.replace", side_effect=fail_receipt):
            with self.assertRaisesRegex(Refused, "commit"):
                self.refresh()
        self.assertEqual(self.history.read_bytes(), before)
        self.assertEqual({p.name for p in self.home.iterdir()}, {"metadata", "last.json", "writer.lock"})
        # The publisher checkpoint did not advance, but TUF saw a newer timestamp.
        self.mirror.files = self.files
        with self.assertRaisesRegex(Refused, "metadata"):
            self.refresh()
        self.mirror.files = update
        self.assertEqual(self.refresh(), second)


class EndToEndTests(unittest.TestCase):
    def test_rehearsal(self):
        report = rehearse()
        self.assertEqual(len(report), len({row["case"] for row in report}))
        self.assertEqual([row["lastAccepted"] for row in report if row["result"] == "verified"],
                         [40, 40, 41, 42, 42, 42])
        self.assertEqual(sum(row["result"] != "verified" for row in report), 17)

    def test_comparison_rejects_drift_before_the_first_outage(self):
        # A different request count alone must pass. A changed floor on
        # the very next (unchanged) refresh must stop the comparison.
        same = {"result": "verified", "lastAccepted": 40, "targetRequested": True, "requests": 12}
        with patch("rehearsal.native_review", side_effect=[same, {**same, "lastAccepted": 0}]):
            with self.assertRaisesRegex(AssertionError, "unchanged: lastAccepted differed"):
                rehearse(compare=True)
