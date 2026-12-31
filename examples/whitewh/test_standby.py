"""A draft may name one alternate worker for a definitively stale start."""
import unittest

import test_whitewh
import whitewh


class DirectRefusal(test_whitewh.Operator):
    """Refuse one send immediately, leaving no owner record for a later lookup."""

    def __init__(self, request, reason):
        super().__init__()
        self.reject[request] = reason
        self.refused = None

    def __call__(self, request):
        reply = super().__call__(request)
        key = request.get("id")
        if key in self.reject:
            assert self.refused is None and request["op"] == "send"
            self.refused = self.requests.pop(key)
            return self.replies.pop(key)
        return reply


class Standby(unittest.TestCase):
    def team(self):
        app = test_whitewh.WhiteWh()
        self.addCleanup(app.doCleanups)
        app.setUp()
        return app

    def draft(self, app, pipeline="docs"):
        c = app.click
        c("add", "Prepare the guide")
        c("open", "1")
        c("pipeline", pipeline)
        c("settings")
        c("routing")

    def approved(self):
        app = self.team()
        self.draft(app)
        app.click("standby", "3")
        app.click("home")
        app.click("approve")
        return app

    def test_only_the_approved_alternate_works_and_the_reviewer_stays_independent(self):
        app = self.approved()
        owner = app.owner
        owner.reject["start-2"] = "stale"
        owner.votes.update({"work-1-1": 1, "review-1-1": 4, "work-1-2": 1, "review-1-2": 1})
        report = app.state("done")
        self.assertEqual((report["completed"], report["returns"], report["effects"]), (1, 1, 7))
        self.assertEqual(list(owner.requests), ["start-2", "start-3", "work-1-1", "start-4",
                                                "review-1-1", "work-1-2", "review-1-2"])
        for n in (2, 3, 4):
            self.assertEqual(owner.requests[f"start-{n}"]["target"], owner.targets[n - 1])
        for attempt in (1, 2):
            self.assertEqual(owner.requests[f"work-1-{attempt}"]["session"], owner.handles[2])
            self.assertEqual(owner.requests[f"review-1-{attempt}"]["session"], owner.handles[3])
        self.assertEqual(app.sql("SELECT ordinal,slot,state FROM attempt ORDER BY ordinal"),
                         [(1, 3, "returned"), (2, 3, "accepted")])
        self.assertEqual(app.sql("SELECT slot,state,result FROM stage_run WHERE id='start-2'"),
                         [(2, "refused", "stale")])

    def test_unapproved_or_cleared_task_stays_held(self):
        for clear in (False, True):
            with self.subTest(clear=clear):
                app = self.team()
                self.draft(app)
                if clear:
                    app.click("standby", "3")
                    stale = app.form("standby", "3")
                    app.click("standby", "-")
                    self.assertEqual(whitewh.command(app.path, stale), {"status": "stale"})
                app.click("home")
                app.click("approve")
                app.owner.reject["start-2"] = "stale"
                self.assertEqual(app.state("blocked")["held"], [1])
                self.assertEqual(list(app.owner.requests), ["start-2"])

    def test_one_task_cannot_authorize_another_on_the_failed_slot(self):
        app = self.team()
        self.draft(app)
        c = app.click
        c("standby", "3")
        c("home")
        c("add", "Separate job")
        c("open", "2")
        c("assign", "2")
        c("home")
        c("approve")
        app.owner.reject["start-2"] = "stale"
        report = app.state("blocked")
        self.assertEqual((report["completed"], report["held"]), (1, [2]))
        self.assertEqual(app.sql("SELECT task,slot FROM attempt"), [(1, 3)])

    def test_refused_standby_is_final(self):
        app = self.approved()
        app.owner.reject.update({"start-2": "stale", "start-3": "stale"})
        self.assertEqual(app.state("blocked")["held"], [1])
        for _ in range(2):
            self.assertEqual(app.step()["status"], "blocked")
            self.assertFalse(app.owner.effects)
        self.assertEqual(list(app.owner.requests), ["start-2", "start-3"])
        self.assertFalse(app.sql("SELECT task FROM attempt"))

    def test_other_terminal_refusals_do_not_activate_standby(self):
        for reason in ("conflict", "inactive", "unapproved"):
            with self.subTest(reason=reason):
                app = self.approved()
                app.owner.reject["start-2"] = reason
                self.assertEqual(app.state("blocked")["held"], [1])
                self.assertEqual(list(app.owner.requests), ["start-2"])

    def test_missing_primary_after_loss_only_queries_the_original_receipt(self):
        app = self.approved()
        app.owner.before = "start-2"
        with self.assertRaises(test_whitewh.LostReply):
            app.step()
        original = app.owner.calls[-1]
        self.assertEqual(original["id"], "start-2")
        for _ in range(3):
            report = app.step()
            self.assertEqual((report["status"], report["pending"]), ("blocked", ["start-2"]))
            self.assertEqual(app.owner.calls, [{"op": "receipt", "request": original}])
        self.assertFalse(app.owner.requests)

    def test_unknown_primary_survives_restart_until_the_original_result_is_known(self):
        for refused in (False, True):
            with self.subTest(refused=refused):
                app = self.approved()
                owner = app.owner
                if refused:
                    owner.reject["start-2"] = "stale"
                owner.after = "start-2"
                with self.assertRaises(test_whitewh.LostReply):
                    app.step()
                owner.unknown = "start-2"
                for old, new in ((1, 2), (2, 1)):
                    whitewh.migrate(app.path, {"from": old, "to": new})
                    self.assertEqual(app.step()["pending"], ["start-2"])
                    self.assertEqual(owner.calls, [{"op": "receipt", "request": owner.requests["start-2"]}])
                owner.unknown = None
                self.assertEqual(app.state("done")["completed"], 1)
                self.assertEqual("start-3" in owner.requests, refused)
                self.assertEqual(owner.requests["work-1-1"]["session"], owner.handles[2 if refused else 1])

    def test_first_work_session_refusal_preserves_primary_attempt(self):
        app = self.approved()
        app.owner = DirectRefusal("work-1-1", "session")
        app.owner.votes.update({"work-1-2": 1, "review-1-2": 1})
        self.assertEqual(app.state("done")["completed"], 1)
        self.assertEqual(app.sql("SELECT ordinal,slot,state FROM attempt ORDER BY ordinal"),
                         [(1, 2, "held"), (2, 3, "accepted")])
        self.assertEqual(app.owner.refused["session"], app.owner.handles[1])
        self.assertEqual(app.owner.requests["work-1-2"]["session"], app.owner.handles[2])
        self.assertEqual(app.owner.requests["work-1-2"]["text"],
                         app.owner.refused["text"].replace(" A1.", " A2.", 1))
        self.assertEqual(app.owner.requests["review-1-2"]["session"], app.owner.handles[3])
        self.assertNotIn("review-1-1", app.owner.requests)

    def test_session_refusal_from_receipt_lookup_never_authorizes_a_second_send(self):
        for lost in (False, True):
            with self.subTest(lost=lost):
                app = self.approved()
                app.owner.reject["work-1-1"] = "session"
                if lost:
                    app.owner.after = "work-1-1"
                    with self.assertRaises(test_whitewh.LostReply):
                        app.state("done")
                else:
                    app.until(lambda report: "work-1-1" in report["pending"])
                request = app.owner.requests["work-1-1"]
                self.assertEqual(app.step()["held"], [1])
                self.assertEqual(app.owner.calls, [{"op": "receipt", "request": request}])
                self.assertEqual(app.step()["status"], "blocked")
                self.assertEqual(list(app.owner.requests), ["start-2", "work-1-1"])
                self.assertEqual(app.sql("SELECT ordinal,slot,state FROM attempt"), [(1, 2, "held")])

    def test_direct_stale_first_send_or_session_refusal_on_correction_stays_held(self):
        for request, reason in (("work-1-1", "stale"), ("work-1-2", "session")):
            with self.subTest(request=request):
                app = self.approved()
                app.owner = DirectRefusal(request, reason)
                app.owner.votes["review-1-1"] = 0
                self.assertEqual(app.state("blocked")["held"], [1])
                self.assertEqual(app.owner.refused["id"], request)
                self.assertNotIn("start-3", app.owner.requests)

    def test_revoked_after_submission_does_not_send_to_the_alternate(self):
        app = self.approved()
        owner = app.owner
        owner.hold.add("work-1-1")
        app.until(lambda _: bool(app.sql("SELECT 1 FROM stage_run WHERE id='work-1-1' AND state='delivered'")))
        owner.replies["work-1-1"] = dict(status="refused", reason="stale")
        self.assertEqual(app.state("blocked")["held"], [1])
        self.assertEqual(list(owner.requests), ["start-2", "work-1-1"])
        self.assertEqual(app.sql("SELECT ordinal,slot,state FROM attempt"), [(1, 2, "held")])

    def test_unknown_work_only_queries_the_original_receipt(self):
        app = self.approved()
        owner = app.owner
        owner.after = "work-1-1"
        with self.assertRaises(test_whitewh.LostReply):
            app.state("done")
        owner.unknown = "work-1-1"
        for _ in range(3):
            self.assertEqual(app.step()["pending"], ["work-1-1"])
            self.assertEqual(owner.calls, [{"op": "receipt", "request": owner.requests["work-1-1"]}])
        owner.unknown = None
        self.assertEqual(app.state("done")["completed"], 1)
        self.assertNotIn("start-3", owner.requests)
        self.assertEqual(app.sql("SELECT ordinal,slot FROM attempt"), [(1, 2)])

    def test_stale_first_work_reviewer_or_correction_never_changes_the_author(self):
        for request, reason in (("work-1-1", "stale"), ("work-1-1", "conflict"), ("work-1-1", "inactive"),
                                ("start-4", "stale"), ("work-1-2", "stale"), ("work-1-2", "session")):
            with self.subTest(request=request, reason=reason):
                app = self.approved()
                if request == "work-1-2":
                    app.owner.votes["review-1-1"] = 0
                app.owner.reject[request] = reason
                self.assertEqual(app.state("blocked")["held"], [1])
                self.assertIn(request, app.owner.requests)
                self.assertNotIn("start-3", app.owner.requests)
                self.assertEqual(app.sql("SELECT DISTINCT slot FROM attempt"), [(2,)])

    def test_worker_pool_and_pipeline_restrict_the_draft_choice(self):
        app = self.team()
        c = app.click
        c("designer")
        c("members")
        c("pool", "author 2")
        c("pool", "writers 2,3")
        c("home")
        self.draft(app)
        c("work-role", "author")
        c("standby", "3", status="refused")
        c("work-role", "writers")
        for slot in ("0", "2", "4", "5", "03", "2,3"):
            c("standby", slot, status="refused")
        c("standby", "3")
        c("home")
        c("approve")
        app.owner.reject["start-2"] = "stale"
        self.assertEqual(app.state("done")["completed"], 1)
        self.assertEqual(app.sql("SELECT slot FROM attempt"), [(3,)])

        app = self.team()
        self.draft(app, "code")  # Moving the author would also change the automatic tester.
        app.click("standby", "3", status="refused")

    def test_delegated_child_cannot_install_a_standby(self):
        app = self.team()
        c = app.click
        c("add", "Prepare a section")
        app.use(1, "check")
        c("add", "[1] Summarize the section")
        c("open", "2")
        c("assign", "1")
        c("settings")
        c("routing")
        c("subteam")
        c("delegate", "1")
        c("home")
        c("open", "1")
        c("settings")
        c("routing")
        c("standby", "3", status="refused")
        c("home")
        c("approve")
        app.owner.reject["start-2"] = "stale"
        self.assertEqual(app.state("blocked")["held"], [1])
        self.assertNotIn("start-3", app.owner.requests)
