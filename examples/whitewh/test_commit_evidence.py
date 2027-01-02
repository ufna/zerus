"""A private operator records a pinned range before exposing a successful Work receipt."""

import json
from functools import partial
import unittest
from unittest.mock import patch

import test_brief
import test_whitewh as base
import whitewh as w


BASE, HEAD = "a" * 40, "b" * 40
WORK = "work-1-1"


class CommitEvidence(unittest.TestCase):
    def setUp(self):
        self.app = base.WhiteWh()
        self.app.setUp()
        self.addCleanup(self.app.doCleanups)
        self.owner, self.click, self.sql = self.app.owner, self.app.click, self.app.sql

    def prepare(self, pipeline="code", title="Fix parser", criteria=""):
        self.click("add", title)
        self.click("open", "1")
        self.click("pipeline", pipeline)
        if criteria:
            self.click("criteria", criteria)
        self.click("home")
        self.click("approve")

    def task(self):
        return json.loads(self.sql("SELECT data FROM task WHERE number=1")[0][0])

    def submitted(self, key=WORK):
        self.app.until(lambda r: key in r["pending"])
        self.assertEqual(self.owner.replies[key], {"status": "confirmed", "result": 1})

    def notify(self, proof=f"{BASE} {HEAD}", *, key=WORK, status="applied"):
        event = dict(request=base.token(), value=f"commit {key} {proof}")
        result = {"status": status}
        self.assertEqual(w.notify(self.app.path, event), result)
        self.assertEqual(w.outcome(self.app.path, {"request": event["request"]}), result)
        return event

    def test_exact_work_and_full_range_survive_migration_before_every_check(self):
        self.prepare(criteria="No crash")
        self.submitted()
        before = self.owner.requests[WORK]["text"]
        event = self.notify()
        pin = dict(base=BASE, head=HEAD, work=WORK)
        self.assertEqual(self.task()["commit"], pin)
        self.assertEqual(w.prompt(self.task(), "work"), before)
        self.click("open", "1")
        page = self.app.view()
        self.assertIn(f"Base {BASE}  /  Head {HEAD}", str(page))
        self.assertEqual(self.sql("PRAGMA user_version"), [(801,)])
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})
        self.assertEqual(self.app.view(), page)
        self.assertEqual(w.notify(self.app.path, dict(event, value=f"commit {WORK} missing")), {"status": "refused"})
        self.notify()
        self.notify(f"{HEAD} {BASE}", status="stale")
        self.notify("missing", status="stale")
        for a, b in ((1, 2), (2, 1)):
            w.migrate(self.app.path, {"from": a, "to": b})
            self.assertEqual(self.sql("PRAGMA user_version"), [(800 + b,)])
        self.app.state("done")
        for kind in ("review", "test", "lead"):
            wire = self.owner.requests[f"{kind}-1-1"]["text"]
            self.assertIn(f"only Git objects {BASE}..{HEAD}", wire)
            self.assertIn("No edits.", wire)
            self.assertIn("Fix parser. Require No crash.", wire)
            self.assertLessEqual(len(wire.encode()), w.MESSAGE_BYTES)
        self.assertEqual(self.task()["commit"], pin)
        self.notify(status="stale")
        self.notify("missing", status="stale")
        self.assertEqual(w.notify(self.app.path, event), {"status": "applied"})

    def test_sha256_verify_awaits_the_person_and_retains_the_exact_range(self):
        self.prepare("solo", "Fix")
        self.submitted()
        first, last = "c" * 64, "d" * 64
        self.notify(f"{first} {last}")
        self.app.state("waiting")
        wire = self.owner.requests["verify-1-1"]["text"]
        self.assertIn(f"Verify only Git objects {first}..{last}", wire)
        self.assertEqual(self.task()["state"], "gate")
        self.assertLessEqual(len(wire.encode()), 256)

    def test_invalid_claims_never_change_a_pending_task_or_upgrade_a_checkpoint(self):
        self.prepare()
        self.notify(status="stale")
        self.notify("missing", status="stale")
        self.submitted()
        original = self.task()
        version = self.app.view()["revision"]
        for key in ("work-1-2", "work-2-1", "work-1-1-resume"):
            self.notify(key=key, status="stale")
            self.notify("missing", key=key, status="stale")
        for key in ("review-1-1", "work-01-1", "work-1-0", "work-1-1-"):
            self.notify(key=key, status="refused")
        for value in (f"{HEAD} {HEAD}", f"{BASE} {'c'*64}", f"{BASE} {HEAD[:-1]}",
                      f"{BASE} {HEAD}b", f"{BASE} {HEAD.upper()}", f"{BASE} {'0'*40}",
                      f"{BASE} {HEAD} ", f"{BASE} HEAD", "missing extra", "missing\n"):
            self.notify(value, status="refused")
        self.assertEqual(self.task(), original)
        self.assertEqual(self.app.view()["revision"], version)
        self.assertEqual(self.sql("PRAGMA user_version"), [(1,)])
        self.app.state("done")
        self.assertNotIn("Git objects", self.owner.requests["review-1-1"]["text"])
        self.assertNotIn("commit", self.task())

    def test_identity_checks_include_original_request_and_open_attempt(self):
        self.prepare()
        self.submitted()
        with w.store(self.app.path) as db:
            db.execute("UPDATE stage_run SET request='{}' WHERE id=?", (WORK,))
        self.notify(status="stale")
        self.notify("missing", status="stale")
        with w.store(self.app.path) as db:
            db.execute("UPDATE stage_run SET request=? WHERE id=?", (w.encode(self.owner.requests[WORK]), WORK))
            db.execute("UPDATE attempt SET state='returned' WHERE task=1")
        self.notify(status="stale")
        self.notify("missing", status="stale")
        self.assertEqual(self.sql("PRAGMA user_version"), [(1,)])

    def test_pending_delivery_and_lost_operator_reply_resolve_with_one_work_request(self):
        self.prepare("docs")
        self.owner.after = WORK
        with self.assertRaises(base.LostReply):
            self.submitted()
        self.assertEqual(self.sql("SELECT state FROM stage_run WHERE kind='work'"), [("reserved",)])
        self.notify()
        self.owner.unknown = WORK
        self.app.step()
        self.assertEqual(self.owner.effects, 0)
        self.owner.unknown = None
        self.app.state("done")
        self.assertEqual(list(self.owner.requests), ["start-2", WORK, "start-4", "review-1-1"])
        self.assertIn(f"{BASE}..{HEAD}", self.owner.requests["review-1-1"]["text"])

    def test_missing_proof_holds_even_a_work_only_pipeline_and_manual_retry_starts_clean(self):
        self.prepare("none")
        self.owner.hold.add(WORK)
        self.app.until(lambda r: WORK in r["pending"])
        self.app.step()
        self.assertEqual(self.sql("SELECT state FROM stage_run WHERE kind='work'"), [("delivered",)])
        self.owner.replies[WORK]["result"] = 1
        self.notify("missing")
        self.notify("missing")
        self.notify(status="stale")
        self.assertEqual(self.task()["commit_missing"], WORK)
        self.assertEqual(self.task()["state"], "running")
        self.assertEqual(self.sql("PRAGMA user_version"), [(801,)])
        self.assertEqual(self.app.state("blocked")["held"], [1])
        self.assertEqual(self.task()["reason"], "No verified commit")
        self.assertEqual(self.sql("SELECT state FROM attempt"), [("held",)])
        self.assertEqual(self.sql("SELECT state,result FROM stage_run WHERE kind='work'"), [("passed", "1")])
        self.assertNotIn("work-1-2", self.owner.requests)
        self.click("open", "1")
        self.click("retry", "Commit the changes")
        self.assertNotIn("commit_missing", self.task())
        self.submitted("work-1-2")
        self.notify("missing", status="stale")
        self.notify(key="work-1-2")
        self.app.state("done")
        self.assertEqual(self.task()["commit"]["work"], "work-1-2")

    def test_oversize_range_refuses_atomically_and_can_be_marked_missing(self):
        self.prepare("code", "Ж" * 44)
        self.submitted()
        original, page = self.task(), self.app.view()
        self.assertFalse(w.commit_prompt_fits(original, BASE, HEAD))
        self.assertTrue(w.commit_prompt_fits(original, BASE, HEAD, max_bytes=1024))
        self.notify(status="refused")
        self.assertEqual(self.task(), original)
        self.assertEqual(self.app.view(), page)
        self.assertEqual(self.sql("PRAGMA user_version"), [(1,)])
        self.notify("missing")
        self.app.state("blocked")
        self.assertEqual(list(self.owner.requests), ["start-2", WORK])
        self.assertEqual(self.task()["reason"], "No verified commit")

    def test_custom_pipeline_preflights_every_check_in_utf8_and_preserves_other_scope(self):
        self.prepare("none")
        task = dict(self.task(), pipeline="custom", parent=2, details="Ж" * 140,
                    baseline=dict(attempt=1, outputs="a.rs", prior="b.rs"))
        catalog = {"custom": ["lead", "build", "review", "test"]}
        candidate = dict(task, commit=dict(work=WORK, base=BASE, head=HEAD))
        messages = [w.prompt(candidate, stage, max_bytes=1024) for stage in ("lead", "review", "test")]
        for message in messages:
            self.assertIn("Scope a.rs. Preserve prior edits in b.rs.", message)
            self.assertIn(task["details"], message)
        # A compact ticket label can replace the explanatory sentence.
        # No scope, instruction, Git identity or verdict code can be cut.
        compact = [text.split(" The Zerus ticket")[0] + " Status " + text.split(" Report ")[-1]
                   for text in messages]
        maximum = max(len(text.encode()) for text in compact)
        self.assertLess(len(compact[0].encode()), maximum)
        for stage, short in zip(("lead", "review", "test"), compact):
            self.assertEqual(w.prompt(candidate, stage, max_bytes=len(short.encode())), short)
        self.assertTrue(w.commit_prompt_fits(task, BASE, HEAD, max_bytes=maximum, catalog=catalog))
        self.assertFalse(w.commit_prompt_fits(task, BASE, HEAD, max_bytes=maximum - 1, catalog=catalog))
        self.assertNotIn("commit", task)

    def test_installed_extended_plan_preserves_the_full_brief_or_rejects_the_whole_pin(self):
        source = test_brief.Brief()
        source.setUp()
        self.addCleanup(source.doCleanups)
        row = test_brief.brief()
        module = source.provider(source.prepare(test_brief.plan(row)))
        self.assertEqual(module.MESSAGE_BYTES, 1024)
        validate = partial(base.protocol.valid_request, text_bytes=module.MESSAGE_BYTES)
        with patch.object(base, "w", module), patch.object(base.protocol, "valid_request", validate):
            self.click("approve")
            self.submitted()
            oversized = dict(request=base.token(), value=f"commit {WORK} {'a'*64} {'b'*64}")
            self.assertEqual(module.notify(self.app.path, oversized), {"status": "refused"})
            self.assertNotIn("commit", self.task())
            valid = dict(request=base.token(), value=f"commit {WORK} {BASE} {HEAD}")
            self.assertEqual(module.notify(self.app.path, valid), {"status": "applied"})
            self.app.state("done")
            for kind in ("review", "test", "lead"):
                message = self.owner.requests[f"{kind}-1-1"]["text"]
                for content in (row["text"], row["criteria"], row["details"], f"{BASE}..{HEAD}"):
                    self.assertIn(content, message)
                self.assertLessEqual(len(message.encode()), 1024)
            # Stress the 12-row projection with a wait, a routing issue and optional hints.
            with module.store(self.app.path) as db:
                project = module.Project(db)
                project.meta.update(screen="task", focus=1)
                project.tasks[1].update(state="parked", park=dict(kind="external", note="QA"),
                                        work_role="writer", urgent=True, admitted=1, note="Fix earlier")
                view = module.page(project, base.PAGE).view
            base.views.validate(view)
            fields = {r["label"]: r["value"] for r in view["rows"]}
            self.assertEqual(fields["Depends on"], "None")
            self.assertEqual(fields["Details"] + fields["Details (part 2)"], row["details"])
            self.assertEqual(fields[f"Git range / {WORK}"], f"Base {BASE}  /  Head {HEAD}")
            self.assertEqual((fields["Waiting for"], fields["Findings"]), ("QA", "Fix earlier"))
            self.assertIn("Routing", fields)

    def test_review_return_clears_pins_before_correcting_the_work(self):
        self.prepare("docs")
        self.owner.votes["review-1-1"] = 3
        self.submitted()
        self.notify()
        self.submitted("work-1-2")
        self.assertNotIn("commit", self.task())
        self.assertNotIn(HEAD, self.owner.requests["work-1-2"]["text"])
        self.notify(status="stale")
        self.notify(f"{HEAD} {'c'*40}", key="work-1-2")
        self.app.state("done")
        self.assertIn(f"{BASE}..{HEAD}", self.owner.requests["review-1-1"]["text"])
        self.assertIn(f"{HEAD}..{'c'*40}", self.owner.requests["review-1-2"]["text"])

    def test_member_wait_accepts_only_the_resumed_work_identity(self):
        self.prepare("docs")
        self.click("open", "1")
        self.click("defer", "external QA")
        self.owner.votes[WORK] = 6
        self.app.state("parked")
        self.notify(status="stale")
        self.click("unpark")
        resumed = WORK + "-resume"
        self.submitted(resumed)
        self.notify(status="stale")
        self.notify(key=resumed)
        self.app.state("done")
        self.assertEqual(self.task()["commit"]["work"], resumed)
        self.assertIn(f"{BASE}..{HEAD}", self.owner.requests["review-1-1"]["text"])

    def test_review_wait_and_resume_keep_the_same_range(self):
        self.prepare("docs")
        self.submitted()
        self.click("pause")
        self.notify()
        self.app.state("paused")
        self.click("open", "1")
        self.click("defer", "external " + "X" * 60, status="refused")
        self.click("defer", "external QA")
        self.click("home")
        self.click("resume")
        self.owner.votes["review-1-1"] = 6
        self.app.state("parked")
        self.click("open", "1")
        self.click("unpark")
        self.app.state("done")
        for key in ("review-1-1", "review-1-1-resume"):
            self.assertIn(f"{BASE}..{HEAD}", self.owner.requests[key]["text"])

    def test_standby_replacement_uses_only_the_actual_author_session(self):
        self.click("add", "Fix parser")
        self.click("open", "1")
        self.click("settings")
        self.click("routing")
        self.click("standby", "3")
        self.click("home")
        self.click("approve")
        self.owner.reject["start-2"] = "stale"
        self.submitted()
        self.assertEqual(self.owner.requests[WORK]["session"], self.owner.handles[2])
        self.assertNotIn("commit", self.task())
        self.notify()
        self.app.state("done")
        self.assertIn(f"{BASE}..{HEAD}", self.owner.requests["review-1-1"]["text"])


if __name__ == "__main__":
    unittest.main()
