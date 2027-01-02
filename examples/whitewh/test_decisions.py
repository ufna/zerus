"""Disposable source operators and the real one-use WhiteWh display protocol."""

from contextlib import closing
from copy import deepcopy
import json
import os
import sqlite3
import subprocess
import sys
import unittest
from unittest.mock import patch

import attention
import control
import decisions
import test_attention
import test_findings_flow


@unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Opt in to Bubblewrap")
class Decisions(unittest.TestCase):
    def setUp(self):
        self.queue = q = test_attention.Queue()
        self.addCleanup(q.doCleanups)
        q.setUp()
        self.team, self.click, self.operator = q.team, q.click, q.inputs[0]
        self.enterContext(patch.object(control.session_host.Host, "_run", side_effect=AssertionError))

    def task(self):
        return json.loads(self.team.sql("SELECT data FROM task WHERE number=1")[0][0])

    def park(self):
        self.click("add", "Finish review")
        self.click("approve")
        self.click("open", "1")
        self.click("park", "external Local update")

    def review(self, kind, decision, note=None):
        report = attention.report(self.queue.inputs)
        n = next(i for i, r in enumerate(report["rows"], 1) if r["kind"] == kind)
        return decisions.review(self.queue.inputs, report["queueSha256"], n, decision, note)

    def resolve(self, proposal, **options):
        return decisions.resolve(self.operator, proposal, proposal["scopeSha256"], **options)

    def drafts(self):
        self.click("add", "Prepare documentation")
        self.click("open", "1")
        self.click("settings")
        self.click("output", "guide")
        self.click("home")
        self.click("phases")
        self.click("extend", "After review")
        for n in range(2, 10):
            self.click("add", f"[1] Review part {n}")

    def released(self):
        return [p["released"] for p in json.loads(self.team.sql("SELECT data FROM team")[0][0])["phases"]]

    def test_from_waiting_to_phase_with_the_public_installation_target_digests(self):
        source = self.queue.source
        _, review = control.proposal(self.queue.root, str(source.config))
        targets = review["scope"]["review"]["targets"]
        self.click("add", "Prepare documentation")
        self.click("workflow")
        self.click("waiting")
        proposal = self.review("draft", "approve")
        slots = proposal["scope"]["authority"]["slots"]
        self.assertEqual([s["targetSha256"] for s in slots], [decisions.digest(t) for t in targets])
        self.assertEqual(proposal["scope"]["team"]["scopeSha256"], review["scopeSha256"])
        self.assertEqual(self.resolve(proposal), {"status": "applied"})

    def test_approval_can_leave_saved_timer_settings(self):
        self.click("add", "Prepare documentation")
        for action in ("workflow", "operations", "inbox", "timers"):
            self.click(action)
        self.assertEqual(self.team.sql("PRAGMA user_version"), [(2401,)])
        self.click("warn", "45")
        self.assertEqual(self.resolve(self.review("draft", "approve")), {"status": "applied"})

    def test_release_binds_both_alternatives_and_rejects_a_withdrawn_exchange(self):
        self.click("add", "Split work and test")
        self.click("phases")
        self.click("balance")
        self.click("home")
        self.click("open", "1")
        self.click("pipeline", "code")
        self.click("preview")
        self.click("swap-test")
        self.click("task")
        self.click("home")
        with self.assertRaisesRegex(control.Refused, "review_balancing_in_plan"):
            self.review("draft", "approve")
        self.click("phases")
        self.click("extend", "After review")
        self.click("add", "[1] Review")
        proposal = self.review("plan", "approve-plan")
        row = proposal["scope"]["assignments"][0]
        self.assertEqual([s["slot"] for s in row["stages"]], [2, 4, 3, 1])
        self.assertEqual(row["whenBusy"], dict(work=3, test=2))
        self.click("home")
        self.click("open", "1")
        self.click("preview")
        self.click("fixed-test")
        self.click("task")
        self.click("home")
        with self.assertRaises(control.Refused):
            self.resolve(proposal)
        current = self.review("plan", "approve-plan")
        self.assertNotIn("whenBusy", current["scope"]["assignments"][0])
        self.assertEqual(self.resolve(current), {"status": "applied"})

    def test_previous_target_digest_still_proves_the_original_outcome_only(self):
        self.click("add", "Prepare documentation")
        with patch.object(decisions, "_target_digest", decisions.digest):
            proposal = self.review("draft", "approve")
            with self.lost(committed=True):
                self.assertEqual(self.resolve(proposal), {"status": "unknown"})
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
        changed = deepcopy(proposal)
        changed["scope"]["authority"]["slots"][0]["targetSha256"] = "0" * 64
        changed["scopeSha256"] = decisions.digest(changed["scope"])
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(changed, outcome=True)

    def watch(self, status="waiting"):
        # All owner interactions stop at the isolated scripted transport.
        source = self.queue.source
        with patch.object(control.session_host.Host, "_run", source.owner), patch.object(control, "wait_cycle"):
            self.assertEqual(source.cli("watch", "--seconds", 15, "--until-done")["status"], status)

    def solo(self):
        self.click("add", "Review the changelog")
        self.team.use(1, "solo")
        self.click("approve")

    def test_return_and_accept_distinct_attempts_with_real_operator_receipts(self):
        self.solo()
        self.watch()
        with self.assertRaisesRegex(control.Refused, "unexpected_note"):
            self.review("decide", "accept", "extra")
        proposal = self.review("decide", "return")
        gate = proposal["scope"]["gate"]
        self.assertTrue(gate["hasWork"] and gate["hasVerify"])
        self.assertIsNone(gate["nextStage"])
        self.assertEqual(gate["returnState"], "queued")
        self.assertEqual([(e["id"], e["slot"], e["result"]) for e in gate["evidence"]],
                         [("work-1-1", 2, 1), ("verify-1-1", 2, 1)])
        ticket = self.team.sql("SELECT ticket FROM stage_run WHERE kind='decide'")[0][0]
        for secret in [ticket, str(self.queue.source.folder), *self.queue.source.secrets]:
            self.assertNotIn(secret, str(proposal))
        with self.lost(committed=True):
            self.assertEqual(self.resolve(proposal), {"status": "unknown"})
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
        self.watch()
        self.assertEqual((self.task()["ordinal"], self.task()["state"]), (2, "gate"))
        with self.assertRaisesRegex(control.Refused, "changed_item"):
            self.resolve(proposal)
        accepted = self.review("decide", "accept")
        self.assertEqual(accepted["scope"]["gate"]["attempt"], 2)
        self.assertEqual(accepted["scope"]["gate"]["returnState"], "held")
        self.assertEqual(self.resolve(accepted), {"status": "applied"})
        self.assertEqual(self.task()["state"], "accepted")
        self.watch("done")
        for reviewed in (proposal, accepted):
            self.assertEqual(self.resolve(reviewed, outcome=True), {"status": "applied"})

    def test_guest_attempts_alone_are_not_operator_receipts(self):
        self.solo()
        self.team.state("waiting")
        with self.assertRaisesRegex(control.Refused, "unverified_stage"):
            self.review("decide", "accept")
        self.assertEqual(self.task()["state"], "gate")

    def test_direct_command_does_not_prove_a_queue_decision_on_the_same_offer(self):
        self.solo()
        self.watch()
        proposal = self.review("decide", "accept")
        offer = proposal["scope"]["offer"]
        response = self.queue.source.cli("command", "--id", "accept", "--offer", offer)
        self.assertEqual(response, {"status": "applied"})
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(proposal, outcome=True)
        self.assertEqual(self.task()["state"], "accepted")

    def test_custom_decision_discloses_no_verification_and_cannot_skip_next_stage(self):
        for action in ("designer", "catalog", "builder"):
            self.click(action)
        self.click("append-gate", "decide")
        self.click("append-lead")
        self.click("save", "custom")
        self.click("home")
        self.click("add", "Review output")
        self.team.use(1, "custom")
        self.click("approve")
        self.watch()
        proposal = self.review("decide", "accept")
        gate = proposal["scope"]["gate"]
        self.assertFalse(gate["hasVerify"])
        self.assertEqual([e["stage"] for e in gate["evidence"]], ["work"])
        self.assertEqual(gate["nextStage"], "lead")
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual(self.task()["state"], "queued")
        self.watch("done")
        self.assertEqual(self.task()["state"], "accepted")

    def test_review_binds_all_evidence_and_rechecks_it_in_the_command_lease(self):
        self.solo()
        self.watch()
        proposal = self.review("decide", "accept")
        altered = deepcopy(proposal)
        altered["scope"]["gate"]["evidence"].pop()
        altered["scopeSha256"] = decisions.digest(altered["scope"])
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(altered)
        ticket = decisions._ticket

        def raced(host, scope):
            row = ticket(host, scope)
            with host.db:
                host.db.execute("UPDATE effects SET result=0 WHERE id='verify-1-1'")
            return row

        with patch.object(decisions, "_ticket", raced), self.assertRaisesRegex(control.Refused, "unverified_stage"):
            self.resolve(proposal)
        self.assertEqual(self.task()["state"], "gate")

    def test_build_and_landing_gates_cannot_be_accepted_or_returned(self):
        for kind in ("owner", "build", "land"):
            for action in ("accept", "return"):
                with self.subTest(kind=kind, action=action), self.assertRaisesRegex(
                        control.Refused, "unsupported_decision"):
                    decisions._decision(dict(kind=kind), action, None)

    def test_whole_review_restarts_at_first_page_and_binds_prior_offer_history(self):
        self.drafts()
        self.click("prev")
        self.click("review-plan")
        self.click("next")
        proposal = self.review("plan", "approve-plan")
        scope = proposal["scope"]
        self.assertEqual(self.released(), [False, False])
        self.assertEqual([p["phase"] for p in scope["phases"]], [1, 2])
        self.assertEqual(scope["assignments"][0]["output"], "guide")
        self.assertEqual(scope["assignments"][-1]["deps"], [1])
        self.assertEqual(scope["authority"]["onePass"], 21)
        self.assertEqual(scope["authority"]["remaining"], 64)
        self.assertEqual((scope["authority"]["limit"], scope["authority"]["perOwnerHour"]), (64, 64))
        self.assertGreater(len(scope["pages"]), 2)
        self.assertEqual(scope["pages"][-1], scope["view"])
        self.assertTrue(scope["pages"][0]["rows"][0]["label"].startswith("Page 1 of "))
        for secret in [str(self.queue.root), str(self.queue.source.folder), *self.queue.source.secrets]:
            self.assertNotIn(secret, str(proposal))
        for key in ("pages", "assignments", "phases", "authority"):
            changed = deepcopy(proposal)
            part = changed["scope"][key]
            if key == "pages":
                part[0]["rows"][-1]["value"] = "Misleading review"
            elif key == "authority":
                part["slots"][0]["existing"] = False
            else:
                part.pop()
            changed["scopeSha256"] = decisions.digest(changed["scope"])
            with self.subTest(key=key), self.assertRaisesRegex(control.Refused, "different_review"):
                self.resolve(changed)
        self.assertEqual(self.released(), [False, False])
        with self.lost(committed=True):
            self.assertEqual(self.resolve(proposal), {"status": "unknown"})
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(changed, outcome=True)
        self.assertEqual(self.resolve(proposal, outcome=True), {"status": "applied"})
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(changed, outcome=True)
        self.assertEqual(self.released(), [True, True])
        self.assertFalse(self.team.owner.requests)

    def test_only_the_selected_standard_phase_releases_on_its_last_card_page(self):
        self.drafts()
        report = attention.report(self.queue.inputs)
        index = next(i for i, row in enumerate(report["rows"], 1)
                     if row["kind"] == "draft" and row["phase"] == 2)
        proposal = decisions.review(self.queue.inputs, report["queueSha256"], index, "approve")
        scope = proposal["scope"]
        self.assertEqual(len(scope["pages"]), 2)
        self.assertEqual(scope["phases"], [dict(phase=2, name="After review", barrier=True, released=False)])
        self.assertEqual([t["n"] for t in scope["assignments"]], list(range(2, 10)))
        self.assertNotIn("Prepare documentation", str(proposal))
        self.assertEqual(self.released(), [False, False])
        self.assertEqual(self.resolve(proposal), {"status": "applied"})
        self.assertEqual(self.released(), [False, True])
        self.assertFalse(self.team.owner.requests)

    def test_approval_scope_cannot_narrow_to_a_different_guest_action_or_open_free_intake(self):
        self.click("add", "One task")
        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
            self.review("draft", "approve-plan")
        with self.assertRaisesRegex(control.Refused, "unexpected_note"):
            self.review("draft", "approve", "extra")
        review = self.review("draft", "approve")
        self.assertEqual(self.resolve(review, outcome=True), {"status": "stale"})
        self.assertEqual(self.resolve(review), {"status": "stale"})
        self.click("phases")
        self.click("mode")
        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
            self.review("draft", "approve")
        self.assertEqual(self.released(), [False])

    def test_recheck_remaining_authority_under_the_final_command_lease(self):
        self.click("add", "One task")
        proposal = self.review("draft", "approve")
        ticket = decisions._ticket

        def raced(host, scope):
            row = ticket(host, scope)
            with host.db:
                host.db.execute("UPDATE installation SET budget=1")
            return row

        with patch.object(decisions, "_ticket", raced), self.assertRaisesRegex(control.Refused, "changed_installation"):
            self.resolve(proposal)
        with self.assertRaisesRegex(control.Refused, "insufficient_budget"):
            self.review("draft", "approve")
        self.assertEqual(self.released(), [False])

    def test_interruption_after_pinning_never_submits_the_bound_approval_again(self):
        self.click("add", "One task")
        review = self.review("draft", "approve")
        with patch.object(control.session_views.views.Views, "request", side_effect=InterruptedError):
            self.assertEqual(self.resolve(review), {"status": "unknown"})
        with self.assertRaisesRegex(control.Refused, "stale_offer"):
            self.resolve(review)
        self.assertEqual(self.resolve(review, outcome=True), {"status": "stale"})
        self.assertEqual(self.released(), [False])
        self.assertEqual(self.resolve(self.review("draft", "approve")), {"status": "applied"})

    def test_multi_team_cli_correct_operator_only_and_hidden_tokens(self):
        self.park()
        token = self.task()["park"]["token"]
        self.click("home")
        other = self.queue.install()  # A separate scripted approval transport.
        second = self.queue.setup_team(other)
        second.click("add", "Other private task")
        before = second.path.read_bytes()
        operators = [("beta", other.operator), self.operator]
        report = attention.report(operators, limit=1)
        self.assertEqual(report["nextOffset"], 1)

        def cli(name, *args, data=b"", expect=0):
            output = subprocess.run([sys.executable, "-IB", decisions.__file__, name, *args],
                                    input=data, capture_output=True, timeout=20)
            self.assertEqual(output.returncode, expect, output.stderr)
            return json.loads(output.stderr if expect == 2 else output.stdout)

        alpha = ["--operator", f"alpha={self.queue.root}"]
        beta = ["--operator", f"beta={other.operator}"]
        result = cli("review", *beta, *alpha, "--row", "2", "--expect", report["queueSha256"],
                     "--decision", "unpark")
        self.assertEqual(self.task()["state"], "parked")
        self.assertEqual(result["scope"]["team"]["revision"], report["teams"][1]["revision"] + 1)
        raw = json.dumps(result).encode()
        secrets = [token, "Other private task", str(other.operator), str(self.queue.root), *self.queue.source.secrets]
        for private in secrets:
            self.assertNotIn(private.encode(), raw)
        approval = ["--scope", result["scopeSha256"]]
        self.assertEqual(cli("apply", *beta, *approval, data=raw, expect=2), {"error": "wrong_operator"})
        self.assertEqual(cli("apply", *alpha, *approval, data=raw), {"status": "applied"})
        self.assertEqual(cli("outcome", *alpha, *approval, data=raw), {"status": "applied"})
        self.assertEqual(self.task()["state"], "queued")
        self.assertEqual(second.path.read_bytes(), before)

    def test_exact_correction_for_a_held_attempt(self):
        self.team.owner.votes["work-1-1"] = 2
        self.click("add", "Document the error")
        self.click("approve")
        self.team.state("blocked")
        self.click("open", "1")
        self.click("history")
        with self.assertRaisesRegex(control.Refused, "invalid_note"):
            self.review("held", "retry", "a" * 33)
        result = self.review("held", "retry", "Handle the empty file")
        self.assertEqual(result["scope"]["item"]["attempt"], 1)
        changed = deepcopy(result)
        changed["scope"]["command"]["value"] = "Different action"
        with self.assertRaisesRegex(control.Refused, "different_review"):
            self.resolve(changed)
        changed["scope"]["command"] = {"id": "home"}
        changed["scopeSha256"] = decisions.digest(changed["scope"])
        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
            self.resolve(changed)
        self.assertEqual(self.task()["state"], "held")
        self.assertEqual(self.resolve(result), {"status": "applied"})
        task = self.task()
        self.assertEqual((task["ordinal"], task["state"], task["note"]), (2, "queued", "Handle the empty file"))
        self.assertEqual(self.resolve(result, outcome=True), {"status": "applied"})
        with self.assertRaises(control.Refused):
            self.resolve(result)
        self.assertNotIn("work-1-2", self.team.owner.requests)

    def test_review_and_apply_only_the_chosen_lead_request(self):
        self.click("workflow")
        self.click("operations")
        self.click("inbox")
        self.click("propose", "First proposal")
        self.click("inbox")
        self.click("propose", "Second proposal")
        self.team.state("draft")
        self.click("home")
        review = self.review("inbox", "allow")
        self.assertEqual(review["scope"]["item"]["request"], 1)
        self.assertNotIn("Second proposal", str(review))
        self.assertEqual(self.resolve(review), {"status": "applied"})
        self.assertEqual(self.task()["text"], "First proposal")
        deny = self.review("inbox", "deny", "Covered already")
        self.assertEqual(deny["scope"]["item"]["request"], 2)
        self.assertEqual(self.resolve(deny), {"status": "applied"})
        self.assertEqual(self.team.sql("SELECT count(*) FROM task"), [(1,)])
        self.assertIn("Covered already", str(self.team.view()))

    def test_no_prompt_or_question_handling_and_stale_queue(self):
        self.click("workflow")
        self.click("operations")
        self.click("inbox")
        self.click("question", "Private question")
        self.team.state("draft")
        report = attention.report(self.queue.inputs)
        with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
            self.review("inbox", "allow")
        self.click("ack")
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            decisions.review(self.queue.inputs, report["queueSha256"], 1, "allow")

    def test_owner_question_displaces_the_ordinary_unpark_and_has_no_queue_decision(self):
        flow = test_findings_flow.FindingsFlow()
        self.addCleanup(flow.doCleanups)
        flow.install()
        team = flow.team
        operators = [("guide", team.operator)]
        team.click("open", "1")
        team.click("park", "external Local update")
        prior = attention.report(operators)
        offer = decisions.review(operators, prior["queueSha256"], 1, "unpark")
        team.click("unpark")
        team.click("home")
        flow.through(test_findings_flow.WORK)
        team.click("pause")
        self.assertEqual(flow.drive()["status"], "paused")
        team.click("open", "1")
        team.click("defer", "owner")
        team.click("home")
        team.click("resume")
        flow.proofs[test_findings_flow.REVIEW] = dict(status="confirmed", active=True, value=6,
                                                      text=test_attention.PRIVATE)
        self.assertEqual(flow.drive()["status"], "parked")
        with patch.object(control.session_host.Host, "_worker", side_effect=AssertionError):
            report = attention.report(operators)
            item, = report["rows"]
            self.assertEqual((item["kind"], item["task"]), ("question", 1))
            self.assertIn("Read question", item["action"])
            for value in (test_attention.PRIVATE, "Write the guide", *team.secrets):
                self.assertNotIn(value, str(report))
            for command in ("answer", "decline", "unpark", "retry"):
                with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
                    decisions.review(operators, report["queueSha256"], 1, command)
            with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
                decisions.review(operators, prior["queueSha256"], 1, "unpark")
            with self.assertRaisesRegex(control.Refused, "changed_item"):
                decisions.resolve(operators[0], offer, offer["scopeSha256"])
            forged = deepcopy(offer)
            # Even with the current revision and budget, the external wait
            # no longer exists in the fresh snapshot.
            forged["scope"]["team"] = report["teams"][0]
            forged["scope"]["view"]["revision"] = report["teams"][0]["revision"]
            forged["scopeSha256"] = decisions.digest(forged["scope"])
            with self.assertRaisesRegex(control.Refused, "changed_item"):
                decisions.resolve(operators[0], forged, forged["scopeSha256"])
            forged["scope"]["item"]["condition"] = "owner"
            forged["scopeSha256"] = decisions.digest(forged["scope"])
            with self.assertRaisesRegex(control.Refused, "unsupported_decision"):
                decisions.resolve(operators[0], forged, forged["scopeSha256"])
        self.assertEqual(attention.report(operators), report)

    def test_view_offer_consumption_revocation_and_lost_intent(self):
        self.park()
        proposal = self.review("parked", "unpark")
        self.queue.source.cli("view")
        self.assertEqual(self.resolve(proposal), {"status": "stale"})
        proposal = self.review("parked", "unpark")
        self.click("home")
        with self.assertRaisesRegex(control.Refused, "changed_item"):
            self.resolve(proposal)
        proposal = self.review("parked", "unpark")
        with closing(sqlite3.connect(self.queue.root / "operator.db")) as db, db:
            db.execute("UPDATE installation SET state='revoked'")
        with self.assertRaisesRegex(control.Refused, "changed_installation"):
            self.resolve(proposal)
        self.assertEqual(self.task()["state"], "parked")

    def test_replaced_program_fenced_inside_the_display_lease(self):
        self.park()
        proposal = self.review("parked", "unpark")
        ticket = decisions._ticket

        def swapped(host, scope):
            row = ticket(host, scope)
            with host.db:
                host.db.execute("UPDATE installation SET program=?", (b"raise AssertionError()",))
            return row

        with patch.object(decisions, "_ticket", swapped), patch.object(
                control.session_host.Host, "_worker", side_effect=AssertionError):
            with self.assertRaisesRegex(control.Refused, "changed_installation"):
                self.resolve(proposal)
        self.assertEqual(self.task()["state"], "parked")

    def test_a_different_command_on_the_same_offer_is_not_the_approved_decision(self):
        self.park()
        review = self.review("parked", "unpark")
        ticket = decisions._ticket

        def raced(host, scope):
            row = ticket(host, scope)
            answer = self.queue.source.cli("command", "--id", "home", "--offer", scope["offer"])
            self.assertEqual(answer, {"status": "applied"})
            return row

        with patch.object(decisions, "_ticket", raced), self.assertRaisesRegex(control.Refused, "different_command"):
            self.resolve(review, outcome=True)
        self.assertEqual(self.task()["state"], "parked")

    def lost(self, *, committed):
        display = control.session_views._Display
        invoke = display.invoke

        def interrupt(owner, generation, method, event):
            if method == "command":
                if committed:
                    invoke(owner, generation, method, event)
                raise RuntimeError("lost reply")
            return invoke(owner, generation, method, event)

        return patch.object(display, "invoke", interrupt)

    def test_only_the_original_outcome_after_interruption(self):
        self.park()
        for committed in (False, True):
            review = self.review("parked", "unpark")
            with self.lost(committed=committed):
                self.assertEqual(self.resolve(review), {"status": "unknown"})
            with self.assertRaises(control.Refused):
                self.resolve(review)
            settled = {"status": "applied" if committed else "refused"}
            self.assertEqual(self.resolve(review, outcome=True), settled)
            self.assertEqual(self.resolve(review, outcome=True), settled)
            self.assertEqual(self.task()["state"], "queued" if committed else "parked")

    def lost_commit(self):
        self.park()
        review = self.review("parked", "unpark")
        before = self.team.path.read_bytes()
        with self.lost(committed=True):
            self.assertEqual(self.resolve(review), {"status": "unknown"})
        self.assertEqual(self.task()["state"], "queued")
        return review, before

    def assert_unresolved(self, review):
        with self.assertRaisesRegex(control.Refused, "changed_checkpoint"):
            self.resolve(review, outcome=True)
        with closing(sqlite3.connect(self.queue.root / "operator.db")) as db:
            self.assertEqual(db.execute("SELECT status FROM view_tickets WHERE status='unknown'").fetchall(),
                             [("unknown",)])

    def test_lost_commit_rejects_replaced_checkpoint(self):
        review, before = self.lost_commit()
        replacement = self.team.path.with_name("copy")
        replacement.write_bytes(before)
        replacement.replace(self.team.path)
        self.assert_unresolved(review)

    def test_lost_commit_rejects_in_place_rollback_with_absent_decision(self):
        review, before = self.lost_commit()
        self.team.path.write_bytes(before)
        self.assert_unresolved(review)

    def test_lost_commit_rejects_replaced_initialized_marker(self):
        review, _ = self.lost_commit()
        marker = self.team.path.with_name("checkpoint.initialized")
        replacement = self.team.path.with_name("copy")
        replacement.write_bytes(marker.read_bytes())
        replacement.replace(marker)
        self.assert_unresolved(review)

    def test_new_unknowns_between_snapshot_and_display_lease_block_decisions(self):
        self.park()
        proposal = self.review("parked", "unpark")
        ticket = decisions._ticket
        with closing(sqlite3.connect(self.queue.root / "operator.db")) as db, db:
            db.execute("CREATE TABLE whitewh_land(state TEXT)")
            db.execute("CREATE TABLE whitewh_switch(confirmed INTEGER)")
        for sql in ("INSERT INTO whitewh_land VALUES('unknown')",
                    "INSERT INTO whitewh_switch VALUES(NULL)",
                    "INSERT INTO effects(state) VALUES('unknown')",
                    "INSERT INTO effects(state) VALUES('declining')",
                    "INSERT INTO effects(delivery) VALUES('unknown')"):
            def raced(host, scope):
                row = ticket(host, scope)
                with host.db:
                    host.db.execute(sql)
                return row

            with self.subTest(sql=sql), patch.object(decisions, "_ticket", raced), self.assertRaisesRegex(
                    control.Refused, "unresolved_input"):
                self.resolve(proposal)
            self.assertEqual(self.task()["state"], "parked")
            with closing(sqlite3.connect(self.queue.root / "operator.db")) as db, db:
                db.execute("DELETE FROM whitewh_land")
                db.execute("DELETE FROM whitewh_switch")
                db.execute("DELETE FROM effects")
        self.assertEqual(self.resolve(proposal), {"status": "applied"})

    def test_lost_navigation_stops_before_decision_and_returns_original_offer_reference(self):
        self.park()
        self.click("home")
        with self.lost(committed=True):
            stopped = self.review("parked", "unpark")
        self.assertEqual(stopped["status"], "unknown")
        self.assertNotIn("scope", stopped)
        lookup = self.queue.source.cli("outcome", "--offer", stopped["navigationOffer"])
        self.assertEqual(lookup, {"status": "applied"})
        self.assertEqual(self.task()["state"], "parked")


if __name__ == "__main__":
    unittest.main()
