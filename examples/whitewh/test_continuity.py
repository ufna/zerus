"""Disposable source-store fixtures and a fresh, session-free destination checkpoint."""

from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import continuity as c
import import_fork
import whitewh


TEAM = "sample"


def task(number, phase=1, **fields):
    return dict(dict(id=number, title=f"Work {number}", phase=phase, status="pending"), **fields)


def snapshot(path, tasks, *, phases=None, layout=3, revision=9, status="paused", tail=None, **extra):
    if path.exists():
        path.unlink()
    head = dict(id=TEAM, revision=revision, status=status, name="Synthetic team", pause_settled=True,
                tasks=tasks, phases=phases or [], members=[dict(state="paused", session={"name": "private"})])
    head.update(extra)
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript("""
            CREATE TABLE teams(id TEXT PRIMARY KEY,revision INTEGER,status TEXT,updated REAL,
                               payload TEXT,layout INTEGER,head_rev INTEGER);
            CREATE TABLE events(seq INTEGER PRIMARY KEY,team TEXT,at REAL,kind TEXT,payload TEXT);
            CREATE INDEX events_team ON events(team,seq);
            CREATE INDEX events_team_kind_at ON events(team,kind,at);
            INSERT INTO events VALUES(1,'sample',1,'pause_settled','{}');
            INSERT INTO teams VALUES('unrelated',1,'running',1,'private',1,NULL);
        """)
        if tail:
            db.execute("INSERT INTO events VALUES(2,?,2,?,?)", (TEAM, tail, json.dumps(dict(task=tasks[0]["id"]))))
        if layout > 1:
            db.executescript("""
                CREATE TABLE team_tasks(team TEXT,task INTEGER,ord INTEGER,rev INTEGER,payload TEXT,
                                        PRIMARY KEY(team,task));
                CREATE TABLE team_attempts(team TEXT,task INTEGER,ord INTEGER,attempt TEXT,rev INTEGER,payload TEXT,
                                           PRIMARY KEY(team,task,ord));
            """)
            for i, original in enumerate(tasks):
                entry = original.copy()
                for j, attempt in enumerate(entry.pop("attempts", [])):
                    db.execute("INSERT INTO team_attempts VALUES(?,?,?,?,?,?)",
                               (TEAM, entry["id"], j, attempt["id"], revision, json.dumps(attempt)))
                db.execute("INSERT INTO team_tasks VALUES(?,?,?,?,?)",
                           (TEAM, entry["id"], i, revision, json.dumps(entry)))
            head.update(revision=0, updated=0., tasks=import_fork.SENTINEL.format(layout))
        db.execute("INSERT INTO teams VALUES(?,?,?,1,?,?,?)",
                   (TEAM, revision, status, json.dumps(head), layout, revision))


class Continuity(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.first, self.second = self.root / "early", self.root / "later"

    def pair(self, *args, **kwargs):
        for path in (self.first, self.second):
            snapshot(path, *args, **kwargs)

    def report(self, **args):
        return c.report(self.first, self.second, TEAM, **args)

    def blocked(self, code):
        preview = self.report()
        self.assertIn(code, preview["scope"]["blockers"])
        self.assertFalse(any("commands" in row for row in preview["rows"]))
        with self.assertRaisesRegex(c.Refused, "cutover_blocked"):
            self.report(expect=preview["scopeSha256"])
        return preview

    def test_real_layouts_to_public_draft_commands_in_phase_and_dependency_order(self):
        tasks = [task(41, deps=[dict(task=50)]), task(50), task(17, 7, deps=[dict(task=41)]),
                 task(9, 3, deps=[dict(task=50), dict(task=17)]), task(33, status="cancelled")]
        phases = [dict(n=3, order=3, state="approved", title="Wrap up", barrier=True, tasks=[9]),
                  dict(n=7, order=2, state="approved", title="Parallel work", barrier=False, tasks=[17])]
        for layout in (1, 2, 3):
            self.pair(tasks, layout=layout, phases=phases)
            preview = self.report()
            self.assertEqual(preview["scope"]["counts"], {"draft": 4, "settled": 1})
            self.assertFalse(any("commands" in row for row in preview["rows"]))
            plan = self.report(expect=preview["scopeSha256"])
            self.assertEqual([row["task"] for row in plan["rows"] if "commands" in row], [50, 41, 17, 9])
            self.assertEqual(preview["scopeSha256"], plan["scopeSha256"])
            dest = self.root / f"destination-{layout}"
            page = dict(surface="page", selection=None)
            commands = [row["commands"] for row in plan["rows"] if "commands" in row]
            self.assertEqual(c.digest(commands), plan["scope"]["commandsSha256"])
            for group in commands:
                for command in group:
                    self.assertIn(command["id"], {"add", "phases", "extend", "rename", "home", "barrier"})
                    view = whitewh.view(dest, page)
                    event = dict(page, **command, revision=view["revision"], request=secrets.token_hex(16))
                    self.assertEqual(whitewh.command(dest, event), {"status": "applied"})
            with whitewh.store(dest) as db:
                project = whitewh.Project(db)
                self.assertEqual([t["deps"] for t in project.tasks.values()], [[], [1], [2], [1, 3]])
                self.assertEqual([p["barrier"] for p in project.meta["phases"]], [True, False, True])
                self.assertEqual([p["name"] for p in project.meta["phases"]], ["Phase 1", "Parallel work", "Wrap up"])
                self.assertTrue(all(project.draft(t) for t in project.tasks.values()))
                self.assertEqual((project.meta["effects"], project.meta["sessions"]), (0, {}))
                self.assertIsNone(project.next_job())

    def test_unsupported_dependencies_and_barriers_do_not_silently_disappear(self):
        closed = task(1, status="accepted", attempts=[dict(n=1, id="a", state="reported",
                                                           report=dict(text="private report"))])
        self.pair([closed, task(2, deps=[dict(task=1)]), task(3, pipeline="none"),
                   task(4, deps=[dict(task=3, kind="soft")]), task(5, title="[1] Looks like a link"),
                   task(6, added_late=dict(by="private")), task(7, 2), task(8, 3, status="draft")],
                  phases=[dict(n=2, title="Barrier", state="approved", barrier=True, tasks=[7]),
                          dict(n=3, title="Independent", state="draft", barrier=False, tasks=[8])])
        plan = self.report(expect=self.report()["scopeSha256"])
        rows = {r["task"]: r for r in plan["rows"]}
        self.assertEqual(rows[1]["classification"], "settled")
        for n, reason in enumerate(("unresolved_dependency", "unsupported_task", "unsupported_dependency",
                                    "unsupported_title", "added_late", "unresolved_barrier"), 2):
            self.assertIn(reason, rows[n]["reasons"])
            self.assertNotIn("commands", rows[n])
        self.assertEqual(rows[8]["target"], 1)
        self.assertNotIn("private", json.dumps(plan))

    def test_all_open_parked_missing_or_unconfirmed_history_blocks_the_entire_plan(self):
        for state in ("assigned", "in_progress", "in_review", "in_test", "submitted", "accepted", "rejected"):
            with self.subTest(state=state):
                self.pair([task(1, status=state), task(2)])
                self.blocked("reconcile_history")
        for state in ("delivering", "delivered", "unconfirmed", "parked", "reported"):
            with self.subTest(attempt=state):
                self.pair([task(1, attempts=[dict(id="a", state=state, n=1)]), task(2)])
                self.blocked("reconcile_history")
        for value in (dict(park={"attempt": 1}), dict(hold={"by": "owner"}),
                      dict(waits={"kind": "model"}), dict(assignee="member"),
                      dict(status="accepted", attempts=[dict(id="a", state="revoked", n=1)]),
                      dict(attempts=[dict(id="a", state="refused", n=1, prepare=[dict(result="uncertain")])]),
                      dict(attempts=[dict(id="a", state="refused", n=2)]),
                      dict(attempts=[dict(id="a", state="refused", n=1, questions=[dict(answer="")])])):
            self.pair([task(1, **value), task(2)])
            self.blocked("reconcile_history")

    def test_stage_and_event_records_outside_the_normal_import_projection(self):
        for state, fields in (("waiting", {}), ("delivered", {}), ("passed", {"unconfirmed": True}),
                              ("returned", {"awaiting_run": True})):
            run = dict(id="r", stage=0, kind="review", round=1, state=state, attempt=1, **fields)
            self.pair([task(2), task(1, pipeline_run=dict(runs=[run]),
                                     attempts=[dict(n=1, id="attempt", state="revoked")])])
            self.blocked("reconcile_history")
        for kind in c.ALERTS:
            self.pair([task(1), task(2)], tail=kind)
            self.assertIn(kind, self.blocked("reconcile_history")["rows"][0]["reasons"])
        self.pair([task(1)])
        with closing(sqlite3.connect(self.second)) as db, db:
            db.execute("DROP TABLE events")
        self.blocked("missing_events")

    def test_change_history_and_last_event_are_part_of_the_source_record_fence(self):
        self.pair([task(1)], lead_changes=[dict(id="edit", changed=[1])])
        self.blocked("missing_change_history")
        for path in (self.first, self.second):
            with closing(sqlite3.connect(path)) as db, db:
                db.execute("CREATE TABLE team_lead_changes(team TEXT,id TEXT,rev INTEGER,payload TEXT)")
                db.execute("INSERT INTO team_lead_changes VALUES(?,'edit',6,?)",
                           (TEAM, json.dumps(dict(tasks_before=[task(1, title="Private old title")]))))
        preview = self.report()
        self.assertFalse(preview["scope"]["blockers"])
        self.assertNotIn("Private", str(preview))
        with closing(sqlite3.connect(self.first)) as db, db:
            db.execute("UPDATE team_lead_changes SET rev=7")
        self.blocked("changed_records")
        with closing(sqlite3.connect(self.second)) as db, db:
            db.execute("UPDATE team_lead_changes SET rev=7")
            db.execute("UPDATE events SET payload=?", (json.dumps(dict(correction=True)),))
        self.blocked("changed_records")

    def test_archives_are_audited_and_never_used_as_unstarted_drafts(self):
        for status in ("cancelled", "pending"):
            self.pair([task(1)])
            for path in (self.first, self.second):
                with closing(sqlite3.connect(path)) as db, db:
                    db.execute("CREATE TABLE team_task_archive(team TEXT,task INT,phase INT,status TEXT,payload TEXT)")
                    db.execute("INSERT INTO team_task_archive VALUES(?,2,1,?,?)",
                               (TEAM, status, json.dumps(task(2, status=status))))
            if status == "pending":
                self.assertIn("unfinished_archive", self.blocked("reconcile_history")["rows"][1]["reasons"])
            else:
                self.assertEqual(self.report()["scope"]["counts"], {"draft": 1, "settled": 1})

    def archived_pair(self, layout, **fields):
        stub = task(1, 2, status="accepted", assignee="member",
                    archived=dict(accepted_at=2, started_at=1, merge_commit="", timing={}))
        header = dict(n=2, order=2, title="Shipped", state="approved", acceptance="lead",
                      archived=dict(tasks=1, accepted=1, rejected=0, cancelled=0, closed_at=2))
        original = task(1, 2, status="accepted", assignee="member", deps=[dict(task=3, kind="hard")],
                        origin=3, attempts=[dict(n=1, id="a", state="reported", report=dict(text="done"))])
        self.pair([dict(stub, **fields), task(2), task(3, status="cancelled")], phases=[header], layout=layout)
        for path in (self.first, self.second):
            with closing(sqlite3.connect(path)) as db, db:
                db.execute("CREATE TABLE team_task_archive(team TEXT,task INT,phase INT,status TEXT,"
                           "stub TEXT,payload TEXT)")
                db.execute("INSERT INTO team_task_archive VALUES(?,1,2,'accepted',?,?)",
                           (TEAM, json.dumps(stub), json.dumps(original)))
                db.execute("CREATE TABLE team_phase_archive(team TEXT,phase INT,header TEXT,payload TEXT)")
                phase = dict(n=2, order=2, title="Shipped", state="approved", tasks=[1])
                db.execute("INSERT INTO team_phase_archive VALUES(?,2,?,?)",
                           (TEAM, json.dumps(header), json.dumps(phase)))

    def test_archived_stubs_cannot_hide_work_from_any_layout(self):
        for layout in (1, 2, 3):
            with self.subTest(layout=layout):
                # A pre-469 display stub can omit the links retained in the archive.
                self.archived_pair(layout)
                plan = self.report(expect=self.report()["scopeSha256"])
                rows = {r["task"]: r for r in plan["rows"]}
                self.assertEqual((rows[1]["classification"], rows[1]["attempts"]), ("settled", 1))
                self.assertEqual(rows[1]["dependencies"], [dict(task=3, kind="hard")])
                self.assertEqual(rows[2]["classification"], "draft")

                self.archived_pair(layout, attempts=[dict(n=1, id="live", state="unconfirmed")])
                preview = self.blocked("reconcile_history")
                archived = next(r for r in preview["rows"] if r["task"] == 1)
                self.assertIn("inconsistent_archive", archived["reasons"])
                with self.assertRaisesRegex(c.Refused, "cutover_blocked"):
                    c.seed(self.first, self.second, TEAM, preview["scopeSha256"])

    def test_archived_stubs_must_agree_with_the_payload(self):
        for conflict in (dict(phase=1), dict(title="Different"), dict(hold=dict(by="owner")),
                         dict(rework_since=0), dict(prepare=[dict(result="unconfirmed")]),
                         dict(pipeline_run=dict(runs=[dict(state="waiting")])),
                         dict(deps=[dict(task=2, kind="hard")]), dict(origin=2)):
            self.archived_pair(3, **conflict)
            self.blocked("reconcile_history")
        for table, field in (("team_task_archive", "stub"), ("team_phase_archive", "header")):
            self.archived_pair(3, deps=[dict(task=3)], origin=3)
            self.assertFalse(self.report()["scope"]["blockers"])
            with closing(sqlite3.connect(self.first)) as db, db:
                value = json.loads(db.execute(f"SELECT {field} FROM {table}").fetchone()[0])
                value["title"] = "Outdated metadata"
                db.execute(f"UPDATE {table} SET {field}=?", (json.dumps(value),))
            preview = self.blocked("changed_records")
            self.assertIn("inconsistent_archive" if field == "header" else "reconcile_history",
                          preview["scope"]["blockers"])

    def test_inconsistent_alternate_records_are_not_ignored(self):
        self.pair([task(1)], layout=1)
        with closing(sqlite3.connect(self.first)) as db, db:
            db.execute("CREATE TABLE team_attempts(team TEXT)")
            db.execute("INSERT INTO team_attempts VALUES(?)", (TEAM,))
        self.blocked("mixed_layout")
        self.pair([task(1)])
        for path in (self.first, self.second):
            with closing(sqlite3.connect(path)) as db, db:
                db.execute("ALTER TABLE teams ADD COLUMN members TEXT")
                db.execute("ALTER TABLE teams ADD COLUMN members_rev INTEGER")
                db.execute("UPDATE teams SET members='[]',members_rev=revision-1")
        self.assertFalse(self.report()["scope"]["blockers"])
        with closing(sqlite3.connect(self.first)) as db, db:
            db.execute("UPDATE teams SET members_rev=revision")
        self.blocked("member_mismatch")

    def test_quiescence_and_hidden_source_changes_are_required_in_both_backups(self):
        for options, code in ((dict(status="running"), "team_active"), (dict(pause_settled=False), "pause_unsettled"),
                              (dict(paused={"reason": "replan"}), "pause_unsettled"),
                              (dict(members=[dict(pending={"id": "q"})]), "pending_member_action"),
                              (dict(members=[dict(unassigned={"task": 1})]), "pending_member_action"),
                              (dict(members=[dict(check={"state": "uncertain"})]), "pending_member_action"),
                              (dict(stops=[dict(notice="unconfirmed")]), "pending_team_action")):
            self.pair([task(1)], **options)
            self.blocked(code)
        self.pair([task(1)], status="stopped", pause_settled=False)
        self.assertFalse(self.report()["scope"]["blockers"])
        for options, code in ((dict(revision=10), "changed_revision"),
                              (dict(status="paused"), "changed_status"),
                              (dict(status="stopped", pause_settled=False, goal="changed"), "changed_records")):
            snapshot(self.second, [task(1)], **options)
            self.blocked(code)
        self.pair([task(1)])
        snapshot(self.second, [task(1, title="Same revision, different contents")])
        self.blocked("changed_records")

    def test_exact_two_source_pins_and_no_mutation(self):
        self.pair([task(1)])
        originals = [path.read_bytes() for path in (self.first, self.second)]
        review = self.report()
        for name, raw in zip(("before", "after"), originals):
            self.assertEqual(review["scope"][name]["sha256"], hashlib.sha256(raw).hexdigest())
        self.report(expect=review["scopeSha256"])
        self.assertEqual(originals, [path.read_bytes() for path in (self.first, self.second)])
        with closing(sqlite3.connect(self.second)) as db, db:
            db.execute("UPDATE teams SET payload='new unrelated bytes' WHERE id='unrelated'")
        self.assertFalse(self.report()["scope"]["blockers"])
        with self.assertRaisesRegex(c.Refused, "changed_review"):
            self.report(expect=review["scopeSha256"])
        with self.assertRaisesRegex(c.Refused, "distinct"):
            c.report(self.first, self.first, TEAM)
        alias = self.root / "link"
        os.link(self.first, alias)
        with self.assertRaisesRegex(c.Refused, "distinct"):
            c.report(self.first, alias, TEAM)
        self.first.with_name("early-wal").touch()
        with self.assertRaises(ValueError):
            self.report()

    def test_seed_requires_review_and_returns_one_consistent_history_and_all_command_groups(self):
        self.pair([task(n) for n in range(1, 21)])
        key = self.report(limit=1)["scopeSha256"]
        second = import_fork.read_snapshot(self.second, TEAM)
        with patch.object(import_fork, "read_snapshot", wraps=import_fork.read_snapshot) as read:
            data, scope, commands = c.seed(self.first, self.second, TEAM, key)
            self.assertEqual(read.call_count, 2)
        self.assertEqual(data, second)
        self.assertEqual(c.digest(scope), key)
        self.assertEqual(c.digest(commands), scope["commandsSha256"])
        self.assertEqual(len(commands), 20)
        self.assertEqual(commands[-1], [dict(id="add", value="Work 20")])
        for value in (None, "", key.upper(), "0" * 64):
            with self.assertRaises(c.Refused):
                c.seed(self.first, self.second, TEAM, value)
        self.pair([task(1, status="in_progress")])
        with self.assertRaisesRegex(c.Refused, "cutover_blocked"):
            c.seed(self.first, self.second, TEAM, self.report()["scopeSha256"])

    def test_change_during_second_read_and_oversized_destination_fail_closed(self):
        self.pair([task(1)])
        read = import_fork.read_snapshot

        def replace(path, *args, **kwargs):
            if path == self.second:
                snapshot(self.first, [task(2)])
            return read(path, *args, **kwargs)

        with patch.object(import_fork, "read_snapshot", replace), self.assertRaisesRegex(c.Refused, "changed_inputs"):
            self.report()
        self.pair([task(n) for n in range(1, 66)])
        self.blocked("destination_limit")
        self.pair([task(n, n) for n in range(1, 10)],
                  phases=[dict(n=n, state="approved", tasks=[n]) for n in range(1, 10)])
        self.blocked("destination_limit")

    def test_cli_page_fence_rejects_missing_digest_and_does_not_disclose_other_source_fields(self):
        self.pair([task(n) for n in range(1, 65)])
        args = [sys.executable, "-IB", c.__file__]
        flags = ["--before", self.first, "--after", self.second, "--team", TEAM, "--limit", "3"]
        preview = json.loads(subprocess.check_output([*args, "preview", *flags]))
        self.assertEqual((preview["nextOffset"], len(preview["rows"])), (3, 3))
        key = preview["scopeSha256"]
        plan = json.loads(subprocess.check_output([*args, "plan", *flags, "--offset", "63", "--expect", key]))
        self.assertIsNone(plan["nextOffset"])
        self.assertEqual(plan["rows"][0]["target"], 64)
        self.assertNotIn("private", str(plan))
        for end in ([], ["--expect", "0" * 64], ["--expect", key, "--limit", "13"],
                    ["--expect", key, "--offset", "-1"]):
            output = subprocess.run([*args, "plan", *flags, *end], capture_output=True, timeout=10)
            self.assertEqual((output.returncode, output.stdout), (2, b""))
            self.assertNotIn(b"private", output.stderr)


if __name__ == "__main__":
    unittest.main()
