"""Attention from the guest's own checkpoint. No operator credentials or sessions."""

import unittest
from unittest.mock import patch

import test_whitewh
import whitewh as w


EVENT = {"features": ["notices/1"]}
PRIVATE = "private task or request"


class Notices(unittest.TestCase):
    def setUp(self):
        self.app = test_whitewh.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.path, self.click = self.app.path, self.app.click

    def snapshot(self):
        return {p.name: (p.stat().st_mtime_ns, p.read_bytes()) for p in self.path.parent.iterdir()}

    def read(self):
        before = self.snapshot()
        with patch.object(w, "store", side_effect=AssertionError), patch.object(
                w, "elapsed_by_slot", side_effect=AssertionError):
            old = w.groups(self.path, {})
            self.assertNotIn("notices", old)
            self.assertEqual(w.groups(self.path, {"features": ["other/1"]}), old)
            current = w.groups(self.path, EVENT)
            self.assertEqual(w.groups(self.path, EVENT), current)
        self.assertEqual(self.snapshot(), before)
        labels = current.pop("notices")
        self.assertEqual(current, old)
        self.assertIs(type(labels), list)
        self.assertLessEqual(len(labels), 8)
        self.assertEqual(len(set(labels)), len(labels))
        for label in labels:
            self.assertIs(type(label), str)
            self.assertTrue(w.plain(label, 96))
            for value in [PRIVATE, *self.app.owner.targets, *self.app.owner.handles]:
                self.assertNotIn(value, label)
        return labels

    def test_feature_is_explicit_and_never_opens_or_migrates_a_draft(self):
        self.assertEqual(w.API["notices"], 1)
        self.assertEqual(w.groups(self.path, {}), {"groups": []})
        self.assertEqual(self.read(), [])
        with patch.object(w, "PLAN", {"name": PRIVATE}):
            self.assertIn("draft", self.read()[0])
        with patch.object(w, "TRANSFER", {"cutover": {"commands": []}}):
            self.assertIn("draft", self.read()[0])
        self.assertFalse(self.path.exists())
        self.click("add", PRIVATE)
        self.assertEqual(w.groups(self.path, {}), {"groups": []})
        with patch.object(w, "RESULT_TEXT_BYTES", 384):
            self.assertIn("Phases (1)", self.read()[0])
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1,)])

    def test_solo_decision_survives_exhaustion_and_legacy_group_stays_identical(self):
        self.click("add", PRIVATE)
        self.app.use(1, "solo")
        self.click("approve")
        self.app.step()
        # Leave exactly enough operations for Work and Verify on this slot.
        with w.store(self.path) as db:
            p = w.Project(db)
            p.meta["effects"] = 126
            p.save()
        gate = self.app.state("waiting")
        self.assertEqual((gate["gate"], gate["effects"]), ("decide", 128))
        self.assertEqual(list(self.app.owner.requests), ["start-2", "work-1-1", "verify-1-1"])
        labels = self.read()
        self.assertEqual(len(labels), 2)
        self.assertIn("Decision needed for task #1", labels[0])
        self.assertIn("Workflow / Waiting for you", labels[0])
        self.assertIn("limit reached (128)", labels[1])
        self.assertNotIn(gate["ticket"], str(labels))
        member = dict(handle=self.app.owner.handles[1], label="Worker A", primary=False)
        self.assertEqual(w.groups(self.path, {}), dict(
            groups=[dict(id="team", label="WhiteWh Teams", members=[member])], memberTabs=1))
        self.click("workflow")
        self.assertIn({"id": "waiting", "label": "Waiting for you"}, self.app.view()["actions"])
        self.click("waiting")
        self.click("accept")
        self.assertEqual(self.read(), [])

    def test_operator_and_local_git_gates_never_disclose_tickets(self):
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("home")
        self.click("add", PRIVATE)
        self.app.use(1, "publish")
        self.click("approve")
        ticket = self.app.state("build")["ticket"]
        self.assertIn("Operator build", self.read()[0])
        self.assertNotIn(ticket, str(self.read()))
        note = dict(request=test_whitewh.token(), value=ticket + " pass " + "a" * 64)
        self.assertEqual(w.notify(self.path, note), {"status": "applied"})
        waiting = self.app.state("waiting")
        self.assertIn("Git update", self.read()[0])
        self.assertNotIn(waiting["ticket"], str(self.read()))

    def test_lead_request_then_answer_and_acknowledgement(self):
        for key in ("workflow", "operations", "inbox"):
            self.click(key)
        self.click("question", PRIVATE)
        self.assertEqual(self.read(), [])
        self.app.step()
        self.assertEqual(self.read(), [])
        self.app.state("draft")
        self.assertIn("Lead replies to review (1)", self.read()[0])
        self.click("ack")
        self.assertEqual(self.read(), [])

    def test_lead_request_age_includes_queue_and_startup_without_sending_a_reminder(self):
        owner = self.app.owner
        owner.hold.add("consult-0-1")
        for key in ("workflow", "operations", "inbox"):
            self.click(key)
        with patch.object(w, "now", return_value=1000) as clock:
            self.click("question", PRIVATE)
            self.click("inbox")
            for at in (999, 2199):
                clock.return_value = at
                self.assertEqual(self.read(), [])
                self.assertNotIn("20 min", str(self.app.view()))
            clock.return_value = 2200
            labels = self.read()
            self.assertEqual(len(labels), 1)
            self.assertIn("Lead inbox / 1 pending 20 min or more", labels[0])
            self.assertIn("Workflow / Team operations", labels[0])
            self.assertIn("Queued / 20 min or more", str(self.app.view()))
            self.assertFalse(owner.requests)
            self.app.step()
            self.assertIn("Starting / 20 min or more", str(self.app.view()))
            self.assertEqual(self.read(), labels)
            self.app.step()
            self.assertIn("Running / 20 min or more", str(self.app.view()))
            clock.return_value += 7200
            self.assertEqual(self.read(), labels)
            self.click("operations")
            self.click("workflow")
            self.click("waiting")
            self.assertIn("1 pending (1 for 20 min or more)", str(self.app.view()))
            owner.replies["consult-0-1"]["result"] = 1
            self.app.state("draft")
            self.assertNotIn("20 min", str(self.app.view()))
            self.assertIn("Lead replies to review (1)", self.read()[0])
            self.assertEqual(list(owner.requests), ["start-1", "consult-0-1"])

    def test_only_old_pending_requests_count_across_the_whole_inbox(self):
        states = ["queued", "starting", "running", "ready", "answered", "failed", "deferred", "read"]
        with w.store(self.path) as db:
            p = w.Project(db)
            p.meta["inbox"] = [dict(id=i, state=state, created=1000, wire=PRIVATE)
                               for i, state in enumerate(states * 4, 1)]
            p.meta["inbox"][0]["created"] = 1001
            p.save()
        with patch.object(w, "now", return_value=2200):
            labels = self.read()
            self.assertEqual(len(labels), 1)
            self.assertIn("11 pending 20 min or more / 8 to review", labels[0])

    def test_missing_receipt_and_private_error_are_not_repeated(self):
        self.click("add", PRIVATE)
        self.click("approve")
        self.app.owner.before = "start-2"
        with self.assertRaises(test_whitewh.LostReply):
            self.app.step()
        self.app.state("blocked")
        self.assertIn("Blocked", self.read()[0])
        self.assertFalse(self.app.owner.requests)

    def test_normal_wait_and_retired_slot_are_quiet(self):
        self.click("add", PRIVATE)
        self.click("approve")
        self.click("open", "1")
        self.click("park", "after 2")
        self.assertEqual(self.read(), [])
        self.click("unpark")
        self.click("park", "external " + PRIVATE)
        self.assertIn("External check", self.read()[0])
        self.click("unpark")
        self.app.state("done")
        with w.store(self.path) as db:
            p = w.Project(db)
            p.meta["unavailable"] = [3]
            p.save()
        self.assertEqual(self.read(), [])

    def test_attention_cap_preserves_concurrent_decisions(self):
        self.click("add", PRIVATE)
        self.app.use(1, "desktop")
        self.click("approve")
        self.app.state("waiting")
        with w.store(self.path) as db:
            p = w.Project(db)
            p.meta.update(paused=True, unavailable=[3], effects=128, error=PRIVATE,
                          inbox=[dict(state="ready", text=PRIVATE), dict(state="queued", created=1, text=PRIVATE)],
                          proposal=dict(state="ready"))
            p.meta["phases"].append(w.phase(PRIVATE))
            for n, state in enumerate(("held", "parked", "queued"), 2):
                p.tasks[n] = dict(p.tasks[1], n=n, state=state, phase=2 if state == "queued" else 1)
            p.tasks[3]["park"] = dict(kind="external", note=PRIVATE)
            p.save()
        labels = self.read()
        self.assertEqual(len(labels), 8)
        for hint in ("Manual build", "Blocked", "limit reached", "Held tasks", "Lead inbox",
                     "Lead replies to review (1)", "Phases",
                     "paused", "Designer"):
            self.assertIn(hint, str(labels))
        self.assertNotIn("pending 20 min", str(labels))

    def test_wait_excludes_pauses_and_hides_during_recent_lead_work(self):
        a = self.app
        key = "consult-0-1"
        a.owner.hold.add(key)
        for action in ("workflow", "operations", "inbox", "timers"):
            self.click(action)
        for raw in ("-1", "00", "1441", "1.5"):
            self.click("warn", raw, status="refused")
        self.click("warn", "2")
        self.click("inbox")
        with patch.object(w, "now", return_value=1000) as clock:
            self.click("question", PRIVATE)
            self.click("home")
            self.click("workflow")
            clock.return_value += 35
            self.click("pause")
            clock.return_value += 7200
            self.assertFalse(any("pending" in s for s in self.read()))
            self.click("resume")
            clock.return_value += 84
            self.assertFalse(any("pending" in s for s in self.read()))
            clock.return_value += 1
            self.assertIn("1 pending 2 min", str(self.read()))
            a.until(lambda r: key in a.owner.requests)
            a.owner.replies[key]["activity"] = dict(state="working", since=clock.return_value,
                                                     sampled=clock.return_value)
            a.step()
            self.assertNotIn("pending 2 min", str(self.read()))
            clock.return_value += 121
            self.assertIn("1 pending 2 min", str(self.read()))
            for action in ("operations", "inbox", "timers"):
                self.click(action)
            self.click("warn", "0")
            self.assertNotIn("pending 2 min", str(self.read()))
            self.assertEqual(len(a.owner.requests), 2)

    def test_incomplete_or_unrecognized_checkpoint_does_not_trigger_repair(self):
        self.path.write_bytes(b"")
        for marker in (False, True):
            if marker:
                w.marker(self.path).touch()
            before = self.snapshot()
            result = w.groups(self.path, EVENT)
            self.assertEqual(result["groups"], [])
            self.assertIn("unavailable", result["notices"][0])
            self.assertEqual(self.snapshot(), before)


if __name__ == "__main__":
    unittest.main()
