"""Private source operators, synthetic native summaries and offline review."""

from contextlib import closing, redirect_stderr, redirect_stdout
from copy import deepcopy
import io
import json
import os
import sqlite3
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import test_attention
import test_control
import usage

control = usage.control
PRIVATE = "private_title_or_account_7218"


def demo():
    """Synthetic redacted snapshot for checking the phone and desktop layouts."""
    return dict(format=usage.FORMAT, captured=1798808000, remaining=47,
                attention=dict(draft=2, question=1),
                members=[
                    dict(activity="idle", attached=True, coverage="complete",
                         counts=dict(input=125003, output=13360, cache_read=86117, total=138363)),
                    dict(activity="busy", attached=False, coverage="complete",
                         counts=dict(input=70423, output=15824, total=86247, requests=28)),
                    dict(activity="approval", attached=False, coverage="partial", counts=dict(total=4150)),
                    dict(activity="unstarted", attached=False, coverage="none", counts={}),
                ])


class Snapshot(unittest.TestCase):
    def test_numeric_contract_and_attention_labels(self):
        self.assertEqual(set(usage.QUEUE), usage.attention.ACTIONS.keys() - {"inactive", "unavailable"})
        self.assertEqual(usage.activity(dict(activity="idle", coordination_wait=dict(count=2))), "waiting")
        self.assertEqual(usage.activity(dict(activity="busy", coordination_wait=dict(count=2))), "busy")
        self.assertEqual(usage.activity(dict(activity="background")), "background")
        self.assertEqual(usage.activity(dict(activity="busy", phase=PRIVATE)), "busy")
        self.assertEqual(usage.activity(dict(phase="approval", process_state="exited")), "stopped")
        self.assertEqual(usage.activity(dict(activity=PRIVATE)), "unknown")
        source = demo()
        rendered = usage.render(source).decode()
        self.assertIn("224,610", rendered)
        self.assertIn("2 of 4 slots counted", rendered)
        self.assertIn("4,150", rendered)
        self.assertIn("Session alerts<b>1", rendered)
        self.assertNotIn("<script", rendered.lower())
        self.assertNotIn("http", rendered.replace("http-equiv", ""))
        self.assertIn("default-src 'none'", rendered)
        self.assertIn("width=device-width", rendered)
        self.assertIn("@media(max-width:700px)", rendered)
        for key, value in (("coverage", PRIVATE), ("activity", "<script>"), ("attached", 1), ("extra", PRIVATE),
                           ("counts", {"unknown": 2}), ("counts", {"total": True}), ("counts", {"total": -1}),
                           ("counts", {"total": 2**53}), ("counts", {"total": 3.14})):
            report = deepcopy(source)
            report["members"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(usage.attention.Invalid):
                usage.render(report)

    def test_never_fabricate_complete_totals(self):
        origin = dict(session_id="s", run_id="r", conversation_id="c", name="codex/worker")
        summary = dict(origin, schema=1, tracked=True, agent="codex", activity="idle")
        counters = dict(status="ok", scope="conversation", partial=False, totals={"total": 0})
        for changes, expected in (
                ({}, "complete"), (dict(partial=True), "partial"), (dict(partial=0), "partial"),
                (dict(totals={"input": 10, "output": 20}), "missing"),
                (dict(totals={"total": True}), "partial"), (dict(scope="project"), "none"),
                (dict(status="unavailable"), "none"), (dict(totals={"total": -1}), "partial")):
            row = dict(counts={}, coverage="none")
            usage.project(dict(summary, session_usage=dict(counters, **changes)), dict(agent="codex"), origin, row)
            self.assertEqual(row["coverage"], expected, changes)
            self.assertEqual(row["counts"].get("total"), 0 if expected == "complete" or "partial" in changes else None)
        for field in ("account", "model", "effort"):
            row = {}
            usage.project(summary, {"agent": "codex", field: PRIVATE}, origin, row)
            self.assertEqual(row, {})


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Operator(unittest.TestCase):
    def setUp(self):
        self.app = test_control.Control()
        self.addCleanup(self.app.doCleanups)
        self.app.setUp()
        self.root, self.journal = self.app.operator, self.app.operator / "operator.db"
        self.snapshot = self.app.root / "private.json"
        self.output = self.app.root / "report.html"
        self.calls = []
        self.overrides = {}

    def install(self):
        info = self.app.install()
        self.generation = info["generation"]

    def setup_plan(self):
        self.install()
        fixture = test_attention.Queue()
        self.addCleanup(fixture.doCleanups)
        self.team = fixture.setup_team(self.app)

    def start(self):
        self.setup_plan()
        self.team.click("add", PRIVATE)
        self.team.click("approve")
        self.team.state("done")
        team = json.loads(self.team.sql("SELECT data FROM team")[0][0])
        self.assertEqual(set(team["sessions"]), {"2", "4"})
        with closing(sqlite3.connect(self.journal)) as db, db:
            for i, handle in team["sessions"].items():
                origin = self.app.origins[f"codex/fixture/member{i}"]
                db.execute("""INSERT INTO effects(op,request,target,slot,handle,state,name,origin,generation,
                              program_digest) SELECT 'start',?,?,0,?,'confirmed',?,?,generation,digest
                              FROM installation""", (test_control.ident(), team["targets"][int(i)-1],
                                                     handle, origin["name"], control.encode(origin)))

    def summary(self, argv, stdin):
        self.calls.append(argv)
        self.assertIsNone(stdin)
        self.assertEqual(argv, [self.app.scope["cli"], "--expect-machine", self.app.machine,
                                "inspect", argv[-2], "--summary"])
        origin = self.app.origins[argv[-2]]
        second = argv[-2].endswith("2")
        totals = dict(total=1170 if second else 800, input=913, output=257, cache_read=400, reasoning=150,
                      private=PRIVATE)
        session_usage = dict(status="ok", partial=not second, scope="conversation", totals=totals,
                             last_trigger=PRIVATE)
        result = dict(origin, schema=1, tracked=True, agent="codex", activity="busy", account_id=PRIVATE,
                      phase="input" if second else "working", session_usage=session_usage, extra=PRIVATE)
        result.update(self.overrides)
        return control.encode(result)

    def collect(self, transport=None):
        with patch.object(control.session_host.Host, "_run", side_effect=transport or self.summary):
            return usage.collect(self.root, self.generation)

    def phone(self, transport=None):
        with patch.object(control.session_host.Host, "_run", side_effect=transport or self.summary):
            return usage.phone_snapshot(self.root, self.generation)

    def test_phone_plan_is_a_private_reading_with_no_live_controls(self):
        self.start()
        before = {path: path.read_bytes() for path in (self.journal, self.team.path)}
        with patch.object(control.session_host.Host, "__init__", side_effect=AssertionError):
            summary, html = self.phone()
        self.assertEqual(len(self.calls), 2)
        self.assertEqual(before, {path: path.read_bytes() for path in before})
        self.assertIn("1 of 1 task accepted", summary)
        self.assertIn("Usage totals for 1 of 4 slots", summary)
        self.assertIn("1 session alert", summary)
        self.assertTrue(html.startswith("<!doctype html>") and html.endswith("</html>"))
        for expected in ("1,170", "Plan and pipelines", "Phase 1 / Standard / Released",
                         "Task #1", "attempt 1 / author slot 2", "Work → Review", "default-src 'none'"):
            self.assertIn(expected, html)
        for private in (PRIVATE, str(self.root), self.generation, self.app.machine, *self.app.secrets,
                        *self.app.origins, *self.team.owner.targets, *self.team.owner.handles,
                        *[v for origin in self.app.origins.values() for v in origin.values()],
                        "<script", "<form", "href=", "src="):
            self.assertNotIn(private, summary + html)
        self.assertFalse(self.output.exists() or self.snapshot.exists())
        self.assertNotIn("Plan and pipelines", usage.render(self.collect()).decode())

    def test_phone_free_queue_attempts_and_close_after_build(self):
        self.setup_plan()
        click = self.team.click
        click("phases")
        click("mode")
        click("home")
        click("add", PRIVATE)
        self.assertIn("Phase 1 / Free / Draft", self.phone()[1])
        self.team.owner.votes["review-1-1"] = 0
        click("approve")
        self.team.state("open")
        summary, html = self.phone()
        self.assertIn("1 return", summary)
        self.assertIn("attempt 2", html)
        self.assertIn("Free / Open / queue empty", html)
        click("workflow")
        click("builds")
        click("build-close")
        ticket = self.team.state("build")["ticket"]
        summary, html = self.phone()
        self.assertIn("Close pending after build #2", html)
        self.assertIn("Waiting / Build", html)
        self.assertNotIn(ticket, summary + html)
        self.assertNotIn(PRIVATE, summary + html)

    def test_phone_warns_if_plan_unavailable_but_rejects_a_changed_generation(self):
        self.install()
        for value in self.phone():
            self.assertIn("Plan overview unavailable", value)
        for generation in (None, test_control.ident()):
            with self.assertRaises(usage.attention.Invalid):
                usage.phone_snapshot(self.root, generation)
        self.assertFalse(self.calls)

    def test_phone_bounds_the_plan_and_never_uses_custom_names(self):
        self.setup_plan()
        self.team.click("add", PRIVATE)
        with closing(sqlite3.connect(self.team.path)) as db:
            data = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
            data["phases"][0]["name"] = PRIVATE
            data["roles"][1] = PRIVATE
            data["catalog"][PRIVATE] = ["verify", "review", "test", "lead", "command"]
            task = dict(json.loads(db.execute("SELECT data FROM task").fetchone()[0]), pipeline=PRIVATE)
            with db:
                db.execute("UPDATE team SET data=?", (json.dumps(data),))
                db.executemany("INSERT OR REPLACE INTO task VALUES(?, ?)",
                               ((i, json.dumps(dict(task, n=i))) for i in range(1, 65)))
            summary, html = self.phone()
            self.assertIn("0 of 64", summary)
            self.assertEqual(html.count("<strong>Task #"), 64)
            self.assertIn("Work → Self-check → Review → Test → Lead → Command", html)
            self.assertNotIn(PRIVATE, summary + html)
            with db:
                db.execute("INSERT INTO task VALUES(65, ?)", (json.dumps(dict(task, n=65)),))
            with self.assertRaises(usage.attention.Invalid):
                self.phone()

    def test_phone_does_not_render_unknown_stages_or_mixed_revisions(self):
        self.start()
        with closing(sqlite3.connect(self.team.path)) as db, db:
            data = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
            data["catalog"]["docs"] = ["<script>" + PRIVATE]
            db.execute("UPDATE team SET data=?", (json.dumps(data),))
        summary, html = self.phone()
        self.assertIn("Plan overview unavailable", summary)
        self.assertIn("Plan overview unavailable", html)
        self.assertIn("1,170", html)
        self.assertNotIn(PRIVATE, summary + html)
        self.assertNotIn("Task #1", html)

        def change(argv, stdin):
            with closing(sqlite3.connect(self.team.path)) as db, db:
                data["revision"] += 1
                db.execute("UPDATE team SET data=?", (json.dumps(data),))
            return self.summary(argv, stdin)

        with self.assertRaises(usage.attention.Invalid):
            self.phone(change)

    def cli(self, *args, fail=False):
        stdout, stderr = io.StringIO(), io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            code = usage.main(list(map(str, (*args, "--snapshot", self.snapshot))))
        line, other = (stderr, stdout) if fail else (stdout, stderr)
        self.assertEqual((code, other.getvalue()), (2 if fail else 0, ""), line.getvalue())
        self.assertNotIn(PRIVATE, line.getvalue())
        return json.loads(line.getvalue())

    def test_private_collection_and_exact_offline_export(self):
        self.start()
        before = [f.read_bytes() for f in (self.journal, self.team.path)]
        with patch.object(control.session_host.Host, "_run", side_effect=self.summary), \
                patch.object(control.session_host.Host, "__init__", side_effect=AssertionError):
            review = self.cli("review", "--operator", self.root, "--generation", self.generation)
        self.assertEqual(before, [f.read_bytes() for f in (self.journal, self.team.path)])
        self.assertEqual([cmd[-2] for cmd in self.calls], ["codex/fixture/member2", "codex/fixture/member4"])
        self.assertEqual(self.snapshot.stat().st_mode & 0o777, 0o600)
        slots = review["report"]["members"]
        self.assertEqual([m["activity"] for m in slots], ["unstarted", "input", "unstarted", "busy"])
        self.assertEqual([m["coverage"] for m in slots], ["none", "complete", "none", "partial"])
        self.assertEqual(slots[1]["counts"]["total"], 1170)
        self.assertNotIn("requests", slots[1]["counts"])
        args = ["export", "--expect", review["reportSha256"], "--output", self.output]
        with patch.object(subprocess, "Popen", side_effect=AssertionError):
            self.assertEqual(self.cli(*args)["status"], "exported")
            self.cli(*args, fail=True)
        self.assertEqual(self.output.stat().st_mode & 0o777, 0o600)
        self.assertEqual(control.digest(self.output.read_bytes()), review["reportSha256"])
        text = self.output.read_text() + self.snapshot.read_text() + json.dumps(review)
        for private in (PRIVATE, str(self.root), self.generation, self.app.machine, *self.app.secrets,
                        *self.app.origins, *self.team.owner.targets, *self.team.owner.handles,
                        *[v for origin in self.app.origins.values() for v in origin.values()]):
            self.assertNotIn(private, text)

    def test_only_confirmed_pinned_starts(self):
        self.start()
        with closing(sqlite3.connect(self.journal)) as db, db:
            db.execute("UPDATE effects SET handle='other' WHERE name LIKE '%2'")
            db.execute("UPDATE effects SET state='unknown' WHERE name LIKE '%4'")
        report = self.collect()
        self.assertFalse(self.calls)
        self.assertEqual(report["attention"], {"delivery": 1})
        self.assertEqual([m["activity"] for m in report["members"]],
                         ["unstarted", "unverified", "unstarted", "pending"])

    def test_missing_or_different_native_identity_and_timeout_are_not_totals(self):
        self.start()
        for field, value in (("session_id", None), ("conversation_id", "other"), ("run_id", "different"),
                             ("agent", "claude"), ("name", PRIVATE), ("tracked", 1), ("schema", True)):
            self.overrides = {field: value}
            report = self.collect()
            self.assertTrue(all(not row["counts"] for row in report["members"]))
            self.assertEqual(report["members"][1]["activity"], "unverified")
        report = self.collect(subprocess.TimeoutExpired(PRIVATE, 3))
        self.assertEqual(report["members"][1]["activity"], "unavailable")
        self.assertNotIn(PRIVATE, str(report))

    def test_duplicate_native_conversation_is_suppressed(self):
        first, second = [self.app.origins[f"codex/fixture/member{n}"] for n in (2, 4)]
        second["conversation_id"] = first["conversation_id"]
        self.app.config.write_text(json.dumps(self.app.scope))
        self.start()
        report = self.collect()
        self.assertEqual([m["coverage"] for m in report["members"]], ["none", "shared", "none", "shared"])
        self.assertTrue(all(not m["counts"] for m in report["members"]))

    def test_inactive_changed_and_mid_collection_revocation(self):
        self.start()
        self.cli("review", "--operator", self.root, "--generation", test_control.ident(), fail=True)
        self.assertFalse(self.snapshot.exists())

        def revoke(argv, stdin):
            with closing(sqlite3.connect(self.journal)) as db, db:
                db.execute("UPDATE installation SET state='revoked'")
            return self.summary(argv, stdin)

        with self.assertRaises(usage.attention.Invalid):
            self.collect(revoke)
        self.assertEqual(len(self.calls), 1)
        with self.assertRaises(usage.attention.Invalid):
            self.collect()
        self.assertEqual(len(self.calls), 1)

    def test_changed_operator_route_cannot_select_an_inspection(self):
        self.start()
        with closing(sqlite3.connect(self.journal)) as db, db:
            db.execute("UPDATE owners SET alias='different'")
        with self.assertRaises(usage.attention.Invalid):
            self.collect()
        self.assertFalse(self.calls)

    def test_immutable_review_is_reproducible_in_isolated_cli_and_stale_export_refused(self):
        self.install()
        cmd = [sys.executable, "-IB", usage.__file__]
        review = json.loads(subprocess.check_output([*cmd, "review", "--operator", self.root,
                                                      "--snapshot", self.snapshot], cwd=self.app.root, timeout=10))
        self.assertTrue(all(row["activity"] == "unstarted" for row in review["report"]["members"]))
        args = ["export", "--output", self.output, "--expect", review["reportSha256"]]
        changed = dict(review["report"], remaining=1)
        self.snapshot.write_bytes(control.encode(changed))
        self.cli(*args, fail=True)
        self.snapshot.write_bytes(control.encode(dict(changed, hidden=PRIVATE)))
        self.cli(*args, fail=True)
        self.assertFalse(self.output.exists())
        self.snapshot.write_bytes(control.encode(review["report"]))
        subprocess.check_output([*cmd, *args, "--snapshot", self.snapshot], cwd=self.app.root, timeout=10)
        self.assertEqual(control.digest(self.output.read_bytes()), review["reportSha256"])
        self.output.unlink()
        self.snapshot.chmod(0o644)
        self.cli(*args, fail=True)
        self.assertFalse(self.output.exists())

    @unittest.skipUnless(os.environ.get("ZERUS_TEST_BWRAP") == "1", "requires Linux Bubblewrap")
    def test_real_sandbox_guest_and_operator_receipts_with_scripted_owner(self):
        self.install()
        self.app.click("add", PRIVATE)
        self.app.click("approve")
        with patch.object(time, "sleep"):
            self.app.cli("run", "--steps", "12")
        report = self.collect()
        self.assertEqual([row["coverage"] for row in report["members"]], ["none", "complete", "none", "partial"])
        self.assertEqual(len(self.calls), 2)


if __name__ == "__main__":
    unittest.main()
