"""Verify an advisory election without sessions, credentials or a Teams writer."""

from copy import deepcopy
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    import replacement as subject


isolated = unittest.skipUnless(sys.platform == "linux" and any(
    os.environ.get(name) == "1" for name in ("ZERUS_LAB_BWRAP", "ZERUS_TEST_BWRAP")),
    "requires opt-in Linux Bubblewrap")


def uid():
    return str(uuid.uuid4())


class Replacement(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name) / "election"
        self.source = dict(team=uid(), expected_revision=19, node=1, task=dict(project="private project", uuid=uid()),
                           history_revision="a"*64, member="m1", attempt=uid(), candidates=["m2", "m3", "m4"])

    def test_only_eligible_alternatives_and_exact_source_fields_can_be_staged(self):
        invalid = [dict(team="other"), dict(expected_revision=False), dict(node=0), dict(node=2**32),
                   dict(history_revision="f"*63), dict(task=dict(self.source["task"], text="secret")),
                   dict(task=dict(project="", uuid=uid())), dict(attempt="00000000-0000-1000-8000-000000000001"),
                   dict(member="!local"), dict(authority=True)]
        for candidates in ([], ["m1"], ["m2", "m2"], ["a" * 65], ["a b"], [True], ["m2", "m3\n"],
                           [f"member{i}" for i in range(201)]):
            invalid.append(dict(candidates=candidates))
        for change in invalid:
            with self.subTest(change=change), self.assertRaises(ValueError):
                subject.stage(self.root, dict(self.source, **change))
        self.assertFalse(self.root.exists())

    def test_draft_program_and_order_are_pinned_before_execution(self):
        with patch.object(subject, "_run", side_effect=AssertionError("unexpected execution")):
            approval = subject.stage(self.root, self.source)
            for change in (dict(team=uid()), dict(expected_revision=20), dict(history_revision="b"*64),
                           dict(node=True), dict(member="m5"), dict(attempt=uid()), dict(candidates=["m2"]),
                           dict(candidates=["m3", "m2", "m4"]), dict(task=dict(self.source["task"], uuid=uid()))):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    subject.choose(self.root, dict(self.source, **change), approval)
            with patch.object(subject, "PROGRAM", Path(__file__)), self.assertRaises(ValueError):
                subject.choose(self.root, self.source, approval)
            (self.root / "draft").write_text("{}")
            with self.assertRaisesRegex(ValueError, "Draft changed"):
                subject.choose(self.root, self.source, approval)

    @isolated
    def test_only_opaque_handles_cross_the_boundary_and_recovery_needs_approval(self):
        approval = subject.stage(self.root, self.source)
        persist = subject.record

        def lose_reply(path, value):
            persist(path, value)
            if path == self.root / "choice":
                raise TimeoutError("lost response after committing the choice")

        with patch.object(subject, "_run", wraps=subject._run) as run, patch.object(subject, "record", lose_reply):
            with self.assertRaises(TimeoutError):
                subject.choose(self.root, self.source, approval)
        event = run.call_args.args[1]
        self.assertEqual(set(event), {"election", "options"})
        self.assertEqual(len(set(event["options"])), 3)
        for key in [event["election"], *event["options"]]:
            self.assertRegex(key, "^[0-9a-f]{32}$")
        with patch.object(subject, "_run", side_effect=AssertionError("reran after lost reply")):
            command = subject.choose(self.root, self.source, approval)
            self.assertEqual(subject.choose(self.root, self.source, approval), command)
            other = subject.stage(self.root.with_name("another"), self.source)
            for denied in (None, "", "0"*64, other):
                with self.assertRaises(ValueError):
                    subject.choose(self.root, self.source, denied)
            with self.assertRaises(ValueError):
                subject.choose(self.root, dict(self.source, attempt=uid()), approval)
        self.assertFalse(approval in json.dumps([event, command]))
        self.assertFalse(any(approval in p.read_text() for p in self.root.iterdir()))
        self.assertEqual(set(command), {"team", "expected_revision", "request_id", "node", "member", "reason",
                                        "task", "history_revision", "attempt", "from_member"})
        self.assertEqual(uuid.UUID(command["request_id"]).version, 5)
        self.assertEqual(command["from_member"], "m1")
        self.assertIn(command["member"], self.source["candidates"])
        for field in ("team", "expected_revision", "node", "task", "history_revision", "attempt"):
            self.assertEqual(command[field], self.source[field])

    def test_selection_belongs_to_the_guest_but_a_recorded_choice_cannot_be_substituted(self):
        for index in (0, 1):
            root = self.root.with_name(str(index))
            approval = subject.stage(root, self.source)

            def pick(program, event):
                return dict(election=event["election"], choice=event["options"][index])

            with patch.object(subject, "_run", side_effect=pick) as run:
                command = subject.choose(root, self.source, approval)
            self.assertEqual(command["member"], self.source["candidates"][index])
            path = root / "choice"
            receipt = json.loads(path.read_bytes())
            receipt["value"]["choice"] = run.call_args.args[1]["options"][1-index]
            path.write_bytes(subject.encode(receipt))
            with self.assertRaisesRegex(ValueError, "Choice changed"):
                subject.choose(root, self.source, approval)

    def test_unoffered_handle_wrong_election_and_extra_authority_are_refused(self):
        approval = subject.stage(self.root, self.source)
        for change in (dict(choice="0"*32), dict(election="0"*32), dict(member="m3")):
            def forged(program, event):
                return dict({"election": event["election"], "choice": event["options"][0]}, **change)
            with patch.object(subject, "_run", forged), self.assertRaisesRegex(ValueError, "Unexpected choice"):
                subject.choose(self.root, self.source, approval)
            self.assertFalse((self.root / "choice").exists())

    @isolated
    def test_changed_draft_during_selection_cannot_publish(self):
        approval = subject.stage(self.root, self.source)
        run = subject._run

        def changed(program, event):
            choice = run(program, event)
            (self.root / "draft").write_text("{}")
            return choice

        with patch.object(subject, "_run", changed), self.assertRaisesRegex(ValueError, "Draft changed"):
            subject.choose(self.root, self.source, approval)
        self.assertFalse((self.root / "choice").exists())

    @isolated
    def test_single_candidate_and_full_roster_use_the_same_isolated_selector(self):
        for count in (1, 200):
            root = self.root.with_name(str(count))
            source = dict(self.source, candidates=[f"alternative{i}" for i in range(count)])
            original = deepcopy(source)
            approval = subject.stage(root, source)
            command = subject.choose(root, source, approval)
            self.assertIn(command["member"], source["candidates"])
            command["task"]["uuid"] = uid()
            self.assertEqual(source, original)

    @isolated
    def test_even_an_approved_guest_cannot_call_the_host(self):
        program = self.root.parent / "callback.py"
        program.write_text("def step(path, call):\n    return call({'op':'targets'})\n")
        with patch.object(subject, "PROGRAM", program):
            approval = subject.stage(self.root, self.source)
            with self.assertRaisesRegex(subject.channel.ProtocolError, "no host operations"):
                subject.choose(self.root, self.source, approval)
        self.assertFalse((self.root / "choice").exists())


if __name__ == "__main__":
    unittest.main()
