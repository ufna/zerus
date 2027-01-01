"""Disposable source operators, public WhiteWh commands and synthetic owner replies."""

from contextlib import closing
import fcntl
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import unittest
from unittest.mock import patch
import uuid

import attention
import test_control
import test_findings
import test_whitewh
import whitewh


PRIVATE = "private_content_never_print"


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Queue(unittest.TestCase):
    def install(self):
        source = test_control.Control()
        self.addCleanup(source.doCleanups)
        source.setUp()
        source.install()  # Owner CLI calls go only to test_control's scripted transport.
        return source

    def setup_team(self, source):
        team = test_whitewh.WhiteWh()
        self.addCleanup(team.doCleanups)
        team.setUp()
        root = source.operator
        (root / "data").mkdir(mode=0o700, exist_ok=True)
        team.path = root / "data/checkpoint"
        with closing(sqlite3.connect(root / "operator.db")) as db:
            row = db.execute("SELECT targets FROM installation").fetchone()
            team.owner.targets = [key for key, _ in json.loads(row[0])[1]]
        return team

    def setUp(self):
        self.source = self.install()
        self.root = self.source.operator
        self.team = self.setup_team(self.source)
        self.click = self.team.click
        self.inputs = [("alpha", self.root)]

    def kinds(self):
        return {r["kind"]: r for r in attention.report(self.inputs)["rows"]}

    def test_free_build_failure_points_to_the_build_review_instead_of_an_ordinary_retry(self):
        self.click("phases")
        self.click("mode")
        self.click("home")
        self.click("approve")
        self.click("append", "Check calculations")
        self.team.state("open")
        self.click("workflow")
        self.click("builds")
        self.team.owner.votes["work-2-1"] = 2
        self.click("build-close", location=dict(test_whitewh.PAGE, sourceOperator=1))
        self.assertEqual(self.team.state("blocked")["held"], [2])
        rows = self.kinds()
        self.assertNotIn("held", rows)
        self.assertEqual(rows["phase_build"]["task"], 2)

    def two_phases(self):
        self.click("add", PRIVATE)
        self.click("add", "[1] First follow-up")
        self.click("phases")
        self.click("extend", PRIVATE)
        self.click("add", "[1,2] Last task")

    def test_whole_plan_and_individual_drafts_follow_exact_guest_review_without_exposing_details(self):
        self.two_phases()
        files = [self.root / "operator.db", self.team.path]
        before = [f.read_bytes() for f in files]
        with patch.object(attention.control.session_host.Host, "__init__", side_effect=AssertionError), \
                patch.object(subprocess, "Popen", side_effect=AssertionError):
            report = attention.report(self.inputs)
        self.assertEqual([f.read_bytes() for f in files], before)
        self.assertEqual([r["kind"] for r in report["rows"]], ["plan", "draft", "draft"])
        whole, first, last = report["rows"]
        self.assertEqual((whole["phases"], whole["tasks"]), (2, 3))
        self.assertEqual([(r["phase"], r["tasks"], r["mode"]) for r in (first, last)],
                         [(1, 2, "standard"), (2, 1, "standard")])
        pin = whole["draftSha256"]
        self.assertRegex(pin, "^[0-9a-f]{64}$")
        self.assertEqual({r["draftSha256"] for r in report["rows"]}, {pin})
        for private in (PRIVATE, "First follow-up", "Last task", *self.source.secrets, *self.team.owner.targets):
            self.assertNotIn(private, json.dumps(report))

        self.click("review-plan")
        self.assertEqual(self.kinds()["plan"], whole)
        self.click("next")
        self.assertIn("approve-plan", self.team.offers())
        self.assertEqual(self.kinds()["plan"], whole)
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            attention.report(self.inputs, expect=report["queueSha256"])
        self.click("home")
        self.click("phases")
        self.click("select", "1")
        self.click("open", "1")
        self.click("home")
        self.assertEqual(self.kinds()["plan"], whole)
        self.click("approve")
        rows = attention.report(self.inputs)["rows"]
        self.assertEqual([(r["kind"], r["phase"]) for r in rows], [("draft", 2)])
        self.assertNotEqual(rows[0]["draftSha256"], pin)
        self.assertFalse(self.team.owner.requests)

    def test_draft_digest_covers_phase_policies_and_same_revision_edits_in_other_phases(self):
        self.two_phases()
        pins = [self.kinds()["plan"]["draftSha256"]]
        self.click("phases")
        for action in ("balance", "barrier"):
            self.click(action)
            pins.append(self.kinds()["plan"]["draftSha256"])
        before = attention.report(self.inputs)
        with closing(sqlite3.connect(self.team.path)) as db:
            task = json.loads(db.execute("SELECT data FROM task WHERE number=1").fetchone()[0])
            for edit in (dict(criteria=PRIVATE), dict(owner=3), dict(model_routes={
                    "review": {"slots": [4], "digest": "a"*64}})):
                task.update(edit)
                with db:
                    db.execute("UPDATE task SET data=? WHERE number=1", (json.dumps(task),))
                pins.append(attention.draft_sha(db))
            settings = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
            settings["roles"][0] = PRIVATE
            with db:
                db.execute("UPDATE team SET data=?", (json.dumps(settings),))
            pins.append(attention.draft_sha(db))
        self.assertEqual(len(set(pins)), len(pins))
        after = attention.report(self.inputs)
        self.assertEqual(before["teams"], after["teams"])
        self.assertEqual([r["draftSha256"] for r in after["rows"]], [pins[-1]] * 3)
        self.assertNotIn(PRIVATE, json.dumps(after))
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            attention.report(self.inputs, expect=before["queueSha256"])

    def test_free_intake_and_prior_attempts_never_appear_as_initial_standard_plans(self):
        self.click("add", PRIVATE)
        self.click("phases")
        self.click("extend", "Intake")
        self.assertNotIn("plan", self.kinds())
        self.click("phases")
        self.click("mode")
        for size in (0, 1):
            if size:
                self.click("home")
                self.click("add", PRIVATE)
                self.click("phases")
            rows = attention.report(self.inputs)["rows"]
            self.assertEqual([(r["kind"], r["mode"], r["tasks"]) for r in rows],
                             [("draft", "standard", 1), ("draft", "free", size)])
        self.click("mode")
        self.assertIn("plan", self.kinds())
        with closing(sqlite3.connect(self.team.path)) as db, db:
            db.execute("INSERT INTO attempt VALUES(1,1,2,'held',1,2,?)", (PRIVATE,))
        self.assertNotIn("plan", self.kinds())
        self.assertNotIn(PRIVATE, str(self.kinds()))

    def test_plan_projections_bound_tasks_and_suppress_inactive_approvals(self):
        self.two_phases()
        deadline = self.source.cli("status")["expires"]
        with patch.object(attention.time, "time", return_value=deadline):
            self.assertNotIn("plan", self.kinds())
        with closing(sqlite3.connect(self.team.path)) as db:
            task = json.loads(db.execute("SELECT data FROM task WHERE number=3").fetchone()[0])
            with db:
                db.executemany("INSERT INTO task VALUES(?, ?)",
                               ((i, json.dumps(dict(task, n=i))) for i in range(4, 65)))
            self.assertEqual(self.kinds()["plan"]["tasks"], 64)
            with db:
                db.execute("INSERT INTO task VALUES(65, ?)", (json.dumps(dict(task, n=65)),))
            with self.assertRaisesRegex(attention.Invalid, "size_limit"):
                attention.draft_sha(db)
        report = attention.report(self.inputs)
        self.assertEqual((report["teams"][0]["reason"], report["rows"][0]["kind"]), ("size_limit", "unavailable"))

    def test_pinned_checkpoint_preserves_gate_read_without_exporting_objects(self):
        self.click("add", PRIVATE)
        self.team.use(1, "solo")
        self.click("approve")
        self.team.until(lambda r: "work-1-1" in r["pending"])
        base, head = "a" * 40, "b" * 40
        notice = dict(request=test_whitewh.token(), value=f"commit work-1-1 {base} {head}")
        self.assertEqual(whitewh.notify(self.team.path, notice), {"status": "applied"})
        self.team.state("waiting")
        for version in (801, 802):
            if version == 802:
                whitewh.migrate(self.team.path, {"from": 1, "to": 2})
            self.assertEqual(self.team.sql("PRAGMA user_version"), [(version,)])
            before = self.team.path.read_bytes()
            report = attention.report(self.inputs)
            self.assertEqual([(r["kind"], r["task"]) for r in report["rows"]], [("decide", 1)])
            self.assertEqual(self.team.path.read_bytes(), before)
            for value in (base, head, PRIVATE):
                self.assertNotIn(value, json.dumps(report))

    def test_owner_does_not_get_a_retry_action_while_a_delegated_correction_is_in_flight(self):
        self.click("add", PRIVATE)
        self.click("open", "1")
        self.click("settings")
        self.click("rounds", "1 lead")
        self.click("home")
        self.click("approve")
        self.team.owner.votes["review-1-1"] = 3
        self.team.owner.hold.add("consult-0-1")
        self.team.until(lambda _: "consult-0-1" in self.team.owner.requests)
        self.assertNotIn("held", self.kinds())
        self.team.owner.replies["consult-0-1"]["result"] = 0
        self.team.state("blocked")
        self.assertEqual(self.kinds()["held"]["task"], 1)

    def test_idle_read_does_not_create_checkpoint_run_programs_or_change_evidence(self):
        identity = self.source.cli("status")
        before = (self.root / "operator.db").read_bytes()
        with patch.object(attention.control.session_host.Host, "__init__", side_effect=AssertionError), \
                patch.object(subprocess, "Popen", side_effect=AssertionError):
            report = attention.report(self.inputs)
        self.assertEqual(report["total"], 0)
        self.assertEqual(report["teams"][0]["scopeSha256"], identity["scopeSha256"])
        self.assertEqual(report["teams"][0]["generation"], identity["generation"])
        self.assertFalse(self.team.path.exists())
        self.assertEqual((self.root / "operator.db").read_bytes(), before)
        self.click("add", PRIVATE)
        self.assertEqual(self.kinds()["draft"]["phase"], 1)
        self.assertNotIn(PRIVATE, json.dumps(attention.report(self.inputs)))

    def test_two_teams_hold_and_gate_order_with_no_titles_wires_tickets_or_credentials(self):
        self.click("add", PRIVATE)
        self.team.owner.votes["work-1-1"] = 2
        self.click("approve")
        self.team.state("blocked")
        other = self.install()
        team = self.setup_team(other)
        team.click("add", PRIVATE)
        team.use(1, "release")
        team.click("approve")
        ticket = team.state("build")["ticket"]
        self.inputs.append(("beta", other.operator))
        first = attention.report(self.inputs, limit=1)
        second = attention.report(self.inputs, offset=first["nextOffset"], expect=first["queueSha256"])
        self.assertEqual(first["total"], 2)
        self.assertEqual(first["rows"][0]["outcome"], "blocked")
        self.assertEqual(first["rows"][0]["stage"], "work")
        self.assertEqual(second["rows"][0]["kind"], "build")
        self.assertEqual(second["rows"][0]["team"], "beta")
        secret = [PRIVATE, ticket, *other.secrets, *team.owner.handles, *team.owner.targets,
                  str(other.root), str(self.root)]
        for value in secret:
            self.assertNotIn(value, json.dumps([first, second]))
        team.click("pause")
        with self.assertRaisesRegex(attention.Invalid, "changed_queue"):
            attention.report(self.inputs, offset=1, expect=first["queueSha256"])
        self.assertIn("paused", self.kinds())

    def test_manual_gates_and_confirmed_build_before_landing(self):
        for pipeline, gate in (("desktop", "owner"), ("solo", "decide"), ("publish", "land")):
            team = self.setup_team(self.install())
            if gate == "land":
                team.click("designer")
                team.click("catalog")
                team.click("publication", "publish")
                team.click("home")
            team.click("add", PRIVATE)
            team.use(1, pipeline)
            team.click("approve")
            if gate == "land":
                ticket = team.state("build")["ticket"]
                notification = dict(request=test_whitewh.token(), value=ticket + " pass " + "a" * 64)
                self.assertEqual(whitewh.notify(team.path, notification), {"status": "applied"})
            current = team.state("waiting")
            result = attention.report([(gate, team.path.parent.parent)])
            self.assertEqual([r["kind"] for r in result["rows"]], [gate])
            self.assertNotIn(current["ticket"], str(result))

    def test_command_diagnostics_do_not_mask_an_unresolved_view_action(self):
        self.click("designer")
        self.click("catalog")
        self.click("builder")
        self.click("append-gate", "command")
        self.click("save", "check-script")
        self.click("home")
        self.click("add", PRIVATE)
        self.team.use(1, "check-script")
        self.click("approve")
        ticket = self.team.state("waiting")["ticket"]
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            attention.control.session_views.views.create_tickets(db)
            db.execute("INSERT INTO view_tickets(token,activation,status) "
                       "SELECT ?,generation,'unknown' FROM installation", (PRIVATE,))
        rows = self.kinds()
        self.assertIn("page command", rows["command"]["action"])
        self.assertIn("script", rows["command_check"]["action"])
        self.assertNotIn(ticket, str(rows))

    def test_lead_inbox_and_delayed_request_without_question_or_result_text(self):
        self.click("workflow")
        self.click("operations")
        self.click("inbox")
        with patch.object(whitewh, "now", return_value=1000):
            self.click("question", PRIVATE)
        self.assertEqual(self.kinds()["delayed"]["request"], 1)
        self.team.state("draft")
        self.assertEqual(self.kinds()["inbox"]["state"], "answered")
        self.assertNotIn(PRIVATE, str(self.kinds()))
        self.click("ack")
        self.assertNotIn("inbox", self.kinds())

    def test_budget_and_unknown_inputs_take_priority_with_original_receipts_untouched(self):
        self.click("add", PRIVATE)
        self.click("approve")
        self.team.owner.hold.add("work-1-1")
        with patch.object(whitewh, "now", return_value=1000):
            self.team.until(lambda r: "work-1-1" in r["pending"])
        self.assertIn("pending", self.kinds())
        self.team.step()
        self.assertNotIn("pending", self.kinds())
        self.click("workflow")
        self.click("operations")
        self.click("budgets")
        self.click("limit", "2 1")
        self.assertEqual(self.kinds()["budget"]["slot"], 2)
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            db.execute("UPDATE installation SET budget=0")
            db.execute("CREATE TABLE notifications(request TEXT,activation TEXT,status TEXT)")
            db.execute("INSERT INTO notifications SELECT ?,generation,'unknown' FROM installation", (PRIVATE,))
            attention.control.session_views.views.create_tickets(db)
            db.execute("INSERT INTO view_tickets(token,activation,status) "
                       "SELECT ?,generation,'unknown' FROM installation", (PRIVATE,))
            db.execute("INSERT INTO effects(state,wire) VALUES('unknown',?)", (PRIVATE,))
            db.execute("CREATE TABLE whitewh_land(state TEXT,ticket TEXT)")
            db.execute("INSERT INTO whitewh_land VALUES('unknown',?)", (PRIVATE,))
        files = [self.root / "operator.db", self.team.path]
        before = [f.read_bytes() for f in files]
        self.assertEqual(list(self.kinds()), ["command", "notification", "delivery", "git_unknown",
                                               "exhausted", "budget"])
        self.assertNotIn(PRIVATE, str(self.kinds()))
        self.assertEqual([f.read_bytes() for f in files], before)

    def test_parked_external_condition_never_exposes_observer_token(self):
        self.click("add", PRIVATE)
        self.click("approve")
        self.click("open", "1")
        self.click("park", "external " + PRIVATE)
        token = json.loads(self.team.sql("SELECT data FROM task")[0][0])["park"]["token"]
        self.assertEqual(self.kinds()["parked"]["condition"], "external")
        self.assertNotIn(token, str(self.kinds()))
        self.assertNotIn(PRIVATE, str(self.kinds()))

    def test_owner_wait_projects_only_numbers_without_reading_the_question(self):
        guest = test_findings.Findings()
        self.addCleanup(guest.doCleanups)
        guest.setUp()
        guest.release()
        guest.click("open", "1")
        guest.click("defer", "owner")
        guest.answer("work-1-1", 6, PRIVATE)
        guest.app.state("parked")
        self.assertEqual(guest.sql("SELECT result_text FROM stage_run WHERE id='work-1-1'"), [(PRIVATE,)])
        self.assertNotIn(PRIVATE, str(guest.task()))

        def projection():
            rows = []
            with attention.snapshot(guest.app.path) as db:
                def guard(action, table, column, *_):
                    if action == sqlite3.SQLITE_READ and table == "stage_run" and column == "result_text":
                        return sqlite3.SQLITE_DENY
                    return sqlite3.SQLITE_OK

                db.set_authorizer(guard)
                attention.checkpoint(db, {"remaining": 64}, guest.owner.targets, None, whitewh.now(),
                                     lambda kind, **fields: rows.append(dict(kind=kind, **fields)))
            return rows

        for version in (1101, 1102):
            if version == 1102:
                guest.w.migrate(guest.app.path, {"from": 1, "to": 2})
            self.assertEqual(guest.sql("PRAGMA user_version"), [(version,)])
            self.assertEqual(projection(), [dict(kind="question", task=1, phase=1, attempt=1, author=2)])
        guest.click("question")
        self.assertIn(PRIVATE, str(guest.app.view()))
        guest.click("answer", PRIVATE + "_answer")
        self.assertEqual(projection(), [])

    def test_operator_identity_and_checkpoint_directory_binding(self):
        self.click("add", PRIVATE)
        current = str(uuid.uuid4())
        (self.root / "data").rename(self.root / ("data-" + current))
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            db.execute("CREATE TABLE release_state(directory TEXT,candidate_id TEXT)")
            db.execute("INSERT INTO release_state VALUES(?,NULL)", (current,))
        self.assertIn("draft", self.kinds())
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            db.execute("UPDATE release_state SET candidate_id=?", (PRIVATE,))
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "pending_update")
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            db.execute("UPDATE whitewh_control SET scope_sha=?", ("0"*64,))
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "wrong_binding")
        with closing(sqlite3.connect(self.root / "operator.db")) as db, db:
            db.execute("UPDATE installation SET program=?", (b"raise AssertionError()",))
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "unknown_program")

    def test_expiry_is_computed_without_mutating_operator_and_foreign_history_is_unavailable(self):
        self.click("add", PRIVATE)
        deadline = self.source.cli("status")["expires"]
        with patch.object(attention.time, "time", return_value=deadline):
            self.assertEqual(attention.report(self.inputs)["teams"][0]["status"], "expired")
        self.assertEqual(self.source.cli("status")["status"], "active")
        with closing(sqlite3.connect(self.team.path)) as db, db:
            data = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
            data["previous_team"] = "0"*64
            db.execute("UPDATE team SET data=?", (json.dumps(data),))
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "different_history")

    @unittest.skipUnless(os.getenv("ZERUS_TEST_BWRAP") == "1", "Opt in to the isolated worker")
    def test_operator_worker_and_the_queue_agree_on_the_waiting_build(self):
        self.source.click("add", PRIVATE)
        self.source.click("open", "1")
        self.source.click("pipeline", "release")
        self.source.click("home")
        self.source.click("approve")
        with patch.object(attention.control, "wait_cycle"):
            result = self.source.cli("watch", "--seconds", 30)
        self.assertEqual(result["status"], "build")
        row = self.kinds()["build"]
        self.assertEqual((row["task"], row["attempt"]), (result["build_task"], result["build_attempt"]))

    def test_unavailable_team_does_not_hide_another_task(self):
        self.click("add", PRIVATE)
        other = self.install()
        self.inputs.insert(0, ("broken", other.operator))
        fd = os.open(other.operator, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, fd)
        fcntl.flock(fd, fcntl.LOCK_EX)
        locked = attention.report(self.inputs)
        self.assertEqual(locked["teams"][0]["reason"], "busy")
        self.assertEqual([row["kind"] for row in locked["rows"]], ["unavailable", "draft"])
        fcntl.flock(fd, fcntl.LOCK_UN)
        link = other.root / PRIVATE
        link.symlink_to(other.operator, target_is_directory=True)
        self.inputs[0] = ("broken", link)
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "unsafe_storage")
        link.unlink()
        self.assertEqual([row["kind"] for row in attention.report(self.inputs)["rows"]], ["unavailable", "draft"])
        self.assertFalse(link.exists())

    def test_unsupported_schema_and_sqlite_sidecars_are_not_recovered(self):
        self.click("add", PRIVATE)
        journal = self.team.path.with_name("checkpoint-journal")
        journal.write_bytes(b"unfinished")
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "busy")
        self.assertEqual(journal.read_bytes(), b"unfinished")
        journal.unlink()
        with closing(sqlite3.connect(self.team.path)) as db:
            db.execute("PRAGMA user_version=999")
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "unsupported_checkpoint")
        (self.root / "operator.db").chmod(0o644)
        self.assertEqual(attention.report(self.inputs)["teams"][0]["reason"], "unsafe_storage")

    def test_cli_partial_result_and_stale_or_unsafe_arguments(self):
        self.click("add", PRIVATE)
        cli = [sys.executable, "-IB", attention.__file__, "--operator", f"alpha={self.root}"]
        self.assertIn("Phases", subprocess.check_output(cli, text=True, timeout=10))
        bad = self.source.root / PRIVATE
        mixed = subprocess.run([*cli, "--operator", f"broken={bad}", "--json"],
                               capture_output=True, timeout=10)
        self.assertEqual((mixed.returncode, mixed.stderr), (1, b""))
        self.assertEqual(json.loads(mixed.stdout)["total"], 2)
        self.assertNotIn(PRIVATE.encode(), mixed.stdout)
        self.assertFalse(bad.exists())
        for extra in (["--operator", "team=relative"], ["--operator", f"other={self.root}"],
                      ["--offset", "1"], ["--limit", "41"], ["--expect", "0"*64]):
            rejected = subprocess.run([*cli, *extra], capture_output=True, timeout=10)
            self.assertEqual((rejected.returncode, rejected.stdout), (2, b""))


if __name__ == "__main__":
    unittest.main()
