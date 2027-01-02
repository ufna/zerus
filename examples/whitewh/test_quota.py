"""Exercise larger desktop and source grants using the real guest and a scripted owner."""

from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import attention
import branches
import configure
import decisions
import intake
import launch_team as team
import resume
import test_control
import test_launch_team
import test_new_team
from test_plan_approval import plan, task
import test_resume
import test_whitewh as base


def code_plan(count=64):
    return json.dumps(plan([task(i, "code") for i in range(1, count + 1)])).encode()


class Quota(unittest.TestCase):
    def test_manifest_and_guest_agree_for_default_named_and_legacy_programs(self):
        self.assertEqual(configure.render(4, operations=128), configure.BASE.read_bytes())
        stock = configure.render(16, findings=True)
        self.assertNotIn(b'"operationLimit"', stock.splitlines()[0])
        for limit in (129, 384, 1024):
            part = f',"operationLimit":"{limit}"'.encode()
            old = stock.replace(b"SOURCE_LIMIT = None", f"SOURCE_LIMIT = {limit}".encode())
            self.assertTrue(configure.recognized(old))
            self.assertTrue(configure.recognized(old, installed=True))
            team.control.check_budget(dict(limit=limit), old)
            self.assertRaises(ValueError, configure.desktop_variant, old, "large")
            current = configure.render(16, findings=True, operations=limit)
            self.assertEqual(current.replace(part, b"", 1), old)
            with patch.object(configure, "MAX_SIZE", len(old)):
                self.assertTrue(configure.recognized(old))
                self.assertFalse(configure.recognized(current))
            for key in (None, "d"*24):
                program = configure.desktop_variant(current, key) if key else current
                with self.subTest(key=key, limit=limit):
                    header = json.loads(program.partition(b"\n")[0].removeprefix(b"# zerus-provider: "))
                    self.assertEqual(header["operationLimit"], str(limit))
                    self.assertEqual(configure.operation_limit(program), limit)
                    self.assertTrue(configure.recognized(program, desktop_key=key, installed=True))
                    for invalid in (part * 2, b',"operationLimit":"128"', b',"operationLimit":384',
                                    b',"operationLimit":"0384"', b',"operationLimit":"1025"',
                                    b',"operationLimit":"383"'):
                        changed = program.replace(part, invalid, 1)
                        self.assertFalse(configure.recognized(changed, desktop_key=key, installed=True))
                    if key:
                        self.assertFalse(configure.recognized(program.replace(part, b"", 1),
                                                              desktop_key=key, installed=True))

    def test_larger_installed_team_keeps_its_verified_template_after_a_kit_change(self):
        original = configure.BASE.read_bytes()
        program = configure.render(4, findings=True, operations=384)
        named = configure.desktop_variant(program, "docs")
        previous = {"prior": hashlib.sha256(original).hexdigest()}
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "whitewh.py"
            path.write_bytes(original + b"\n# New kit version\n")
            pinned = patch.dict(configure.PREVIOUS_DESKTOP_SHA256, previous, clear=True)
            with patch.object(configure, "BASE", path), pinned:
                for source, key in ((program, None), (named, "docs")):
                    self.assertFalse(configure.recognized(source, desktop_key=key))
                    self.assertTrue(configure.recognized(source, desktop_key=key, installed=True))
                    changed_limit = source.replace(b'"operationLimit":"384"', b'"operationLimit":"385"', 1)
                    for changed in (source + b"# unrecognized\n", changed_limit):
                        self.assertFalse(configure.recognized(changed, desktop_key=key, installed=True))

    def test_cli_reviews_exact_limit_and_team_before_writing_a_large_plan(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "plan.json"
            path.write_bytes(code_plan())
            output = path.with_suffix(".py")
            command = [sys.executable, "-IB", configure.__file__, "--plan", path, "--findings"]
            options = ["--desktop-key", "docs", "--operations"]
            review = json.loads(subprocess.check_output([*command, *options, "260"], timeout=10))
            self.assertEqual((review["onePass"]["operations"], review["onePass"]["limit"],
                              review["operationLimit"]), (260, 260, 260))
            self.assertFalse(review["overBudget"])
            self.assertEqual(review["desktopPackage"], "whitewh.teams-docs")
            pin = review["sha256"]
            write = [*command, "--output", output, "--expect"]
            short = json.loads(subprocess.check_output([*command, *options, "259"], timeout=10))
            self.assertTrue(short["overBudget"])
            for args in ([short["sha256"], *options, "259"], [pin, *options, "261"],
                         [pin, "--operations", "260"], [pin, "--desktop-key", "docs"]):
                self.assertNotEqual(subprocess.run([*write, *args], capture_output=True, timeout=10).returncode, 0)
                self.assertFalse(output.exists())
            written = json.loads(subprocess.check_output([*write, pin, *options, "260"], timeout=10))
            self.assertEqual(written["sha256"], pin)
            self.assertEqual(team.control.digest(output.read_bytes()), pin)
            self.assertTrue(configure.recognized(output.read_bytes(), desktop_key="docs", installed=True))

    def test_one_checkpoint_for_64_code_tasks_and_a_correction(self):
        raw = code_plan()
        default, small = configure.plan_bytes(raw)
        review, program = configure.plan_bytes(raw, operations=1024)
        self.assertEqual(default["onePass"], dict(tasks=64, phases=1, starts=4, sends=256,
                                                  operations=260, limit=128))
        self.assertTrue(default["overBudget"])
        self.assertFalse(review["overBudget"])
        self.assertNotEqual(review["sha256"], default["sha256"])
        app = base.WhiteWh()
        app.setUp()
        self.addCleanup(app.doCleanups)
        provider = test_new_team.NewTeam().provider
        app.owner.votes["review-1-1"] = 0
        with patch.object(base, "w", provider(program)):
            self.assertEqual(app.step()["status"], "draft")
            app.click("approve")
            app.until(lambda report: report["effects"] > 128, limit=500)
            with base.w.store(app.path) as db:
                self.assertEqual(configure.checkpoint_team(db, program)["operation_limit"], 1024)
                self.assertRaises(ValueError, configure.checkpoint_team, db, small)
                self.assertRaises(ValueError, provider(small).team, db)
        with patch.object(base, "w", provider(program)):
            result = app.until(lambda report: report["status"] == "done", limit=600)
        self.assertEqual((result["completed"], result["returns"], result["effects"]), (64, 1, 262))
        self.assertEqual(len(app.owner.requests), 262)
        for n in range(1, 65):
            for stage in ("work", "review", "test", "lead"):
                effect = f"{stage}-{n}-{2 if n == 1 else 1}"
                self.assertEqual(app.owner.requests[effect]["op"], "send")

    def test_ceiling_requires_explicit_matching_scope(self):
        normal = configure.BASE.read_bytes()
        larger = configure.render(4, operations=384)
        self.assertTrue(configure.recognized(larger))
        for value in (1, 32, 128):
            team.control.check_budget(dict(limit=value), normal)
        team.control.check_budget(dict(limit=384, per_hour=128), larger)
        for limit, program in ((129, normal), (128, larger), (385, larger), (True, normal), (1025, larger)):
            self.assertRaises(team.Refused, team.control.check_budget, dict(limit=limit), program)
        self.assertRaises(team.Refused, team.control.check_budget, dict(limit=384, per_hour=385), larger)
        for value in (True, -1, 127, 1025):
            self.assertRaises(ValueError, configure.render, 4, operations=value)
            changed = larger.replace(b"SOURCE_LIMIT = 384", f"SOURCE_LIMIT = {value}".encode())
            self.assertFalse(configure.recognized(changed))
        for key in ("operations", "operationLimit", "operation_limit"):
            document = dict(json.loads(code_plan()), **{key: "1024"})
            self.assertRaises(ValueError, configure.plan_bytes, json.dumps(document).encode())

    def test_no_action_past_a_larger_ceiling_when_rework_is_required(self):
        review, program = configure.plan_bytes(code_plan(32), operations=132)
        self.assertEqual(review["onePass"]["operations"], 132)
        app = base.WhiteWh()
        app.setUp()
        self.addCleanup(app.doCleanups)
        app.owner.votes["review-1-1"] = 0
        with patch.object(base, "w", test_new_team.NewTeam().provider(program)):
            app.click("approve")
            result = app.until(lambda report: report["status"] == "blocked", limit=400)
            self.assertIn("132 operations reserved", result["reason"])
            self.assertEqual(result["effects"], 132)
            self.assertEqual(app.step()["status"], "blocked")
            self.assertEqual(len(app.owner.requests), 132)

    def test_fork_continuation_keeps_original_decisions_and_requires_fresh_scope(self):
        def extra_work(head):
            head["tasks"][:0] = [dict(id=i, phase=1, title=f"Repair item {i}", status="pending", assignee="ed")
                                  for i in range(100, 132)]

        with tempfile.TemporaryDirectory() as root:
            captured = resume.capture(*test_resume.backups(Path(root).resolve(strict=True), mutate=extra_work))
            choices = test_resume.decide(resume.template(*captured))
            for item in choices["tasks"]:
                if item["source"]["task"] >= 100:
                    item["pipeline"] = "code"
            self.assertRaisesRegex(ValueError, "over_budget", resume.prepare, captured, choices)
            review, program = resume.prepare(captured, choices, operations=384)
            self.assertGreater(review["onePass"]["operations"], 128)
            self.assertEqual(review["onePass"]["limit"], 384)
            self.assertEqual(review["operationLimit"], 384)
            self.assertTrue(configure.recognized(program))
            self.assertFalse(configure.recognized(program.replace(b"SOURCE_LIMIT = 384", b"SOURCE_LIMIT = None")))
            old = program.replace(b',"operationLimit":"384"', b"", 1)
            self.assertTrue(configure.recognized(old))
            restored = resume.prepare(captured, choices, operations=384, prior_sha256=team.control.digest(old))[1]
            self.assertEqual(restored, old)

    def test_branch_status_pages_both_journals_and_reports_pending_on_later_pages(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.row_factory = sqlite3.Row
        host = SimpleNamespace(db=db, _status=lambda: "active", _has=lambda _: True)
        db.executescript("""
            CREATE TABLE whitewh_branches(policy BLOB);
            CREATE TABLE whitewh_switch(seq INTEGER PRIMARY KEY, confirmed INTEGER);
            CREATE TABLE whitewh_commits(work TEXT PRIMARY KEY,slot,task,attempt,base,head,applied);
        """)
        db.execute("INSERT INTO whitewh_branches VALUES(?)", (b'{"pinReviews":true}',))
        db.executemany("INSERT INTO whitewh_switch VALUES(?,?)",
                       ((i, 1 if i < 130 else None) for i in range(1, 131)))
        db.executemany("INSERT INTO whitewh_commits(work) VALUES(?)",
                       ((f"work-{i}",) for i in range(1, 260)))
        first = branches.history(host)
        self.assertEqual((first["status"], len(first["switches"]), len(first["commits"])), ("unknown", 128, 128))
        second = branches.history(host, after=first["nextAfter"])
        self.assertEqual([row["seq"] for row in second["switches"]], [129, 130])
        self.assertEqual(second["commits"][0]["work"], "work-129")
        last = branches.history(host, after=second["nextAfter"])
        self.assertEqual([row["work"] for row in last["commits"]], ["work-257", "work-258", "work-259"])
        self.assertEqual(last["switches"], [])
        self.assertNotIn("nextAfter", last)
        self.assertRaises(team.Refused, branches.history, host, after=-1)

    @unittest.skipUnless(sys.platform == "linux", "Linux source operator")
    def test_launcher_reopens_a_larger_pre_manifest_program_with_the_original_digest(self):
        render = configure.render

        def earlier(*args, **kwargs):
            return render(*args, **kwargs).replace(b',"operationLimit":"384"', b"", 1)

        for empty in (False, True):
            with self.subTest(empty=empty):
                case = test_launch_team.LocalTeam()
                case.setUp()
                try:
                    source = case.root / "plan.json"
                    source.write_bytes(code_plan())
                    draft = None if empty else team.preview_plan(source, findings=True)
                    with patch.object(configure, "render", side_effect=earlier):
                        proposal = case.prepare(draft=draft, limit=384)
                    original = (case.home / "team.py").read_bytes()
                    self.assertNotIn(b'"operationLimit"', original.partition(b"\n")[0])
                    self.assertEqual(team.review(case.home), proposal)
                    self.assertEqual((case.home / "team.py").read_bytes(), original)
                    self.assertFalse(case.approvals)
                finally:
                    case.doCleanups()

    @unittest.skipUnless(sys.platform == "linux", "Linux source operator")
    def test_launcher_reviews_and_enrolls_exact_larger_program(self):
        case = test_launch_team.LocalTeam()
        case.setUp()
        self.addCleanup(case.doCleanups)
        source = case.root / "plan.json"
        source.write_bytes(code_plan())
        draft = team.preview_plan(source, findings=True)
        for value in (128, 259):
            self.assertRaisesRegex(team.Refused, "plan_over_budget", case.prepare, draft=draft, limit=value)
        self.assertRaisesRegex(team.Refused, "different_operation_limit", case.prepare,
                               program=configure.BASE, limit=384)
        self.assertEqual(case.calls, [])
        proposal = case.prepare(draft=draft, limit=384)
        self.assertEqual(team.review(case.home), proposal)
        self.assertFalse(case.approvals)
        expected, code = configure.plan_bytes(code_plan(), findings=True, operations=384)
        self.assertEqual((case.home / "team.py").read_bytes(), code)
        self.assertEqual(proposal["draft"]["onePass"], expected["onePass"])
        self.assertEqual(proposal["scope"]["review"]["sha256"], expected["sha256"])
        saved = team.install(case.home, proposal["scopeSha256"])
        self.assertEqual(case.approvals[0]["limit"], 384)
        self.assertEqual(team.verify_active(case.home, saved["generation"]), proposal)
        status = attention.report([("large", case.operator)])
        self.assertEqual(status["teams"][0]["remaining"], 384)

    @unittest.skipUnless(sys.platform == "linux", "Linux source operator")
    def test_empty_team_and_intake_retain_the_selected_four_digit_limit(self):
        case = test_launch_team.LocalTeam()
        case.setUp()
        self.addCleanup(case.doCleanups)
        proposal = case.prepare(limit=1024)
        team.install(case.home, proposal["scopeSha256"])
        self.assertEqual(case.approvals[0]["limit"], 1024)
        guest = test_new_team.NewTeam().provider((case.home / "team.py").read_bytes())
        with closing(team.control.session_host.Host(case.operator, cli="/usr/bin/false")) as host:
            host.state_dir.mkdir(mode=0o700, exist_ok=True)
            app = base.WhiteWh()
            app.path = host.state_dir / "checkpoint"
            with patch.object(base, "w", guest):
                for action in ("phases", "mode", "home", "approve"):
                    app.click(action)
            review = intake.plan(host, "Check the queue", 1, guest.now() + 120)
            self.assertEqual(review["scope"]["ceiling"], 1024)
            notice = dict(request=base.token(), value=intake.payload(review["scope"]))
            self.assertEqual(guest.notify(app.path, notice), {"status": "applied"})

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_scoped_operator_rechecks_grant_during_approval(self):
        case = test_control.Control()
        case.setUp()
        self.addCleanup(case.doCleanups)
        path = case.root / "large.py"
        path.touch(mode=0o600)
        path.write_bytes(configure.plan_bytes(code_plan(), operations=384)[1])
        case.scope.update(program=str(path), limit=384, per_hour=200)
        case.config.write_text(json.dumps(case.scope))
        case.install()
        self.assertEqual(case.cli("run")["status"], "draft")
        operators = [("large", case.operator)]
        report = attention.report(operators)
        self.assertEqual(report["rows"][0]["kind"], "draft")
        proposal = decisions.review(operators, report["queueSha256"], 1, "approve")
        authority = proposal["scope"]["authority"]
        self.assertEqual((authority["limit"], authority["remaining"], authority["perOwnerHour"],
                          authority["onePass"]), (384, 384, 200, 260))
        self.assertEqual(decisions.resolve(operators[0], proposal, proposal["scopeSha256"]), {"status": "applied"})
        self.assertEqual(case.cli("audit")["rows"], [])
        self.assertFalse(case.messages)
