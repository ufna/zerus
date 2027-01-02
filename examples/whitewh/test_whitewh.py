"""Public provider contract exercised against a deterministic, private operator."""

from contextlib import closing
import json
from pathlib import Path
import secrets
import sqlite3
import tempfile
import unittest

from scripts.extensions.provider_lab import desktop, protocol, session_desktop, views
import whitewh as w


PAGE = {"surface": "page", "selection": None}
# This scripted operator also delivers trusted build and landing receipts.
SOURCE_PAGE = dict(PAGE, sourceOperator=1)


def token():
    return secrets.token_hex(16)


class LostReply(Exception):
    pass


class Operator:
    """Preserve the exact request across restarts. One unresolved send per slot."""

    def __init__(self):
        self.targets = [token() for _ in range(4)]
        self.handles = [token() for _ in range(4)]
        self.requests = {}
        self.replies = {}
        self.votes = {}
        self.reject = {}
        self.hold = set()
        self.before = self.after = self.unknown = None
        self.reset()

    def reset(self):
        self.calls = []
        self.effects = 0

    def __call__(self, request):
        assert protocol.valid_request(request), request
        self.calls.append(request)
        assert len(self.calls) <= 4
        if request["op"] == "targets":
            return {"targets": self.targets.copy()}
        if request["op"] == "receipt":
            original = request["request"]
            key = original["id"]
            if self.unknown == key:
                return {"status": "unknown"}
            if key not in self.requests:
                return {"status": "absent"}
            assert self.requests[key] == original
            return self.replies[key].copy()
        self.effects += 1
        assert self.effects == 1
        key = request["id"]
        assert key not in self.requests
        if key == self.before:
            raise LostReply
        if key in self.reject:
            reply = dict(status="refused", reason=self.reject[key])
        elif request["op"] == "start":
            index = self.targets.index(request["target"])
            reply = dict(status="confirmed", session=self.handles[index])
        else:
            assert request["op"] == "send" and request["session"] in self.handles
            assert request["text"].isprintable() and not request["text"].startswith(("!", "/"))
            for other, item in self.requests.items():
                if item.get("session") == request["session"]:
                    prior = self.replies[other]
                    assert prior["status"] == "refused" or "result" in prior
            reply = dict(status="confirmed")
            if key not in self.hold:
                reply["result"] = self.votes.get(key, 1)
        self.requests[key] = request.copy()
        self.replies[key] = reply
        if key == self.after:
            raise LostReply
        return {"status": "unknown"}


class WhiteWh(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.path = Path(scratch.name) / "checkpoint"
        self.owner = Operator()

    def sql(self, query):
        with closing(sqlite3.connect(self.path)) as db:
            return db.execute(query).fetchall()

    def view(self, location=SOURCE_PAGE):
        result = w.view(self.path, location)
        views.validate(result)
        return result

    def offers(self, location=SOURCE_PAGE):
        return [a["id"] for a in self.view(location)["actions"]]

    def form(self, key, value=None, location=SOURCE_PAGE):
        event = dict(location, revision=self.view(location)["revision"], request=token(), id=key)
        if value is not None:
            event["value"] = value
        return event

    def click(self, key, value=None, location=SOURCE_PAGE, status="applied"):
        event = self.form(key, value, location)
        if status == "applied":
            self.assertIn(key, self.offers(location))
        self.assertEqual(w.command(self.path, event), {"status": status}, (key, value))
        self.assertEqual(w.outcome(self.path, {"request": event["request"]}), {"status": status})
        self.view(location)
        return event

    def step(self):
        self.owner.reset()
        report = w.native_step(self.path, self.owner)
        self.assertLess(len(json.dumps(report).encode()), 4096)
        self.view()
        return report

    def until(self, condition, limit=180):
        for _ in range(limit):
            result = self.step()
            if condition(result):
                return result
        self.fail(f"Condition not met. Last report {result}")

    def state(self, expected):
        return self.until(lambda result: result["status"] == expected)

    def use(self, number, pipeline):
        self.click("open", str(number))
        self.click("pipeline", pipeline)
        self.click("home")

    def test_installer_and_empty_projection(self):
        source = Path(w.__file__).read_text()
        self.assertEqual(desktop._validate(source, session_desktop._manifest, session=True)[:2],
                         ("whitewh.teams", "WhiteWh Teams"))
        self.assertEqual(w.groups(self.path, {}), {"groups": []})
        self.assertEqual(w.outcome(self.path, {"request": token()}), {"status": "unknown"})
        self.assertFalse(self.path.exists())
        self.assertEqual(self.step()["status"], "draft")
        self.assertFalse(self.owner.calls)
        self.assertEqual(self.view(), self.view())
        self.assertEqual(self.offers(dict(surface="tab", selection=token())), [])

    def test_atomic_edits_and_recovery(self):
        event = self.click("add", "Add examples")
        self.assertEqual(w.command(self.path, event), {"status": "applied"})
        self.assertEqual(w.command(self.path, dict(event, value="Other")), {"status": "refused"})
        self.assertEqual(w.notify(self.path, event), {"status": "refused"})
        self.assertEqual(w.command(self.path, dict(event, request=token())), {"status": "stale"})
        self.assertEqual(len(self.sql("SELECT * FROM task")), 1)
        self.assertEqual(w.outcome(self.path, {"request": token()}), {"status": "absent"})
        self.click("approve", "not a button value", status="refused")
        self.click("add", "[2] Self", status="refused")
        self.click("add", "[1,1] Repeat", status="refused")
        self.click("add", "unsafe\u200btext", status="refused")
        self.click("add", "ж" * 55, status="refused")
        self.click("add", "ж" * 54)
        self.click("open", "2")
        self.click("criteria", "extra", status="refused")
        self.assertIn({"label": "Acceptance", "value": "Complete the requested task"}, self.view()["rows"])
        self.path.unlink()
        self.assertEqual(w.outcome(self.path, event), {"status": "unknown"})
        with self.assertRaises(ValueError):
            self.view()
        self.assertFalse(self.path.exists())

    def test_parallel_dependencies_pause_reassignment_and_correction(self):
        self.owner.hold.add("work-1-1")
        self.owner.votes["review-1-1"] = 0
        for text in ("Write introduction", "Prepare diagram", "[1,2] Assemble guide"):
            self.click("add", text)
        self.click("open", "3")
        self.click("criteria", "Two sections")
        self.assertEqual(self.view()["graph"][-1]["after"], ["t1", "t2"])
        self.click("home")
        self.assertTrue(self.step()["idle"])
        self.assertFalse(self.owner.requests)
        self.click("approve")
        self.until(lambda r: r["completed"] == 1)
        self.assertNotIn("work-3-1", self.owner.requests)
        self.click("pause")
        self.click("open", "3")
        self.click("assign", "3")
        self.click("home")
        self.owner.replies["work-1-1"]["result"] = 1
        self.assertEqual(self.step()["status"], "paused")
        self.assertNotIn("review-1-1", self.owner.requests)
        self.click("resume")
        result = self.state("done")
        self.assertEqual((result["completed"], result["returns"]), (3, 1))
        messages = self.owner.requests
        self.assertIn("review declined", messages["work-1-2"]["text"])
        self.assertIn("Two sections", messages["work-3-1"]["text"])
        self.assertEqual(messages["work-3-1"]["session"], self.owner.handles[2])
        self.assertLess(list(messages).index("review-1-2"), list(messages).index("work-3-1"))
        self.assertEqual(self.sql("SELECT ordinal,state FROM attempt WHERE task=1 ORDER BY ordinal"),
                         [(1, "returned"), (2, "accepted")])
        self.assertEqual(self.step(), result)
        self.assertFalse(self.owner.calls)

    def test_four_busy_slots_share_one_bounded_poll(self):
        for i in range(1, 5):
            self.click("add", f"Item {i}")
            self.click("open", str(i))
            self.click("pipeline", "none")
            self.click("assign", str(i))
            self.click("home")
            self.owner.hold.add(f"work-{i}-1")
        self.click("approve")
        self.until(lambda r: set(r["pending"]) == self.owner.hold)
        report = self.step()
        self.assertEqual(len(self.owner.calls), 4)
        self.assertEqual(self.owner.effects, 0)
        self.assertEqual(set(report["pending"]), self.owner.hold)
        for key in self.owner.hold:
            self.owner.replies[key]["result"] = 1
        self.assertEqual(self.step()["completed"], 4)
        self.assertEqual(self.owner.effects, 0)

    def test_editable_graph_uses_phase_policy_and_stale_bindings(self):
        graph = dict(PAGE, features=["graph.edit/1"])
        self.click("add", "Prepare")
        self.click("phases")
        self.click("extend", "Later")
        self.click("add", "Future")
        self.click("phases")
        self.click("select", "1")
        for n in range(3, 65):
            self.click("add", "Task " + str(n) + "ж" * 40)
        self.click("workflow")
        self.click("board")
        self.assertNotIn("dependencies", self.offers())
        self.click("dependencies", location=graph)
        result = self.view(graph)
        self.assertNotIn("graphEdit", self.view())
        self.assertEqual(len(result["graph"]), 64)
        self.assertLess(len(w.encode(result).encode()), 64000)
        self.assertEqual(result["graphEdit"]["allowed"][1], dict(id="t3", choices=["t1"]))
        for bad in ("t3 t2", "t3 t3", "t4 t3 t1", "t4 t1 t1", "t1", "t0", "t7 junk",
                    "t65 t1", "t64 t1 t3 t4 t5 t6 t7 t8 t9 t10"):
            self.click("replace", bad, graph, status="refused")
        old = self.form("replace", "t64 t1", graph)
        self.click("replace", "t64 t1 t3", graph)
        self.assertEqual(w.command(self.path, old), {"status": "stale"})
        self.assertEqual(self.view(graph)["graph"][-1]["after"], ["t1", "t3"])
        self.click("replace", "t64", graph)
        self.assertFalse(self.view(graph)["graph"][-1]["after"])
        self.click("return", location=graph)
        self.assertIn("dependencies", self.offers(graph))

    def test_released_graph_is_read_only_across_pages(self):
        graph = dict(PAGE, features=["graph.edit/1"])
        for i in range(30):
            self.click("add", (f"[{i}] " if i else "") + f"Entry {i + 1}")
        self.click("approve")
        self.click("workflow")
        self.click("board")
        self.click("dependencies", location=graph)
        view = self.view(graph)
        self.assertEqual(len(view["graph"]), 30)
        self.assertEqual(view["graphEdit"], dict(max=8, editable=[]))
        self.assertEqual(self.offers(graph), ["return"])
        self.click("replace", "t30", graph, status="refused")
        self.assertEqual(self.view(graph)["graph"][-1]["after"], ["t29"])

    def test_graph_editor_paging_and_phase_dependency_guards(self):
        for i in range(18):
            self.click("add", f"Task {i+1}")
        self.click("prev")
        self.click("open", "18")
        self.click("links")
        self.click("need-1")
        self.click("next")
        self.click("need-5")
        self.click("save")
        self.assertEqual(self.view()["graph"][-1]["after"], ["t1", "t5"])
        self.click("links")
        self.click("drop-1")
        self.click("task")
        self.assertEqual(self.view()["graph"][-1]["after"], ["t1", "t5"])
        self.click("home")
        self.click("phases")
        self.click("extend", "Later")
        self.click("add", "[18] Cross phase")
        self.click("phases")
        self.click("select", "1")
        self.click("add", "[19] Reverse phase edge", status="refused")
        self.click("add", "Other")
        self.click("workflow")
        self.click("board")
        self.click("layers")
        self.click("next")
        self.click("workflow")
        self.click("profile")
        self.assertIn("#19", str(self.view()))

    def test_phases_and_output_exclusion(self):
        self.click("add", "Prepare A")
        self.click("add", "Prepare B")
        for n in ("1", "2"):
            self.click("open", n)
            self.click("settings")
            self.click("output", "guide")
            self.click("home")
        self.click("phases")
        self.click("extend", "Barrier")
        self.click("add", "Finish")
        self.click("approve")
        self.assertTrue(self.step()["idle"])
        self.assertFalse(self.owner.requests)
        self.click("phases")
        self.click("select", "1")
        self.click("approve")
        self.state("done")
        keys = list(self.owner.requests)
        self.assertLess(keys.index("review-1-1"), keys.index("work-2-1"))
        self.assertLess(keys.index("review-2-1"), keys.index("work-3-1"))

    def test_nonbarrier_starts_before_unapproved_phase(self):
        self.click("add", "Older draft")
        self.click("phases")
        self.click("extend", "Parallel")
        self.click("phases")
        self.click("barrier")
        self.click("home")
        self.click("add", "Independent")
        self.click("approve")
        result = self.state("draft")
        self.assertEqual(result["completed"], 1)
        self.assertNotIn("work-1-1", self.owner.requests)

    def test_custom_pipeline_templates_independence_and_preview(self):
        c = self.click
        c("designer")
        c("catalog")
        c("builder")
        for stage in ("review", "test", "lead"):
            c("append-" + stage)
        c("undo")
        c("save", "code", status="refused")
        c("save", "ci")
        c("default", "ci")
        c("home")
        c("add", "Prepare fixtures")
        c("open", "1")
        c("assign", "4")
        c("home")
        self.assertNotIn("approve", self.offers())
        c("open", "1")
        c("settings")
        c("routes", "2 3 1")
        c("minutes", "45")
        c("task")
        c("preview")
        c("pass")
        c("fail")
        self.assertIn("Attempt 2", str(self.view()))
        c("pass")
        c("pass")
        c("pass")
        self.assertIn("Accepted", str(self.view()))
        c("task")
        c("home")
        self.assertFalse(self.step()["pending"])
        self.assertFalse(self.owner.calls)
        c("add", "[1] Verify")
        c("designer")
        c("templates")
        c("save", "Fixture plan")
        c("apply", "Fixture plan")
        c("open", "4")
        self.assertEqual(self.view()["graph"][-1]["after"], ["t3"])
        c("home")
        c("phases")
        c("select", "1")
        c("approve")
        self.assertEqual(self.state("draft")["completed"], 2)
        self.assertEqual(self.owner.requests["review-1-1"]["session"], self.owner.handles[1])

    def test_designer_proposal_is_separate_from_task_release(self):
        c = self.click
        c("designer")
        c("name", "Atlas")
        c("goal", "Tidy the release tool")
        c("suggest")
        self.assertFalse(self.owner.requests)
        self.state("draft")
        self.assertEqual(list(self.owner.requests), ["start-1", "design-2"])
        self.assertIn("Lead suggests", str(self.view()))
        c("apply")
        c("members")
        c("role", "2 Backend")
        c("home")
        c("add", "Test the tool")
        self.assertIn("code", str(self.view()))
        self.assertTrue(self.step()["idle"])
        c("approve")
        self.state("done")
        group = w.groups(self.path, {})
        self.assertEqual(group["groups"][0]["label"], "Atlas")
        self.assertEqual([x["label"] for x in group["groups"][0]["members"]],
                         ["Lead", "Backend", "Worker B", "Reviewer"])
        self.assertTrue(group["groups"][0]["members"][0]["primary"])

    def test_one_session_owner_decisions_and_bound_tab(self):
        c = self.click
        c("designer")
        c("session")
        c("slot", "3")
        c("step", "Write sample")
        c("step", "Update the manual")
        c("home")
        c("approve")
        gate = self.state("waiting")
        self.assertEqual(gate["gate"], "decide")
        self.assertNotIn("work-2-1", self.owner.requests)
        c("workflow")
        c("waiting")
        c("return")
        self.state("waiting")
        c("accept")
        self.state("waiting")
        c("accept")
        self.assertEqual(self.state("done")["returns"], 1)
        self.assertEqual([k for k in self.owner.requests if k.startswith("start-")], ["start-3"])
        self.assertIn("verify-1-2", self.owner.requests)
        c("home")
        c("phases")
        c("extend", "Revisions")
        c("add", "Review samples")
        selection = token()
        tab = dict(surface="tab", member=self.owner.handles[2], selection=selection)
        c("step-3." + selection, "Follow up", tab)
        event = self.form("links-4." + selection, "1,3", tab)
        for alternate in (dict(tab, selection=token()), dict(tab, member=token()), PAGE):
            self.assertEqual(w.command(self.path, dict(event, **alternate, request=token())), {"status": "refused"})
        self.assertEqual(w.command(self.path, event), {"status": "applied"})
        c("open", "4")
        self.assertIn({"label": "Depends on", "value": "#1, #3"}, self.view()["rows"])

    def test_trusted_build_gate_exact_ticket_and_digest(self):
        c = self.click
        c("add", "Prepare package")
        self.use(1, "release")
        c("approve")
        gate = self.state("build")
        self.assertTrue(gate["idle"])
        self.assertEqual(gate["ticket"], self.step()["ticket"])
        self.assertFalse(self.owner.calls)
        c("workflow")
        c("waiting")
        self.assertNotIn("pass", self.offers())
        self.assertNotIn("accept", self.offers())
        digest = "f" * 64
        bad = dict(request=token(), value=f"{token()} pass {digest}")
        self.assertEqual(w.notify(self.path, bad), {"status": "stale"})
        event = dict(request=token(), value=f"{gate['ticket']} fail {digest}")
        for _ in range(2):
            self.assertEqual(w.notify(self.path, event), {"status": "applied"})
        self.assertEqual(w.notify(self.path, dict(event, value=bad["value"])), {"status": "refused"})
        self.assertEqual(w.outcome(self.path, event), {"status": "applied"})
        second = self.state("build")
        self.assertEqual(second["build_attempt"], 2)
        self.assertNotEqual(second["ticket"], gate["ticket"])
        self.assertEqual(w.notify(self.path, dict(event, request=token())), {"status": "stale"})
        self.assertNotIn("lead-1-1", self.owner.requests)
        result = dict(request=token(), value=f"{second['ticket']} pass {digest}")
        self.assertEqual(w.notify(self.path, result), {"status": "applied"})
        self.state("done")
        self.assertIn("lead-1-2", self.owner.requests)
        self.assertEqual(self.sql("SELECT state,evidence FROM stage_run WHERE kind='build' ORDER BY ordinal"),
                         [("failed", digest), ("passed", digest)])
        c("workflow")
        c("builds")
        self.assertIn(digest, str(self.view()))

    def test_desktop_build_cannot_be_settled_by_operator(self):
        self.click("add", "Prepare program")
        self.use(1, "desktop")
        self.click("approve")
        gate = self.state("waiting")
        digest = "3" * 64
        event = dict(request=token(), value=f"{gate['ticket']} pass {digest}")
        self.assertEqual(w.notify(self.path, event), {"status": "stale"})
        self.click("workflow")
        self.click("waiting")
        self.click("pass", "wrong", status="refused")
        self.click("pass", digest)
        self.state("done")
        self.assertEqual(self.sql("SELECT evidence FROM stage_run WHERE kind='owner'"), [(digest,)])

    def test_no_replay_after_failure_before_admission(self):
        self.owner.before = "start-2"
        self.click("add", "Prepare")
        self.click("approve")
        with self.assertRaises(LostReply):
            self.step()
        for _ in range(3):
            report = self.step()
            self.assertEqual(report["status"], "blocked")
            self.assertIn("Missing", report["reason"])
            self.assertEqual(report["pending"], ["start-2"])
            self.assertEqual(self.owner.effects, 0)
        self.assertEqual(self.sql("SELECT state FROM stage_run"), [("missing",)])

    def test_unknown_first_lookup_never_authorizes_later_submission(self):
        self.owner.unknown = "start-2"
        self.click("add", "First")
        self.click("approve")
        self.assertEqual(self.step()["pending"], ["start-2"])
        self.owner.unknown = None
        self.assertEqual(self.step()["status"], "blocked")
        self.assertFalse(self.owner.requests)

    def test_reply_lost_after_admission_survives_upgrade_and_rollback(self):
        self.owner.after = "work-1-1"
        self.click("add", "Prepare")
        self.click("approve")
        self.step()
        with self.assertRaises(LostReply):
            self.step()
        self.assertEqual(self.sql("SELECT state FROM stage_run WHERE id='work-1-1'"), [("reserved",)])
        for old, new in ((1, 2), (2, 1)):
            self.assertEqual(w.migrate(self.path, {"from": old, "to": new}), {"schema": new})
            self.assertEqual(self.sql("PRAGMA user_version"), [(new,)])
        self.assertEqual(self.state("done")["effects"], 4)
        self.assertEqual(len(self.owner.requests), 4)

    def test_invalid_refused_and_exhausted_attempts_need_explicit_action(self):
        self.owner.votes.update({"review-1-1": 0, "review-1-2": 0, "work-1-3": True})
        self.owner.reject["work-1-4"] = "busy"
        self.click("add", "Make example")
        self.click("approve")
        self.assertEqual(self.state("blocked")["returns"], 2)
        self.click("open", "1")
        self.click("assign", "3")
        self.click("retry", "Correct spelling")
        self.state("blocked")
        self.assertIn("Unexpected result", str(self.view()))
        self.click("retry", "Confirm output")
        self.state("blocked")
        self.assertIn("busy", str(self.view()))
        self.click("retry", "Verify once ready")
        self.state("done")
        self.click("history")
        self.click("next")
        self.assertIn("review-1-5", str(self.view()))
        self.assertEqual(self.owner.requests["work-1-3"]["session"], self.owner.handles[2])

    def test_refused_start_keeps_slot_unavailable(self):
        self.owner.reject["start-2"] = "session"
        self.click("add", "Write guide")
        self.click("approve")
        self.state("blocked")
        self.click("open", "1")
        self.assertNotIn("retry", self.offers())
        self.click("assign", "3")
        self.click("retry", "Use this slot")
        self.state("done")
        self.assertIn("start-3", self.owner.requests)

    def test_conflicting_operator_record_has_no_retry_button(self):
        self.owner.reject["work-1-1"] = "conflict"
        self.click("add", "Task")
        self.click("approve")
        self.assertIn("Conflicting operator", self.state("blocked")["reason"])
        self.click("open", "1")
        self.assertNotIn("retry", self.offers())
        self.assertEqual(self.step()["status"], "blocked")
        self.assertFalse(self.owner.calls)

    def test_malformed_targets(self):
        self.owner.targets[1] = self.owner.targets[0]
        self.click("add", "Task")
        self.click("approve")
        self.assertEqual(self.step()["status"], "blocked")
        self.assertFalse(self.owner.requests)

    def test_duplicate_session_handle_cannot_become_own_reviewer(self):
        self.owner.handles[3] = self.owner.handles[1]
        self.click("add", "Task")
        self.click("approve")
        result = self.state("blocked")
        self.assertIn("duplicate", result["reason"])
        self.assertNotIn("review-1-1", self.owner.requests)
        self.click("open", "1")
        self.assertNotIn("retry", self.offers())

    def test_review_findings_reach_worker_and_history(self):
        self.owner.votes["test-1-1"] = 4
        self.click("add", "Add usage help")
        self.use(1, "code")
        self.click("approve")
        self.assertEqual(self.state("done")["returns"], 1)
        self.assertIn("failing tests", self.owner.requests["work-1-2"]["text"])
        self.assertEqual(self.sql("SELECT state,evidence FROM stage_run WHERE id='test-1-1'"),
                         [("failed", "failing tests")])

    def test_worst_case_message_size(self):
        task = dict(n=64, ordinal=10, criteria="ж" * 27, text="x" * 54, note="x" * 32)
        for kind in w.INSTRUCTIONS:
            text = w.prompt(task, kind)
            self.assertLessEqual(len(text.encode()), 256)
            self.assertIn(task["criteria"], text)

    def test_full_plan_and_operation_budget(self):
        for i in range(64):
            self.click("add", f"Item {i+1}")
        self.assertNotIn("add", self.offers())
        self.assertNotIn("approve", self.offers())
        for i in (2, 3, 4):
            self.use(i, "none")
        self.owner.votes["review-1-1"] = 0
        self.click("approve")
        result = self.state("blocked")
        self.assertEqual(result["effects"], 128)
        self.assertIn("128 operations", result["reason"])
        self.assertLess(self.path.stat().st_size, 16 * 1024 * 1024)


if __name__ == "__main__":
    unittest.main()
