"""Exercise bounded planning through negotiated controls and ordinary session receipts."""

import json
import unittest
from unittest.mock import patch

import control  # Load the same operator modules as a standalone kit.
import test_whitewh as base
import whitewh as w

UI = dict(base.PAGE, features=["graph.edit/1", "input.choices/1"])


class Scheduling(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()
        self.port = self.app.owner

    def click(self, key, value=None, **kw):
        return self.app.click(key, value, UI, **kw)

    def options(self, key):
        return {value["value"]: value["label"]
                for action in self.app.view(UI)["actions"] if action["id"] == key
                for value in action["choices"]}

    def meta(self):
        return json.loads(self.app.sql("SELECT data FROM team")[0][0])

    def enable(self, cap="1"):
        for key in ("workflow", "board", "planning"):
            self.click(key)
        self.assertEqual(len(self.options("delegate")), 8)
        self.click("delegate", cap)
        self.click("home")

    def draft(self, n=2):
        for i in range(1, n+1):
            self.click("add", f"Inspect release note {i}")
        self.enable()

    def test_selectors_have_an_old_host_fallback_and_reject_unoffered_values(self):
        self.click("add", "Inspect source")
        self.assertEqual(self.options("open"), {"1": "#1  Inspect source"})
        self.click("open", "1")
        self.assertIn("Review", self.options("pipeline")["docs"])
        self.assertNotIn("choices", str(self.app.view()))
        self.click("settings")
        self.click("routing")
        self.assertIn("Read only", self.options("standby")["3 read"])
        self.click("standby", "4 read", status="refused")
        self.click("standby", "3 read")
        self.click("assign", "2")
        task = json.loads(self.app.sql("SELECT data FROM task WHERE number=1")[0][0])
        self.assertNotIn("standby", task)
        self.assertNotIn("read_only", task)
        self.click("home")
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1201,)])
        self.assertEqual(w.migrate(self.app.path, {"from": 1, "to": 2}), {"schema": 2})

    def test_pause_fences_consult_during_lead_start(self):
        self.draft()
        self.click("approve")
        self.app.until(lambda r: "start-1" in r["pending"])
        self.click("pause")
        self.click("resume")
        self.app.state("done")
        self.assertFalse(any(k.startswith("consult") for k in self.port.requests))

    def test_ready_work_is_reordered_once_without_widening_the_pipeline(self):
        self.draft()
        self.click("add", "[2] Dependent")
        self.assertEqual(self.app.state("draft")["effects"], 0)
        self.click("approve")
        self.port.votes["consult-0-1"] = 2
        report = self.app.state("done")
        self.assertEqual(report["completed"], 3)
        requests = list(self.port.requests)
        self.assertLess(requests.index("work-2-1"), requests.index("work-1-1"))
        self.assertLess(requests.index("review-2-1"), requests.index("work-3-1"))
        self.assertEqual([x for x in requests if x.startswith("consult")], ["consult-0-1"])
        self.assertNotIn("Dependent", self.port.requests["consult-0-1"]["text"])
        self.assertEqual(self.meta()["inbox"][0]["state"], "applied")

    def test_approval_is_cancelled_by_pause_and_late_order_cannot_apply(self):
        self.draft()
        self.click("approve")
        self.port.hold.add("consult-0-1")
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        self.click("pause")
        self.port.replies["consult-0-1"]["result"] = 2
        self.app.state("paused")
        self.click("resume")
        self.app.state("done")
        self.assertEqual(self.meta()["inbox"][0]["state"], "deferred")
        self.assertNotIn("planning", self.meta())
        self.assertLess(list(self.port.requests).index("work-1-1"), list(self.port.requests).index("work-2-1"))

    def test_an_unlisted_task_cannot_overtake_a_pending_lead_choice(self):
        self.draft(6)
        self.click("approve")
        key = "consult-0-1"
        self.port.hold.add(key)
        self.app.until(lambda r: key in r["pending"])
        self.assertEqual(self.meta()["inbox"][0]["options"], [1, 2, 3, 4])
        for _ in range(6):
            self.app.step()
        self.assertFalse(any(k.startswith("work-") for k in self.port.requests))
        self.port.replies[key]["result"] = 4
        self.app.state("done")
        self.assertEqual(next(k for k in self.port.requests if k.startswith("work-")), "work-4-1")

    def test_timeout_unblocks_work_without_inferring_a_reply(self):
        self.draft()
        self.click("approve")
        self.port.hold.add("consult-0-1")
        self.app.until(lambda r: "consult-0-1" in r["pending"])
        created = self.meta()["inbox"][0]["created"]
        with patch.object(w, "now", return_value=created+121):
            self.app.until(lambda r: r["completed"] == 2)
            self.port.replies["consult-0-1"]["result"] = 2
            self.app.state("done")
        self.assertEqual(self.meta()["inbox"][0]["state"], "deferred")

    def test_long_stream_is_resumable_and_bounded(self):
        for i in range(1, 31):
            prefix = f"[{i-2}] " if i > 2 else ""
            self.click("add", f"{prefix}Run {i}")
        self.enable("8")
        self.click("approve")
        for i in range(1, 9):
            self.port.votes[f"consult-0-{i}"] = 0
        self.app.until(lambda r: r["completed"] >= 12)
        for a,b in [(1,2), (2,1)]:
            w.migrate(self.app.path, {"from": a, "to": b})
        out = self.app.state("done")
        self.assertEqual(out["completed"], 30)
        self.assertLessEqual(len(self.meta()["inbox"]), 8)
        self.assertTrue(self.meta()["inbox"])
        self.assertEqual(len(self.port.requests), out["effects"])
        self.assertEqual(len([s for s in self.port.requests if s.startswith("work-")]), 30)
        self.assertEqual(len([s for s in self.port.requests if s.startswith("review-")]), 30)
