"""Rehearse a cutover with SQLite backups, synthetic work and fresh session identities."""

from contextlib import closing
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import configure
import continuity
import import_fork
import resume
import test_whitewh
import whitewh

TEAM = "sample"

# Table and index definitions for the relevant projections from WhiteWh/zerus
# cefaef467a2131980cadfed8ef52fb7985e4953a src/state/teams/{store.rs:566,
# store/rows.rs:57,working.rs:24}. Data only, no migration code or triggers.
DDL = """
CREATE TABLE IF NOT EXISTS teams(id TEXT PRIMARY KEY,revision INTEGER NOT NULL,status TEXT NOT NULL,
    updated REAL NOT NULL,payload TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS teams_updated ON teams(status,updated);
CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT,team TEXT NOT NULL,at REAL NOT NULL,
    kind TEXT NOT NULL,payload TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS events_team ON events(team,seq);
CREATE INDEX IF NOT EXISTS events_team_kind_at ON events(team,kind,at);
CREATE TABLE IF NOT EXISTS team_task_archive(team TEXT NOT NULL,task INTEGER NOT NULL,
    phase INTEGER NOT NULL,status TEXT NOT NULL,stub TEXT NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(team,task));
CREATE INDEX IF NOT EXISTS team_task_archive_phase ON team_task_archive(team,phase,task);
CREATE TABLE IF NOT EXISTS team_phase_archive(team TEXT NOT NULL,phase INTEGER NOT NULL,header TEXT NOT NULL,
    payload TEXT NOT NULL,PRIMARY KEY(team,phase));
CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY,digest TEXT NOT NULL,receipt TEXT NOT NULL,at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS working_pulses(id TEXT PRIMARY KEY,team TEXT NOT NULL,member TEXT NOT NULL,
    task INTEGER NOT NULL,done TEXT NOT NULL,next TEXT NOT NULL,blocked TEXT NOT NULL,at REAL NOT NULL,
    source TEXT NOT NULL,expires REAL);
CREATE INDEX IF NOT EXISTS working_pulses_member ON working_pulses(team,member,task,at);
CREATE INDEX IF NOT EXISTS working_pulses_team_at ON working_pulses(team,at);
CREATE TABLE IF NOT EXISTS working_messages(
    id TEXT PRIMARY KEY, request_id TEXT NOT NULL UNIQUE, team TEXT NOT NULL, by TEXT NOT NULL,
    to_member TEXT NOT NULL, kind TEXT NOT NULL, urgency TEXT NOT NULL, text TEXT NOT NULL, digest TEXT NOT NULL,
    at REAL NOT NULL, state TEXT NOT NULL, rung_at REAL, rings INTEGER NOT NULL DEFAULT 0,
    safe_point TEXT NOT NULL DEFAULT '', injected_at REAL, read_at REAL, read_via TEXT NOT NULL DEFAULT '',
    read_request TEXT NOT NULL DEFAULT '', expires REAL NOT NULL);
CREATE INDEX IF NOT EXISTS working_messages_to ON working_messages(team,to_member,state,at);
CREATE INDEX IF NOT EXISTS working_messages_expires ON working_messages(expires);
CREATE TABLE IF NOT EXISTS working_jobs(team TEXT NOT NULL, member TEXT NOT NULL, key TEXT NOT NULL,
    kind TEXT NOT NULL, what TEXT NOT NULL, command TEXT NOT NULL, started_at REAL NOT NULL, ended_at REAL,
    PRIMARY KEY(team, member, key));
CREATE INDEX IF NOT EXISTS working_jobs_team ON working_jobs(team, ended_at, started_at);
ALTER TABLE teams ADD COLUMN members TEXT;
ALTER TABLE teams ADD COLUMN members_rev INTEGER;
ALTER TABLE teams ADD COLUMN layout INTEGER;
ALTER TABLE teams ADD COLUMN head_rev INTEGER;
CREATE TABLE IF NOT EXISTS team_tasks(team TEXT NOT NULL,task INTEGER NOT NULL,ord INTEGER NOT NULL,
    rev INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(team,task));
CREATE INDEX IF NOT EXISTS team_tasks_rev ON team_tasks(team,rev);
CREATE TABLE IF NOT EXISTS team_attempts(team TEXT NOT NULL,task INTEGER NOT NULL,ord INTEGER NOT NULL,attempt TEXT NOT NULL,
    rev INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(team,task,ord));
CREATE INDEX IF NOT EXISTS team_attempts_rev ON team_attempts(team,rev);
CREATE TABLE IF NOT EXISTS team_lead_changes(team TEXT NOT NULL,id TEXT NOT NULL,rev INTEGER NOT NULL,payload TEXT NOT NULL,
    PRIMARY KEY(team,id));
"""


def backups(folder, *, single=False, layout=3, mutate=None):
    """Produce two independent closed copies of one paused team without running the fork."""
    early, late = folder / "first.db", folder / "second.db"
    members = [dict(id=name, role=role, state="active", account="private-account",
                    session=dict(name="private-session", run_id="private-run", conversation_id="private-chat"),
                    permissions="private-permission", team_paused=True)
               for name, role in (("ed", "author"), ("pat", "author"), ("lee", "reviewer"))]
    accepted = dict(id=90, phase=1, title="Agree on sample fruit", status="accepted", assignee="ed",
                    attempts=[dict(n=1, id="a90", state="reported", member="ed", delivered_at=1,
                                   report=dict(at=2, text="private-report"))])
    work = dict(id=41, phase=1, title="Outline a count", status="in_progress", assignee="ed", pinned=True,
                output=[] if single else ["examples/fruit.txt"],
                deps=[dict(task=90)], origin=90, role="author", description="private-description",
                attempts=[dict(n=1, id="a41", state="delivered", member="ed", delivered_at=3,
                               started_at=4, workspace={"folder": "private-folder"})])
    review = dict(id=17, phase=1, status="in_review", title="Check spelling", assignee="pat",
                  attempts=[dict(n=1, id="a17", member="pat", state="reported", delivered_at=3,
                                 report=dict(text="private-review", at=4))],
                  pipeline_run=dict(id="p17", runs=[dict(id="s17", stage=0, kind="review", round=1, attempt=1,
                                                        state="delivered", member="lee", delivered_at=5)]))
    pending = dict(id=7, phase=1, title="Name the two checks", status="pending", assignee="pat",
                   deps=[dict(task=41), dict(task=17, kind="soft")])
    final = dict(id=18, phase=5, title="Inspect results", status="draft", deps=[dict(task=7)])
    tasks = [work, accepted] if single else [pending, review, work, final, accepted]
    phases = [] if single else [dict(n=5, title="Wrap up", state="draft", order=2, tasks=[18], barrier=False)]
    head = dict(id=TEAM, name="Fruit", status="paused", pause_settled=True, revision=12, updated=6,
                phases=phases, members=members, tasks=tasks, intakes=[dict(hash="private-approval")])
    if mutate:
        mutate(head)
    with closing(sqlite3.connect(":memory:")) as db:
        with db:
            db.executescript(DDL)
            db.execute("INSERT INTO events(team,at,kind,payload) VALUES(?,6,'pause_settled','{}')", (TEAM,))
            db.execute("INSERT INTO working_jobs VALUES(?,'ed','job','shell','private','private',2,3)", (TEAM,))
            db.execute("INSERT INTO working_messages(id,request_id,team,by,to_member,kind,urgency,text,digest,at,"
                       "state,read_at,expires) VALUES('m','a41',?,'Zerus','ed','hand_out','normal','private-wire',"
                       "'message-digest',3,'read',4,90)", (TEAM,))
            db.execute("INSERT INTO operations VALUES('op','digest','private-receipt',2)")
            if layout != 1:
                for i, task in enumerate(head["tasks"]):
                    for j, attempt in enumerate(task.pop("attempts", [])):
                        db.execute("INSERT INTO team_attempts VALUES(?,?,?,?,11,?)",
                                   (TEAM, task["id"], j, attempt["id"], json.dumps(attempt)))
                    db.execute("INSERT INTO team_tasks VALUES(?,?,?,11,?)", (TEAM, task["id"], i, json.dumps(task)))
                head.update(tasks=import_fork.SENTINEL.format(layout), revision=0, updated=0.)
            db.execute("INSERT INTO teams VALUES(?,12,?,6,?,?,12,?,12)",
                       (TEAM, head["status"], json.dumps(head), json.dumps(head["members"]), layout))
        for path in (early, late):
            with closing(sqlite3.connect(path)) as copy:
                db.backup(copy)
    return early, late, TEAM


def decide(sheet):
    """Synthetic owner decisions. Real teams need independent evidence and a new review."""
    sheet.update(sourceFrozen=True, goal="Check the length of the word pear")
    if len(sheet["members"]) == 3:
        sheet["members"].insert(2, "Spare")
    if sheet["strengthenSoftDependencies"] is False:
        sheet["strengthenSoftDependencies"] = True
    sheet["verifiedInputs"][0]["evidence"] = "Read the accepted example and verified the input pear"
    for row in sheet["tasks"]:
        row.update(pipeline="docs", decision=row["source"]["required"])
        if row["decision"] == "continue":
            row.update(evidence="Verified the old turn ended and only the outline exists",
                       text="Count the letters in pear", criteria="The answer is four",
                       details="Read only. No tools or file changes. Give the answer in words.")
        elif row["decision"] == "verify":
            row.update(evidence="Read the prior report and confirmed the spelling is ready for inspection",
                       text="Verify that pear is spelled correctly", details="Inspect only. Do not edit.")
    return sheet


def demo(folder):
    """Prepare a four-slot, single-remaining-task fixture for the operator exercise."""
    for name in ("first.db", "second.db", "decisions.json"):
        if os.path.lexists(folder / name):
            raise FileExistsError(name)
    pair = backups(folder, single=True)
    sheet = decide(resume.template(*resume.capture(*pair)))
    with os.fdopen(os.open(folder / "decisions.json", os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as file:
        file.write(continuity.encode(sheet))
    return pair


class Resume(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.pair = backups(self.root)
        self.output = self.root / "continued.py"
        self.decisions = self.root / "choices.json"
        self.decisions.touch(mode=0o600)

    def prepare(self):
        capture = resume.capture(*self.pair)
        return resume.prepare(capture, decide(resume.template(*capture)))

    def test_short_answer_permission_is_opt_in_and_changes_the_pin(self):
        capture = resume.capture(*self.pair)
        choices = decide(resume.template(*capture))
        normal, base = resume.prepare(capture, choices)
        enabled, variant = resume.prepare(capture, choices, findings=True)
        self.assertNotIn("resultTextBytes", normal)
        self.assertEqual(enabled["resultTextBytes"], 384)
        self.assertNotEqual(normal["sha256"], enabled["sha256"])
        self.assertEqual(normal["history"], enabled["history"])
        self.assertTrue(configure.recognized(base) and configure.recognized(variant))

    def test_pinned_partial_work_reopens_once_then_runs_new_attempts_only(self):
        for layout in (1, 2, 3):
            with self.subTest(layout=layout):
                self.pair = backups(self.root, layout=layout)
                before = [p.read_bytes() for p in self.pair[:2]]
                self.assertIn("reconcile_history", continuity.report(*self.pair)["scope"]["blockers"])
                result, program = self.prepare()
                self.assertTrue(configure.recognized(program))
                self.assertFalse(any(b"private-" in data for data in (program, continuity.encode(result))))
                self.assertEqual(before, [p.read_bytes() for p in self.pair[:2]])
                history = result["history"]
                owner = history["continuation"]["owners"][2]
                self.assertEqual((owner["id"], owner["origin"], owner["assignee"]), (41, 90, "ed"))
                self.assertEqual((result["slots"], result["onePass"]["tasks"]), (4, 4))
                self.assertEqual(owner["attempts"][0]["member"], "ed")
                app = test_whitewh.WhiteWh()
                app.setUp()
                self.addCleanup(app.doCleanups)
                with patch.object(whitewh, "TRANSFER", history):
                    for _ in range(2):
                        with whitewh.store(app.path) as db:
                            project = whitewh.Project(db)
                            self.assertEqual([t["prior_id"] for t in project.tasks.values()], [17, 41, 7, 18])
                            self.assertEqual([t["deps"] for t in project.tasks.values()], [[], [], [1, 2], [3]])
                            self.assertEqual([t["owner"] for t in project.tasks.values()], [3, 2, 3, 2])
                            self.assertEqual(whitewh.claims(project.tasks[2]), ["examples/fruit.txt"])
                            self.assertEqual([p["barrier"] for p in project.meta["phases"]], [True, False])
                            self.assertEqual([p["released"] for p in project.meta["phases"]], [False, False])
                            self.assertEqual(project.meta["targets"], [])
                            self.assertFalse(project.meta["sessions"] or project.meta["effects"] or project.pending)
                            for table in ("stage_run", "attempt", "decision"):
                                self.assertIsNone(db.execute(f"SELECT 1 FROM {table} LIMIT 1").fetchone())
                            self.assertIn(3, project.authors_to_exclude(dict(project.tasks[1], owner=2)))
                    app.click("designer")
                    app.click("templates")
                    app.click("prior")
                    app.click("record", "41")
                    page = str(app.view())
                    for word in ("#90", "ed", "a41", "Task #2", "only the outline"):
                        self.assertIn(word, page)
                    self.assertNotIn("copy", app.offers())
                    app.click("home")
                    app.click("open", "2")
                    self.assertIn("Source #41", str(app.view()))
                    app.click("home")
                    self.assertEqual(app.step()["status"], "draft")
                    self.assertFalse(app.owner.requests)
                    app.click("approve")
                    app.until(lambda r: r["completed"] == 3)
                    sent = [r["text"] for r in app.owner.requests.values() if r["op"] == "send"]
                    self.assertEqual(len(sent), 6)
                    self.assertIn("Read only. Verify the prior result", sent[0])
                    self.assertTrue(any("Count the letters in pear" in t for t in sent))
                    self.assertFalse(any("Outline a count" in t or "private-" in t for t in sent))
                    self.assertNotIn("a41", app.owner.requests)
                with self.assertRaisesRegex(ValueError, "snapshot"):
                    app.view()

    def test_definite_pause_and_quiet_working_tier_required(self):
        for sql, reason in [
            ("UPDATE working_jobs SET ended_at=NULL", "outstanding_job"),
            ("UPDATE working_messages SET state='rung'", "unread_message"),
            ("UPDATE working_messages SET read_at=NULL", "unread_message"),
            ("DROP TABLE working_jobs", "missing_working_jobs"),
            ("UPDATE working_messages SET digest='other'", "changed_records"),
            ("INSERT INTO events(team,at,kind,payload) VALUES('sample',7,'stale_report','{\"task\":41}')",
             "stale_report"),
        ]:
            with self.subTest(sql=sql):
                pair = backups(self.root)
                with closing(sqlite3.connect(pair[0])) as db, db:
                    db.execute(sql)
                with self.assertRaisesRegex(ValueError, reason):
                    resume.capture(*pair)

    def test_unknown_effects_never_become_decisions(self):
        for mutate in [
                lambda h: h.update(status="running"),
                lambda h: h.update(pause_settled=False),
                lambda h: h.update(paused={"reason": "replan"}),
                lambda h: h["members"][0].update(team_paused=False),
                lambda h: h["members"][0].update(jobs=[{"command": "private"}]),
                lambda h: h["tasks"][2].update(assignee="pat"),
                lambda h: h["tasks"][2].update(hold={"by": "owner"}),
                lambda h: h["tasks"][2].update(output=["/outside"]),
                lambda h: h["tasks"][2].update(merge={"commit": "abc"}),
                lambda h: h["tasks"][2]["attempts"][0].update(state="unconfirmed"),
                lambda h: h["tasks"][2]["attempts"][0].update(state="delivering"),
                lambda h: h["tasks"][2]["attempts"][0].update(state="parked"),
                lambda h: h["tasks"][2]["attempts"][0].update(delivered_at=None),
                lambda h: h["tasks"][2]["attempts"][0].update(questions=[dict(answer="")]),
                lambda h: h["tasks"][2]["attempts"][0].update(runs=[dict(exit=None)]),
                lambda h: h["tasks"][1]["attempts"][0].update(report=None),
                lambda h: h["tasks"][1]["pipeline_run"]["runs"][0].update(unconfirmed=True),
                lambda h: h["tasks"][1]["pipeline_run"]["runs"][0].update(awaiting_run=True),
                lambda h: h["tasks"][1]["pipeline_run"]["runs"][0].update(kind="land"),
                lambda h: h["tasks"][1]["pipeline_run"]["runs"][0].update(prepare=[dict(result="pending")]),
                lambda h: h["tasks"][4].update(status="cancelled"),
                lambda h: h["tasks"][4].update(status="rejected"),
                lambda h: h["tasks"][2].update(origin=999)]:
            with self.subTest(mutation=mutate), self.assertRaises(ValueError):
                resume.template(*resume.capture(*backups(self.root, mutate=mutate)))

    def test_no_decision_can_drop_a_task_dependency_owner_or_fence(self):
        captured = resume.capture(*self.pair)
        sheet = resume.template(*captured)
        with self.assertRaisesRegex(ValueError, "confirm_source_frozen"):
            resume.prepare(captured, sheet)
        for mutate in [
                lambda d: d["verifiedInputs"].clear(),
                lambda d: d["verifiedInputs"][0].update(evidence=""),
                lambda d: d["tasks"].pop(),
                lambda d: d["tasks"].reverse(),
                lambda d: d["tasks"][0].update(owner=2),
                lambda d: d["tasks"][0].update(decision="continue"),
                lambda d: d["tasks"][1].update(text="Outline a count"),
                lambda d: d["tasks"][1].update(details=""),
                lambda d: d["tasks"][1].update(evidence=""),
                lambda d: d["tasks"][1].update(pipeline="none"),
                lambda d: d["tasks"][2]["source"].update(dependencies=[]),
                lambda d: d.update(strengthenSoftDependencies=False),
                lambda d: d.update(sourceFrozen=1),
                lambda d: d.update(workers={"ed": 3, "pat": 2}),
                lambda d: d.update(grant="unexpected"),
                lambda d: d["pins"]["before"].update(sha256="0" * 64)]:
            candidate = deepcopy(decide(sheet))
            mutate(candidate)
            with self.subTest(mutation=mutate), self.assertRaises(ValueError):
                resume.prepare(captured, candidate)
        result, _ = self.prepare()
        for mutate in [
                lambda d: d["plan"]["phases"][0]["tasks"][2].update(deps=[]),
                lambda d: d["plan"]["phases"][0]["tasks"][1].update(owner=3),
                lambda d: d["owners"][0].update(origin=90),
                lambda d: d["owners"][0].update(grant="unexpected"),
                lambda d: d["decisions"].update(sourceFrozen=False)]:
            candidate = deepcopy(result["history"])
            mutate(candidate["continuation"])
            self.assertFalse(configure.recognized(configure.render(4, candidate)))

    def test_interrupt_before_and_after_atomic_publication(self):
        review, program = self.prepare()
        with patch.object(resume.os, "link", side_effect=InterruptedError), self.assertRaises(InterruptedError):
            resume.publish(self.output, program)
        self.assertFalse(self.output.exists())
        original = resume.os.link

        def lost(*args):
            original(*args)
            raise InterruptedError

        with patch.object(resume.os, "link", side_effect=lost), self.assertRaises(InterruptedError):
            resume.publish(self.output, program)
        self.assertEqual(hashlib.sha256(resume.private(self.output)).hexdigest(), review["sha256"])
        with self.assertRaisesRegex(ValueError, "destination_exists"):
            resume.publish(self.output, program)
        self.assertEqual(resume.private(self.output), program)

    def test_interrupted_initialization_cannot_install_a_second_seed(self):
        review, _ = self.prepare()
        path = self.root / "checkpoint"
        with patch.object(whitewh, "TRANSFER", review["history"]):
            with patch.object(Path, "touch", side_effect=InterruptedError), self.assertRaises(InterruptedError):
                whitewh.view(path, test_whitewh.PAGE)
            self.assertTrue(path.exists())
            with self.assertRaisesRegex(ValueError, "Incomplete"):
                whitewh.view(path, test_whitewh.PAGE)
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(db.execute("SELECT COUNT(*) FROM task").fetchone()[0], 4)
                self.assertEqual(db.execute("SELECT COUNT(*) FROM stage_run").fetchone()[0], 0)

    def test_isolated_cli_pins_sources_and_recovers_exact_published_bytes(self):
        early, late, team = self.pair
        cli = [sys.executable, "-IB", resume.__file__]
        base = ["--before", early, "--after", late, "--team", team]
        sheet = json.loads(subprocess.check_output([*cli, "template", *base]))
        self.decisions.write_text(json.dumps(decide(sheet)))
        base += ["--decisions", self.decisions]
        review = json.loads(subprocess.check_output([*cli, "review", *base]))
        args = [*base, "--output", self.output, "--expect", review["sha256"]]
        for mode in ("write", "verify"):
            answer = json.loads(subprocess.check_output([*cli, mode, *args]))
            self.assertEqual(answer["sha256"], review["sha256"])
        self.assertEqual(self.output.stat().st_mode & 0o777, 0o600)
        self.assertIn(b'"maxTextBytes":"1024"', self.output.read_bytes().splitlines()[0])
        for mode, flags in (("write", args), ("write", base), ("verify", args[:-1] + ["0" * 64])):
            proc = subprocess.run([*cli, mode, *flags], capture_output=True)
            self.assertEqual((proc.returncode, proc.stdout), (2, b""))
        self.output.write_bytes(b"partial")
        self.assertEqual(subprocess.run([*cli, "verify", *args], capture_output=True).returncode, 2)
        with closing(sqlite3.connect(early)) as db, db:
            db.execute("UPDATE operations SET receipt='changed'")
        proc = subprocess.run([*cli, "review", *base], capture_output=True)
        self.assertEqual((proc.returncode, proc.stdout), (2, b""))
        self.assertEqual(json.loads(proc.stderr), {"error": "changed_source"})

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_sandboxed_guest_uses_only_new_starts_and_no_replay_after_restart(self):
        import control
        import test_control
        team = test_control.Control()
        self.addCleanup(team.doCleanups)
        starts, wires = [], []

        def owner(host, argv, stdin):
            if argv[1] == "--expect-machine" and argv[3] == "inspect":
                return control.encode(dict(team.origins[argv[4]], agent="codex", cwd=str(team.folder),
                                           activity="idle"))
            verb = argv[3] if argv[1:3] == ["extension", "provider"] else None
            if verb in ("authorize", "start", "send"):
                data = json.loads(stdin)
                if verb == "authorize":
                    self.assertTrue(all("existing" not in slot for slot in data["slots"]))
                    team.pins = {slot["target"]: origin for slot, origin in
                                 zip(data["slots"], team.origins.values())}
                    return control.encode(dict(owner=team.machine, key=data["key"], grant=team.grant))
                if verb == "start":
                    origin = team.pins[data["target"]]
                    self.assertNotIn(origin["name"], starts)
                    starts.append(origin["name"])
                    origin["launch_id"] = data["request"]
                    return control.encode(dict(status="started", owner=team.machine, request=data["request"],
                                               name=origin["name"], session_id=origin["session_id"],
                                               run_id=origin["run_id"]))
                wires.append(json.loads(data["wire"])["text"])
            return test_control.Control.owner(team, argv, stdin)

        team.owner = owner
        team.setUp()
        pair = demo(team.root)
        choices = json.loads((team.root / "decisions.json").read_text())
        result, program = resume.prepare(resume.capture(*pair), choices)
        path = team.root / "reviewed.py"
        resume.publish(path, program)
        team.scope.update(program=str(path))
        team.config.write_text(json.dumps(team.scope))
        self.assertEqual(team.cli("plan", *team.config_args, fail=True),
                         {"error": "continuation_requires_fresh_sessions"})
        self.assertFalse(team.calls)
        for target in team.scope["targets"]:
            target["slots"][0].pop("existing")
        team.config.write_text(json.dumps(team.scope))
        self.assertEqual(team.install()["status"], "active")
        self.assertEqual(team.cli("run")["status"], "draft")
        self.assertEqual(team.cli("audit")["rows"], [])
        self.assertFalse(starts or wires)
        team.click("approve")
        with patch.object(time, "sleep", return_value=None):
            team.cli("run", "--steps", 2)
            self.assertEqual(team.cli("run", "--steps", 12)["status"], "done")
            self.assertEqual(team.cli("run")["status"], "done")
        self.assertEqual(starts, ["codex/fixture/member2", "codex/fixture/member4"])
        self.assertEqual(len(wires), 2)
        self.assertIn("Count the letters in pear", wires[0])
        self.assertFalse(any("private-" in wire or "Outline a count" in wire for wire in wires))
        self.assertEqual(len(team.cli("audit")["rows"]), result["onePass"]["operations"])


if __name__ == "__main__":
    unittest.main()
