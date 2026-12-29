"""Owner evidence and observation checks in the disposable SQLite authority."""

from contextlib import closing
from dataclasses import replace
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import lab
else:
    import lab


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "authority"
        self.host = lab.Lab(self.path)
        self.addCleanup(lambda: self.host.close())
        self.review = lab.Review("sample.fixture", "b" * 64, "project", (("west", "a"),),
                                 tuple(lab.VERSIONS), 16, 200)
        self.gen = self.host.trust(self.review)
        self.call = self.host.connect(self.gen)
        self.target = self.call({"op": "targets"})["targets"][0]

    def restart(self):
        self.host.close()
        self.host = lab.Lab(self.path)
        self.call = self.host.connect(self.gen)

    def start(self, rid="start"):
        return self.call(dict(op="start", id=rid, target=self.target))["session"]

    def interrupt_call(self, req, phase="executed"):
        self.host.crash = phase
        with self.assertRaises(lab.Interrupted):
            self.call(req)
        self.assertEqual(self.call(req), {"status": "unknown"})
        return self.host.unresolved(self.gen)["requests"][0]

    def test_owner_proof_after_restart_for_each_effect(self):
        start = dict(op="start", id="s", target=self.target)
        item = self.interrupt_call(start)
        self.restart()
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "confirmed"})
        session = self.call(start)["session"]
        self.assertEqual(session, item["session"])

        send = dict(op="send", id="m", session=session, text="private message")
        item = self.interrupt_call(send)
        self.assertNotIn(send["text"], json.dumps(item))
        self.assertFalse(self.host.result(self.gen, session, "m", 1))
        self.restart()
        for _ in range(2):
            self.assertEqual(self.host.reconcile(self.gen, item), {"status": "confirmed"})
        self.assertEqual(self.call(dict(send, id="second")), lab.refused("busy"))

        stop = dict(op="interrupt", id="i", session=session, expected="m")
        item = self.interrupt_call(stop)
        self.restart()
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "confirmed"})
        self.assertEqual(self.call({"op": "receipt", "request": send}),
                         {"status": "confirmed", "cancelled": True})
        self.assertFalse(self.host.result(self.gen, session, "m", 1))
        self.assertEqual(self.host.unresolved(self.gen), {"requests": [], "before": None})
        self.assertEqual(self.call(dict(send, id="second")), {"status": "confirmed"})
        self.assertEqual(self.host.abandon(self.gen, item), {"status": "confirmed"})
        self.assertTrue(self.host.result(self.gen, session, "second", 7))
        events = self.host.db.execute("SELECT kind FROM events ORDER BY seq")
        self.assertEqual([row[0] for row in events], ["start", "reconciled", "send", "reconciled",
                                                      "interrupt", "reconciled", "send", "result"])

    def test_reservation_without_evidence_requires_explicit_abandon(self):
        session = self.start()
        send = dict(op="send", id="m", session=session, text="private message")
        item = self.interrupt_call(send, "reserved")
        self.restart()
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "unknown"})
        self.assertEqual(self.call(dict(send, id="other")), lab.refused("unsettled"))
        self.assertEqual(self.host.unresolved(self.gen)["requests"], [item])
        for _ in range(2):
            self.assertEqual(self.host.abandon(self.gen, item), {"status": "abandoned"})
        self.restart()
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "abandoned"})
        self.assertEqual(self.call(send), {"status": "unknown"})
        self.assertEqual(self.call({"op": "receipt", "request": send}), {"status": "unknown"})
        self.assertEqual(self.call(dict(send, id="other")), lab.refused("session"))
        self.assertEqual(self.call(dict(send, text="different")), lab.refused("conflict"))
        self.assertFalse(self.host.result(self.gen, session, "m", 1))
        self.assertEqual(self.call({"op": "snapshot"})["sessions"], [])
        self.assertEqual(self.host.unresolved(self.gen)["requests"], [])
        self.assertNotEqual(session, self.start("replacement"))
        self.assertEqual(self.host.row("SELECT count(*) FROM events WHERE kind='send'")[0], 0)

    def test_exact_record_and_owner_evidence_required(self):
        req = dict(op="start", id="s", target=self.target)
        item = self.interrupt_call(req)
        foreign = self.host.trust(replace(self.review, project="elsewhere"))
        for action in (self.host.reconcile, self.host.abandon):
            self.assertEqual(action(foreign, item), lab.refused("stale"))
            for key, value in item.items():
                changed = dict(item, **{key: value + 1 if type(value) is int else value + "x"})
                self.assertEqual(action(self.gen, changed), lab.refused("stale"))
        for op in ("reconcile", "abandon", "unresolved", "observe"):
            self.assertEqual(self.call({"op": op}), lab.refused("input"))
        # Even a recorded event cannot stand in for a damaged owner receipt.
        for key in ("gen", "id", "input", "op", "session", "target", "expected"):
            with self.subTest(key=key):
                original = self.host.row("SELECT * FROM owner_effects")[key]
                with self.host.db:
                    self.host.db.execute(f"UPDATE owner_effects SET {key}='changed'")
                self.assertEqual(self.host.reconcile(self.gen, item), {"status": "unknown"})
                with self.host.db:
                    self.host.db.execute(f"UPDATE owner_effects SET {key}=?", (original,))
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "confirmed"})

    def test_receipt_outlives_event_window_and_never_reactivates_revoked_scope(self):
        item = self.interrupt_call(dict(op="start", id="pending", target=self.target))
        for index in range(lab.WINDOW):
            self.host.exit(self.gen, self.start(str(index)))
        self.assertEqual(self.call({"op": "events", "after": 0}), {"gap": True})
        cursor = self.call({"op": "snapshot"})["cursor"]
        self.assertEqual(self.host.revoke(self.gen), "revoked")
        replacement = self.host.trust(self.review)
        self.restart()
        self.assertEqual(self.host.reconcile(self.gen, item), {"status": "confirmed"})
        self.assertEqual(self.host.row("SELECT cursor FROM grants WHERE generation=?", self.gen)[0],
                         cursor)
        self.assertEqual(self.call({"op": "snapshot"}), lab.refused("disabled"))
        self.assertEqual(self.host.connect(replacement)({"op": "snapshot"})["sessions"], [])

    def test_operator_paging_during_insert_and_abandon(self):
        def pending(index):
            return self.interrupt_call(dict(op="start", id=str(index), target=self.target), "reserved")

        records = [pending(index) for index in range(2 * lab.PAGE + 1)]
        first = self.host.unresolved(self.gen)
        self.assertEqual(len(first["requests"]), lab.PAGE)
        pending(100)
        self.host.abandon(self.gen, first["requests"][-1])
        self.restart()
        second = self.host.unresolved(self.gen, first["before"])
        third = self.host.unresolved(self.gen, second["before"])
        self.assertEqual(first["requests"] + second["requests"] + third["requests"], records[::-1])
        self.assertIsNone(third["before"])
        for invalid in (False, 0, -1, 2**63, 1.5, "1"):
            with self.assertRaises(ValueError):
                self.host.unresolved(self.gen, invalid)

    def test_abandon_wins_before_owner_execution(self):
        req = dict(op="start", id="s", target=self.target)
        with closing(lab.Lab(self.path)) as operator:
            def intervene(phase):
                if phase == "reserved":
                    item = operator.unresolved(self.gen)["requests"][0]
                    self.assertEqual(operator.abandon(self.gen, item)["status"], "abandoned")

            with patch.object(self.host, "_stop", intervene):
                self.assertEqual(self.call(req), {"status": "unknown"})
        self.assertEqual(self.call(req), {"status": "unknown"})
        self.assertEqual(self.host.row("SELECT count(*) FROM events WHERE kind='start'")[0], 0)

    def test_late_confirmation_cannot_settle_next_request(self):
        session = self.start()
        send = dict(op="send", id="first", session=session, text="message")
        with closing(lab.Lab(self.path)) as operator:
            def intervene(phase):
                if phase == "executed":
                    item = operator.unresolved(self.gen)["requests"][0]
                    self.assertEqual(operator.reconcile(self.gen, item)["status"], "confirmed")
                    self.assertTrue(operator.result(self.gen, session, "first", 1))
                    operator.crash = "reserved"
                    with self.assertRaises(lab.Interrupted):
                        operator.connect(self.gen)(dict(send, id="second"))

            with patch.object(self.host, "_stop", intervene):
                self.assertEqual(self.call(send), {"status": "confirmed"})
        self.assertEqual(self.call(dict(send, id="third")), lab.refused("unsettled"))
        self.assertEqual(self.host.unresolved(self.gen)["requests"][0]["id"], "second")

    def test_lifecycle_does_not_authorize_prompt_answers_or_replace_results(self):
        session = self.start()
        send = dict(op="send", session=session, id="message", text="private")
        self.call(send)
        cursor = self.call({"op": "snapshot"})["cursor"]

        def observe(seq, kind):
            return self.host.observe(self.gen, session, send["id"], seq, kind)

        self.assertFalse(observe(True, "attention"))
        self.assertFalse(self.host.observe(self.gen, session, [], 1, "attention"))
        self.assertFalse(observe(1, "answer"))
        self.assertFalse(observe(2, "turn_started"))
        self.assertTrue(observe(1, "turn_started"))
        self.assertTrue(observe(1, "turn_started"))
        self.assertFalse(observe(1, "turn_ended"))
        self.assertTrue(observe(2, "attention"))
        self.restart()
        self.assertEqual(self.call({"op": "snapshot"})["sessions"][0]["status"],
                         {"turn": "running", "attention": True})
        self.assertFalse(observe(1, "turn_started"))
        self.assertTrue(observe(3, "attention_cleared"))
        self.assertTrue(observe(4, "turn_ended"))
        page = self.call({"op": "events", "after": cursor})
        self.assertEqual([event["kind"] for event in page["events"]],
                         ["turn_started", "attention", "attention_cleared", "turn_ended"])
        self.assertEqual(self.call({"op": "receipt", "request": send}), {"status": "confirmed"})
        self.assertEqual(self.call(dict(send, id="next")), lab.refused("busy"))
        self.assertTrue(self.host.result(self.gen, session, send["id"], 12))
        self.assertEqual(self.call({"op": "snapshot"})["sessions"], [{"handle": session, "active": None}])
        self.call(dict(send, id="next"))
        self.assertFalse(observe(5, "attention"))
        self.assertFalse(self.host.observe("elsewhere", session, "next", 1, "attention"))
        self.assertTrue(self.host.observe(self.gen, session, "next", 1, "attention"))
        self.assertTrue(self.host.exit(self.gen, session))
        self.assertFalse(self.host.observe(self.gen, session, "next", 2, "turn_ended"))

    def test_status_survives_gap_and_maximum_snapshot_fits_wire(self):
        self.assertEqual(lab.negotiate({"snapshot": (1, 0), "events": (1, 1)}), ("events", "snapshot"))
        for index in range(self.review.parallel):
            session = self.start(str(index))
            rid = f"{index:064d}"
            self.call(dict(op="send", session=session, id=rid, text="a"))
            self.assertTrue(self.host.observe(self.gen, session, rid, 1, "turn_started"))
            self.assertTrue(self.host.observe(self.gen, session, rid, 2, "attention"))
        self.assertEqual(self.call({"op": "events", "after": 0}), {"gap": True})
        snapshot = self.call({"op": "snapshot"})
        self.assertEqual(len(snapshot["sessions"]), self.review.parallel)
        self.assertLessEqual(len(json.dumps(snapshot).encode()), 4096)
        for row in snapshot["sessions"]:
            self.assertEqual(row["status"], {"turn": "running", "attention": True})
