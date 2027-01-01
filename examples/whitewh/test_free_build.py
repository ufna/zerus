"""Free phase builds through the guest and a real isolated operator."""

import json
from pathlib import Path
import time
import unittest
from unittest.mock import patch

import test_designer
import test_findings
import test_guide
import test_whitewh as base
import whitewh as w


SOURCE = base.SOURCE_PAGE


class PhaseBuild(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.owner = self.app.owner

    def click(self, key, value=None, **options):
        return self.app.click(key, value, location=SOURCE, **options)

    def test_desktop_cannot_enter_a_gate_only_the_source_operator_can_clear(self):
        self.free()
        self.assertIn("build-close", self.app.offers(SOURCE))
        for key in ("phase-build", "build-close", "phase-check", "check-close"):
            self.assertNotIn(key, self.app.offers(base.PAGE))
            value = "Read the manifest" if key in ("phase-check", "check-close") else None
            self.app.click(key, value, location=base.PAGE, status="refused")
        self.assertEqual(self.app.state("open")["total"], 1)

    def test_lead_can_check_an_explicit_read_only_criterion_on_one_attempt(self):
        self.free()
        self.owner.votes["work-2-1"] = 2
        self.click("phase-build")
        self.assertEqual(self.app.state("blocked")["held"], [2])
        self.assertIsNone(self.meta()["gate"])
        check = "whether README.md names the release and the source files are present"
        event = self.click("check-close", check)
        self.assertEqual(w.command(self.app.path, event), {"status": "applied"})
        first = self.app.state("build")
        self.assertEqual(first["build_attempt"], 2)
        wire = self.owner.requests["work-2-2"]["text"]
        self.assertIn(check, wire)
        self.assertIn("Do not edit, use Git, run builds", wire)
        self.assertNotIn("Prepare release notes", wire)
        self.assertNotIn(check, self.owner.requests["work-2-1"]["text"])
        self.assertIn("close_after_build", self.meta())
        self.result(first["ticket"], "fail")
        self.app.state("blocked")
        self.click("phase-build")
        second = self.app.state("build")
        self.assertNotIn(check, self.owner.requests["work-2-3"]["text"])
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1601,)])
        self.result(second["ticket"])
        self.app.state("open")
        w.migrate(self.app.path, {"from": 1, "to": 2})
        notes = test_findings.variant()
        with notes.store(self.app.path) as db:
            self.assertEqual(notes.checkpoint_version(db), 1702)
        with self.assertRaises(ValueError):
            w.view(self.app.path, base.PAGE)

    def test_criterion_is_bounded_and_stale_answers_do_not_authorize_another_check(self):
        self.free()
        stale = self.app.form("check-close", "Check A", location=SOURCE)
        for value in (None, " ", "line\nbreak", "a" * 97, "я" * 49):
            self.click("phase-check", value, status="refused")
        self.assertEqual(self.app.state("open")["total"], 1)
        self.click("phase-check", "я" * 48)
        self.assertEqual(w.command(self.app.path, stale), {"status": "stale"})
        self.assertNotIn("close_after_build", self.meta())
        self.result(self.app.state("build")["ticket"])
        self.app.state("open")
        self.assertIn("я" * 48, self.owner.requests["work-2-1"]["text"])
        self.assertLessEqual(len(self.owner.requests["work-2-1"]["text"].encode()), 256)

    def meta(self):
        return json.loads(self.app.sql("SELECT data FROM team")[0][0])

    def builds(self):
        self.click("workflow")
        self.click("builds")

    def free(self):
        self.click("phases")
        self.click("mode")
        self.click("auto", "1")
        self.click("home")
        self.click("auto-add", "Prepare release notes")
        self.app.state("open")
        self.builds()

    def result(self, ticket, verdict="pass", expected="applied"):
        event = dict(request=base.token(), value=f"{ticket} {verdict} " + "b" * 64)
        self.assertEqual(w.notify(self.app.path, event), dict(status=expected))
        return event

    def test_only_idle_open_free_phase_with_room_and_exact_offer(self):
        self.builds()
        self.assertNotIn("phase-build", self.app.offers(SOURCE))
        self.click("home")
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")
        self.builds()
        self.assertNotIn("phase-build", self.app.offers(SOURCE))
        self.click("home")
        self.click("append", "First accepted change")
        self.builds()
        self.assertNotIn("build-close", self.app.offers(SOURCE))
        self.app.state("open")
        effects = self.meta()["effects"]
        with patch.object(w, "EFFECTS", effects + 1):
            self.assertNotIn("phase-build", self.app.offers(SOURCE))
        with patch.object(w, "TASKS", 1):
            self.assertNotIn("build-close", self.app.offers(SOURCE))
        self.click("build-close", "override", status="refused")
        older = self.app.form("build-close", location=SOURCE)
        self.click("home")
        self.click("append", "Later change")
        self.assertEqual(w.command(self.app.path, older), dict(status="stale"))
        self.assertEqual(self.meta()["effects"], effects)

    def test_close_only_after_measured_pass_and_lost_replies_do_not_repeat(self):
        self.free()
        before = self.meta()
        action = self.click("build-close")
        self.assertEqual(w.command(self.app.path, action), dict(status="applied"))
        self.assertNotIn("phase-build", self.app.offers(SOURCE))
        self.assertEqual(self.meta()["catalog"], before["catalog"])
        self.assertEqual(self.meta()["phases"], before["phases"])
        self.assertEqual(self.meta()["default"], before["default"])
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1401,)])
        self.click("open", "2")
        self.assertFalse({"assign", "settings", "park", "defer", "retry"} & set(self.app.offers(SOURCE)))
        self.click("builds")
        self.owner.after = "work-2-1"
        with self.assertRaises(base.LostReply):
            self.app.state("build")
        self.owner.unknown = "work-2-1"
        self.app.step()
        self.assertEqual(self.owner.calls, [dict(op="receipt", request=self.owner.requests["work-2-1"])])
        self.assertIsNone(self.meta()["gate"])
        self.owner.unknown = None
        gate = self.app.state("build")
        self.assertEqual(gate["effects"], before["effects"] + 2)
        self.assertEqual((gate["build_task"], gate["build_attempt"]), (2, 1))
        request = self.owner.requests["work-2-1"]
        self.assertEqual(request["session"], self.owner.handles[0])
        self.assertIn("Do not edit, use Git, run builds", request["text"])
        self.assertEqual(self.app.step()["ticket"], gate["ticket"])
        self.assertNotIn("closed", self.meta()["phases"][0])
        self.result(base.token(), expected="stale")
        note = self.result(gate["ticket"])
        self.assertEqual(w.outcome(self.app.path, {"request": note["request"]}), dict(status="applied"))
        self.assertEqual(w.notify(self.app.path, note), dict(status="applied"))
        self.assertEqual(w.notify(self.app.path, dict(note, value=note["value"].replace("pass", "fail"))),
                         dict(status="refused"))
        self.result(gate["ticket"], expected="stale")
        self.assertEqual(self.app.state("done")["completed"], 2)
        self.assertTrue(self.meta()["phases"][0]["closed"])
        self.assertNotIn("close_after_build", self.meta())
        self.click("home")
        self.click("wrapup")
        self.assertTrue(any("Work 1 → Build" in r["value"] for r in self.app.view(SOURCE)["rows"]))

    def test_refusal_failure_and_new_ticket_require_a_new_close_decision(self):
        self.free()
        self.owner.votes["work-2-1"] = 2
        self.click("build-close")
        self.assertEqual(self.app.state("blocked")["held"], [2])
        self.assertIsNone(self.meta()["gate"])
        self.assertNotIn("close_after_build", self.meta())
        self.click("build-close")
        previous = self.app.state("build")
        self.assertEqual(previous["build_attempt"], 2)
        self.result(previous["ticket"], "fail")
        self.assertNotIn("closed", self.meta()["phases"][0])
        self.assertNotIn("close_after_build", self.meta())
        self.click("phase-build")
        current = self.app.state("build")
        self.assertEqual((current["build_task"], current["build_attempt"]), (2, 3))
        self.assertNotEqual(current["ticket"], previous["ticket"])
        self.result(previous["ticket"], expected="stale")
        self.assertEqual(self.meta()["gate"]["ticket"], current["ticket"])
        self.result(current["ticket"])
        self.assertEqual(self.app.state("open")["completed"], 2)
        self.assertEqual(self.app.sql("SELECT state FROM attempt WHERE task=2 ORDER BY ordinal"),
                         [("held",), ("held",), ("accepted",)])

    def test_pause_new_work_or_withdrawal_keeps_intake_open(self):
        self.free()
        for action in ("withdraw", "add", "pause"):
            self.click("build-close")
            gate = self.app.state("build")
            if action == "withdraw":
                self.click("keep-open")
            else:
                self.click("home")
                if action == "pause":
                    self.click("pause")
                    self.click("resume")
                else:
                    self.click("append", "New request")
                self.builds()
            self.assertNotIn("close_after_build", self.meta())
            self.result(gate["ticket"])
            self.app.state("open")
            self.assertIn("build-close", self.app.offers(SOURCE))
            if action == "add":
                self.assertIn("1 accepted since", self.app.view(SOURCE)["rows"][1]["value"])

    def test_follow_up_waits_for_a_failed_build_but_cannot_prevent_a_retry(self):
        self.free()
        self.click("build-close")
        first = self.app.state("build")
        self.click("home")
        self.click("append", "[2] Confirm after the build")
        self.result(first["ticket"], "fail")
        self.assertEqual(self.app.state("blocked")["held"], [2])
        self.builds()
        self.assertNotIn("build-close", self.app.offers(SOURCE))
        self.click("phase-build")
        retry = self.app.state("build")
        self.assertNotIn("work-3-1", self.owner.requests)
        self.assertIn("through #1", self.owner.requests["work-2-2"]["text"])
        self.result(retry["ticket"])
        self.assertEqual(self.app.state("open")["completed"], 3)
        self.assertIn("1 accepted since", self.app.view(SOURCE)["rows"][1]["value"])

    def test_paged_build_history_designer_and_checkpoint_upgrade(self):
        self.free()
        for _ in range(17):
            self.click("phase-build")
            self.result(self.app.state("build")["ticket"])
        self.click("next")
        self.assertEqual(len(self.app.offers(SOURCE)), 8)
        self.assertIn("build-close", self.app.offers(SOURCE))
        self.click("home")
        fixture = test_designer.Fixture(self.app.path)
        snapshot = test_designer.d.Pages(fixture.request).snapshot(fixture.scope)
        # macOS may choose a temporary root under the /var or /tmp symlink.
        checkpoint = self.app.path.resolve(strict=True)
        test_designer.d.include_timing(snapshot, checkpoint, Path(w.__file__).read_bytes())
        self.assertEqual(snapshot["tasks"][-1]["pipeline"], w.FREE_BUILD)
        self.assertNotIn("incomplete", snapshot["tasks"][-1]["timing"])
        w.migrate(self.app.path, {"from": 1, "to": 2})
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1402,)])
        notes = test_findings.variant()
        with notes.store(self.app.path) as db:
            notes.enable_planning(db)
            self.assertEqual(notes.checkpoint_version(db), 1502)
        notes.migrate(self.app.path, {"from": 2, "to": 1})
        self.assertEqual(self.app.sql("PRAGMA user_version"), [(1501,)])
        with self.assertRaises(ValueError):
            w.view(self.app.path, base.PAGE)


@test_guide.isolated
@unittest.skipUnless(all(Path(p).is_file() for p in ("/usr/bin/git", "/usr/bin/cc")), "Linux Git and C compiler")
class MeasuredPhaseBuild(unittest.TestCase):
    def test_isolated_operator_requires_fresh_measurement_and_grants_no_git_update(self):
        case = test_guide.Builds()
        self.addCleanup(case.doCleanups)
        case.setUp()
        case.install([case.repo] * 4)
        click, runner = case.click, test_guide.runner
        click("phases")
        click("mode")
        click("home")
        click("approve")
        click("append", "Check the change")
        with patch.object(time, "sleep", return_value=None):
            self.assertEqual(case.cli("run", "--steps", 16)["status"], "open")
        click("workflow")
        click("builds")
        # The installed client has no phase runner. Its normal page cannot
        # offer this action, even when it reads the exact same checkpoint.
        registry = test_guide.control.session_views.SessionViews([case.host])
        ordinary = registry.request(dict(test_guide.control.PAGE, op="view"))
        self.assertFalse({"phase-build", "build-close", "phase-check", "check-close"}
                         & {a["id"] for a in ordinary["view"]["actions"]})
        click("check-close", "whether the calculation is ready for compilation")
        click("home")
        ticket = case.gate(task=2)
        self.assertEqual(case.slots(), [2, 4, 1])
        with self.assertRaisesRegex(runner.ReviewError, "need_fresh_phase_build"):
            runner.source.proposal(case.host, case.repo, case.head, ticket)
        with self.assertRaisesRegex(runner.ReviewError, "need_fresh_phase_build"):
            runner.plan(case.host, runner.Job(ticket, case.repo, case.head, case.recipe, base=case.base))
        result = case.measure(runner.Job(ticket, case.repo, case.head, case.recipe, full=True))
        self.assertTrue(result["scope"]["requiresFreshBuild"])
        self.assertEqual(result["receipt"]["verdict"], "pass")
        self.assertEqual(case.watch("done")["completed"], 2)
        with self.assertRaisesRegex(runner.ReviewError, "need_release_checks"):
            test_guide.integration.plan(case.host, case.repo, ticket, "refs/heads/base")
        self.assertEqual(test_guide.integration.tracked(case.repo, "refs/heads/base"), case.base)
