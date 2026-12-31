"""One draft standby must not change earlier checkpoint semantics or later approvals."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import test_designer
import test_roster
import test_standby
import whitewh as w


class Policy(unittest.TestCase):
    def draft(self):
        suite = test_standby.Standby()
        self.addCleanup(suite.doCleanups)
        app = suite.team()
        suite.draft(app)
        return app

    def test_schema_level_and_display(self):
        app = self.draft()
        self.assertEqual(app.sql("PRAGMA user_version"), [(101,)])
        app.click("standby", "3")
        self.assertEqual(app.sql("PRAGMA user_version"), [(601,)])
        app.click("home")
        for a, b in ((1, 2), (2, 1)):
            self.assertEqual(w.migrate(app.path, {"from": a, "to": b}), {"schema": b})
            self.assertEqual(app.sql("PRAGMA user_version"), [(600 + b,)])
            self.assertIn("Standby 3", str(app.view()["rows"]))
        app.click("approve")
        app.owner.reject["start-2"] = "stale"
        app.state("done")
        app.click("open", "1")
        self.assertIn("Standby activated", str(app.view()["rows"]))
        self.assertNotIn("standby", app.offers())

    def test_one_attempt_covers_a_refused_launch_only(self):
        for start in (True, False):
            with self.subTest(start=start):
                app = self.draft()
                app.click("standby", "3")
                app.click("settings")
                app.click("rounds", "1")
                app.click("home")
                self.assertIn("5 operations", str(app.view()["rows"]))
                app.click("approve")
                if start:
                    app.owner.reject["start-2"] = "stale"
                    app.state("done")
                    self.assertEqual(app.sql("SELECT ordinal,slot FROM attempt"), [(1, 3)])
                else:
                    app.owner = test_standby.DirectRefusal("work-1-1", "session")
                    app.state("blocked")
                    self.assertNotIn("start-3", app.owner.requests)
                    self.assertEqual(app.sql("SELECT ordinal,slot,state FROM attempt"), [(1, 2, "held")])

    def test_changing_author_withdraws_standby(self):
        app = self.draft()
        app.click("standby", "3")
        app.click("assign", "2")
        app.click("home")
        self.assertNotIn("Standby 3", str(app.view()["rows"]))
        app.click("approve")
        app.owner.reject["start-2"] = "stale"
        app.state("blocked")
        self.assertEqual(list(app.owner.requests), ["start-2"])

    def test_cost_covers_both_slots_and_first_send(self):
        app = self.draft()
        app.click("standby", "3")
        app.click("home")
        self.assertIn("6 operations", str(app.view()["rows"]))
        with patch.object(w, "EFFECTS", 5):
            self.assertNotIn("approve", app.offers())
            app.click("approve", status="refused")
        self.assertFalse(app.owner.requests)

    def test_rechecking_changed_pipeline_blocks_release_until_resolved(self):
        app = self.draft()
        app.click("standby", "3")
        app.click("home")
        app.click("open", "1")
        app.click("pipeline", "code")
        app.click("home")
        self.assertNotIn("approve", app.offers())
        app.click("open", "1")
        app.click("settings")
        app.click("routing")
        app.click("standby", "-")
        app.click("home")
        self.assertIn("approve", app.offers())

    def test_draft_remains_exportable(self):
        with tempfile.TemporaryDirectory() as d:
            f = test_designer.Fixture(Path(d) / "checkpoint")
            for key, value in (("add", "Public draft"), ("open", "1"), ("settings", None),
                               ("routing", None), ("standby", "3"), ("home", None)):
                f.click(key, value)
            snapshot = f.export()
            self.assertEqual(snapshot["tasks"][0]["owner"], "Worker A")
            self.assertEqual(f.owner.requests, {})

    def test_full_roster_paging_keeps_routing_within_view_bounds(self):
        roster = test_roster.Roster()
        self.addCleanup(roster.doCleanups)
        roster.install(16)
        roster.click("designer")
        roster.click("members")
        roster.click("pool", "writers 2,3,4")
        roster.click("home")
        roster.click("add", "First")
        roster.click("add", "[1] Second")
        roster.routing(2)
        roster.click("standby", "4")
        roster.click("next")
        self.assertIn("standby", roster.offers())
        roster.click("prev")
        self.assertIn("standby", roster.offers())


if __name__ == "__main__":
    unittest.main()
