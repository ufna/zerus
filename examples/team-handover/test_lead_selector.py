"""The selector sees only the offer and cannot supply its own authority."""

import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import lead_selector as subject


isolated = unittest.skipUnless(sys.platform == "linux" and any(
    os.environ.get(name) == "1" for name in ("ZERUS_LAB_BWRAP", "ZERUS_TEST_BWRAP")),
    "requires opt-in Linux Bubblewrap")


class LeadSelector(unittest.TestCase):
    def setUp(self):
        self.offer = dict(ready=[1, 2], members=[3, 4])

    def test_refuse_malformed_offers_before_starting_a_worker(self):
        with patch.object(subject, "_run") as run:
            for change in (dict(team="private"), dict(ready=[]), dict(ready=[1, 2, 3]),
                           dict(members=[3, 3]), dict(ready=[True, 2]), dict(ready=[0, 1]),
                           dict(members=["3", 4]), dict(members=[2**32, 4])):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    subject.choose(dict(self.offer, **change))
            run.assert_not_called()

    def test_reject_unoffered_or_malformed_selections(self):
        for reply in (None, {}, dict(node=1, member=2), dict(node=3, member=4),
                      dict(node=True, member=4), dict(node=1, member="3"),
                      dict(node=2, member=4, command="send")):
            with self.subTest(reply=reply), patch.object(subject, "_run", return_value=reply) as run:
                with self.assertRaisesRegex(ValueError, "Invalid selection"):
                    subject.choose(self.offer)
                run.assert_called_once_with(self.offer)

    def test_worker_failure_has_no_fallback(self):
        with patch.object(subject, "_run", side_effect=TimeoutError) as run:
            with self.assertRaises(TimeoutError):
                subject.choose(self.offer)
            run.assert_called_once_with(self.offer)

    @isolated
    def test_same_policy_chooses_both_ids(self):
        self.assertEqual(subject.choose(dict(ready=[1, 2], members=[1, 2])), dict(node=2, member=2))
        self.assertEqual(subject.choose(dict(ready=[2, 1], members=[4, 3])), dict(node=1, member=3))

    @isolated
    def test_guest_cannot_request_a_session_operation(self):
        with patch.object(subject, "STEP", b"\ndef step(path, call): return call({'op':'targets'})\n"):
            with self.assertRaisesRegex(subject.channel.ProtocolError, "no host operations"):
                subject.choose(self.offer)


if __name__ == "__main__":
    unittest.main()
