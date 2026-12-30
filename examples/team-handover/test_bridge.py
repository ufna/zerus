"""Transfer lifecycle under a scripted session owner. No native agents or Team store."""

from contextlib import closing
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import test_check

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import bridge


isolated = unittest.skipUnless(sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1",
                               "requires opt-in Linux Bubblewrap with ZERUS_LAB_BWRAP=1")


class Transfer(unittest.TestCase):
    owner = test_check.Verification.owner

    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name) / "transfer"
        self.cli = self.root.parent / "unused-cli"
        self.machine, self.ticket = test_check.uid(), test_check.uid()
        self.admissions = []
        self.result = 42
        self.transport = self.enterContext(patch.object(bridge.Host, "_run", side_effect=self.owner))
        self.hold = dict(transfer=test_check.uid(), node=3, revision=17, task=test_check.uid(),
                         history_revision="a"*64, attempt=test_check.uid(), digest="b"*64,
                         program=bridge.digest(bridge.PROGRAM.read_bytes()))
        self.snapshot = dict(team_id=test_check.uid(), project="demo", uuid=self.hold["task"],
                             history_revision=self.hold["history_revision"], stage="review",
                             log=[dict(kind="created"), dict(kind="report", text="42")])
        case = dict(nonce=self.hold["transfer"], left=19, right=23, reported=42)
        target = dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp")])
        bridge.stage(self.root, self.hold, self.snapshot, case, target, int(time.time()) + 600)
        self.transport.assert_not_called()

    def step(self):
        return bridge.step(self.root, self.cli, self.hold, self.snapshot)

    def test_cancelled_draft_cannot_enroll_and_reuses_its_discard(self):
        bridge.cancel(self.root)
        bridge.cancel(self.root)
        with self.assertRaises(ValueError):
            bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        self.transport.assert_not_called()
        self.assertFalse((self.root / "operator").exists())
        discard = bridge.release(self.hold, self.snapshot["team_id"])
        self.assertEqual(discard, bridge.release(self.hold, self.snapshot["team_id"]))
        self.assertIsNone(discard["receipt"])
        self.assertEqual(discard["note"], "")

    def test_activation_and_steps_require_unchanged_source_and_generation(self):
        stale = [(dict(self.hold, attempt=test_check.uid()), self.snapshot),
                 (dict(self.hold, revision=18), self.snapshot),
                 (self.hold, dict(self.snapshot, log=self.snapshot["log"][:-1]))]
        for hold, snapshot in stale:
            with self.assertRaises(ValueError):
                bridge.activate(self.root, self.cli, hold, snapshot)
        self.transport.assert_not_called()
        bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        self.transport.reset_mock()
        with self.assertRaises(ValueError):
            bridge.cancel(self.root)
        with self.assertRaises((FileExistsError, ValueError)):
            bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        with patch.object(bridge.Host, "step", side_effect=AssertionError("stale worker invoked")):
            for hold, snapshot in stale:
                with self.assertRaises(ValueError):
                    bridge.step(self.root, self.cli, hold, snapshot)
            path = self.root / "draft"
            original = path.read_bytes()
            changed = bridge.read(path)
            changed["case"]["reported"] = 41
            path.write_bytes(bridge.encode(changed))
            with self.assertRaises(ValueError):
                self.step()
            path.write_bytes(original)
            (self.root / "generation").write_bytes(bridge.encode(test_check.uid()))
            with self.assertRaises(ValueError):
                self.step()
        self.transport.assert_not_called()

    def test_interruption_before_install_can_only_discard_the_draft(self):
        with patch.object(bridge.Host, "install", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        discard = bridge.abandon(self.root, self.cli)
        self.assertEqual(discard, bridge.abandon(self.root, self.cli))
        self.assertIsNone(discard["receipt"])
        self.transport.assert_not_called()
        with self.assertRaises(ValueError):
            bridge.activate(self.root, self.cli, self.hold, self.snapshot)

    def test_changed_case_refuses_before_native_admission_and_allows_clean_discard(self):
        bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        with closing(bridge.Host(self.root / "operator", cli=self.cli)) as host:
            checkpoint = host.state_dir / "checkpoint"
            case = bridge.read(checkpoint)
            checkpoint.write_bytes(bridge.encode(dict(case, left=27)))
        with self.assertRaisesRegex(ValueError, "Changed case"):
            self.step()
        self.assertFalse(self.admissions)
        discard = bridge.abandon(self.root, self.cli)
        self.assertEqual(discard, bridge.abandon(self.root, self.cli))
        self.assertIsNone(discard["receipt"])
        with self.assertRaises(ValueError):
            self.step()

    @isolated
    def test_uncertain_effect_fences_but_cannot_be_called_a_clean_discard(self):
        bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        with patch.object(bridge.Host, "pump"):
            self.assertIsNone(self.step())
        with closing(bridge.Host(self.root / "operator", cli=self.cli)) as host:
            with host.db:
                host.db.execute("UPDATE effects SET state='unknown'")
            with self.assertRaisesRegex(ValueError, "Unresolved effect"):
                bridge.abandon(self.root, self.cli)
            self.assertFalse(host.active(host.generation))
            self.assertEqual([r["action"] for r in host.control()], ["install", "revoke"])
            self.assertFalse((self.root / "cancelled").exists())
            self.assertEqual(host.audit()[0]["state"], "unknown")

    def lose_removal_ack(self):
        bridge.activate(self.root, self.cli, self.hold, self.snapshot)
        remove = bridge.Host.remove

        def lose(host):
            remove(host)
            raise TimeoutError("lost removal reply")

        with patch.object(bridge.Host, "remove", lose), self.assertRaisesRegex(TimeoutError, "lost removal reply"):
            for _ in range(8):
                self.assertIsNone(self.step())
        self.assertEqual(self.admissions, ["start", "send"])
        with closing(bridge.Host(self.root / "operator", cli=self.cli)) as host:
            self.assertEqual([r["action"] for r in host.control()], ["install", "revoke", "remove"])
            self.assertFalse(host.active(host.generation))
            self.assertEqual(len(host.audit()), 2)
        self.transport.side_effect = AssertionError("owner contacted after removal")
        self.enterContext(patch.object(bridge.Host, "step", side_effect=AssertionError("worker restarted")))
        self.enterContext(patch.object(bridge.Host, "pump", side_effect=AssertionError("effects reopened")))
        return bridge.read(self.root / "proof")

    @isolated
    def test_lost_removal_ack_reuses_verified_result_and_native_release_id(self):
        saved = self.lose_removal_ack()
        answer = self.step()
        self.assertEqual(answer, saved["evidence"])
        self.assertEqual((answer["verdict"], answer["result"]), ("accept", 42))
        team = self.snapshot["team_id"]
        release = bridge.release(self.hold, team, answer)
        self.assertEqual(release, bridge.release(self.hold, team, self.step()))
        self.assertEqual(release["receipt"], self.message["request"])
        self.assertEqual(release["expected_revision"], self.hold["revision"])
        self.assertNotEqual(release["request_id"], bridge.release(self.hold, team)["request_id"])
        for changed in (dict(answer, nonce=test_check.uid()), dict(answer, program_digest="c"*64)):
            with self.assertRaises(ValueError):
                bridge.release(self.hold, team, changed)

    @isolated
    def test_recovery_checks_saved_recommendation_against_the_frozen_case_and_audit(self):
        self.result = 0
        saved = self.lose_removal_ack()
        answer = saved["evidence"]
        self.assertEqual((answer["verdict"], answer["result"]), ("return", 0))
        path = self.root / "proof"
        for change in (dict(verdict="accept"), dict(result=False), dict(start_digest="c"*64),
                       dict(digest="d"*64), dict(case_digest="e"*64), dict(wire_digest="f"*64),
                       dict(delivery="unknown"), dict(machine=test_check.uid()), dict(launch=test_check.uid()),
                       dict(generation=test_check.uid()), dict(request=test_check.uid())):
            with self.subTest(change=change):
                path.write_bytes(bridge.encode(dict(saved, evidence=dict(answer, **change))))
                with self.assertRaises(ValueError):
                    self.step()
        path.write_bytes(bridge.encode(saved))
        self.assertEqual(self.step(), answer)


if __name__ == "__main__":
    unittest.main()
