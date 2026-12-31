"""Real on-disk examples of all three WhiteWh layouts, with unrelated data."""

from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import configure
import import_fork
import whitewh
from scripts.extensions.provider_lab import desktop, session_desktop, views
from test_whitewh import PAGE, token


def fixture(path, layout, column=True):
    stage = dict(id="stage", stage=0, kind="review", state="returned", round=1,
                 attempt=1, member="hidden", text="personal", findings=["private"])
    attempt = dict(id="try-1", n=1, member="hidden", state="reported", workspace="secret")
    tasks = [
        dict(id=29, phase=3, status="in_review", title="Previous work", attempts=[attempt],
             pipeline_run=dict(id="pr", runs=[stage])),
        dict(id=31, phase=3, status="pending", title="Start fresh"),
        dict(id=37, phase=3, status="pending", title="Needs context", deps=[dict(task=29, kind="hard")]),
        dict(id=39, phase=3, status="pending", title="Held", hold={"reason": "personal"}),
    ]
    phase = dict(n=3, title="Проверка", state="approved", barrier=True, tasks=[29, 31, 37, 39])
    head = dict(id="team-1", name="Sample", status="paused", revision=7, phases=[phase], tasks=tasks,
                members=[{"session": "secret", "account": "hidden"}])
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("CREATE TABLE teams(id TEXT PRIMARY KEY,revision INTEGER,status TEXT,updated REAL,payload TEXT)")
        if column:
            db.execute("ALTER TABLE teams ADD COLUMN layout INTEGER")
        if layout > 1:
            db.execute("CREATE TABLE team_tasks(team TEXT,task INTEGER,ord INTEGER,rev INTEGER,payload TEXT)")
            db.execute("CREATE TABLE team_attempts(team TEXT,task INTEGER,ord INTEGER,attempt TEXT,rev INTEGER,payload TEXT)")
            head.update(revision=0, updated=0., tasks=import_fork.SENTINEL.format(layout))
            for index, task in enumerate(tasks):
                for no, a in enumerate(task.pop("attempts", [])):
                    db.execute("INSERT INTO team_attempts VALUES('team-1',?,?,?,?,?)",
                               (task["id"], no, a["id"], 6, json.dumps(a)))
                db.execute("INSERT INTO team_tasks VALUES('team-1',?,?,7,?)",
                           (task["id"], index, json.dumps(task)))
        db.execute("INSERT INTO teams(id,revision,status,updated,payload) VALUES('team-1',7,'paused',10,?)",
                   (json.dumps(head),))
        db.execute("INSERT INTO teams(id,revision,status,updated,payload) VALUES('team-2',1,'draft',11,'hidden')")
        if column:
            db.execute("UPDATE teams SET layout=?", (layout,))


class Import(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.path = self.root / "backup"
        self.checkpoint = self.root / "checkpoint"

    def read(self):
        return import_fork.read_snapshot(self.path, "team-1")

    def test_all_layouts_and_exact_install_identity(self):
        for version in (1, 2, 3):
            fixture(self.path, version, column=version != 1)
            raw = self.path.read_bytes()
            data = self.read()
            self.assertEqual(self.path.read_bytes(), raw)
            self.assertEqual(data["source"], hashlib.sha256(raw).hexdigest())
            self.assertEqual(data["layout"], version)
            self.assertEqual(data["tasks"][0]["attempts"][0]["id"], "try-1")
            self.assertEqual(data["tasks"][0]["stages"][0]["state"], "returned")
            self.assertTrue(data["tasks"][3]["locked"])
            for word in ("personal", "secret", "hidden"):
                self.assertNotIn(word, str(data))
            for count in (3, 4, 10, 16):
                code = configure.render(count, data)
                self.assertTrue(configure.recognized(code))
                self.assertFalse(configure.recognized(code + b"\n"))
                self.assertEqual(desktop._validate(code.decode(), session_desktop._manifest, session=True)[:2],
                                 ("whitewh.teams", "WhiteWh Teams"))
            self.path.unlink()

    def test_generated_program_keeps_text_inert(self):
        fixture(self.path, 3)
        data = self.read()
        data["name"] = "界\"); raise Exception('oops')  #"
        code = configure.render(3, data)
        self.assertTrue(configure.recognized(code))
        self.assertFalse(configure.recognized(code.replace(b"json.loads(", b"eval(")))
        generated = self.root / "team.py"
        generated.write_bytes(code)
        subprocess.run([sys.executable, "-IB", str(generated)], check=True)
        for value in (True, 2, 17):
            with self.assertRaises(ValueError):
                configure.render(value)

    def test_immutable_history_selection_and_new_draft(self):
        fixture(self.path, 3)
        data = self.read()

        def view():
            v = whitewh.view(self.checkpoint, PAGE)
            views.validate(v)
            return v

        def submit(action, value=None, expected="applied"):
            event = dict(PAGE, revision=view()["revision"], request=token(), id=action)
            if value is not None:
                event["value"] = value
            self.assertEqual(whitewh.command(self.checkpoint, event), {"status": expected}, action)
            return view()

        with patch.object(whitewh, "TRANSFER", data):
            submit("designer")
            submit("templates")
            submit("prior")
            self.assertIn("returned", str(submit("record", "29")))
            submit("copy", expected="refused")
            for key in ("37", "39"):
                submit("prior")
                submit("record", key)
                submit("copy", expected="refused")
            submit("prior")
            submit("record", "31")
            self.assertIn("Start fresh", str(submit("copy")))
            submit("designer")
            submit("templates")
            submit("prior")
            submit("record", "31")
            submit("copy", expected="refused")
            self.assertEqual(whitewh.native_step(self.checkpoint, lambda _: self.fail("unexpected effect"))
                             ["status"], "draft")
            with whitewh.store(self.checkpoint) as db:
                self.assertEqual(whitewh.checkpoint_version(db), 101)
                self.assertEqual(whitewh.team(db)["sessions"], {})
                self.assertEqual(db.execute("SELECT COUNT(*) FROM task").fetchone()[0], 1)
        with self.assertRaisesRegex(ValueError, "snapshot"):
            view()

    def test_archived_phase_and_attempts(self):
        fixture(self.path, 3)
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("CREATE TABLE team_phase_archive(team TEXT,phase INTEGER,payload TEXT)")
            db.execute("CREATE TABLE team_task_archive(team TEXT,task INTEGER,phase INTEGER,status TEXT,payload TEXT)")
            db.execute("INSERT INTO team_phase_archive VALUES('team-1',1,?)",
                       (json.dumps(dict(n=1, title="Shipped", state="done")),))
            db.execute("INSERT INTO team_task_archive VALUES('team-1',2,1,'accepted',?)",
                       (json.dumps(dict(id=2, phase=1, status="accepted", title="Previously accepted",
                                        attempts=[dict(n=1, id="older", state="reported")])),))
        data = self.read()
        self.assertEqual(len(data["phases"]), 2)
        self.assertEqual(data["tasks"][-1]["attempts"][0]["id"], "older")

    def test_initial_phase_is_implicit_and_totals_guard_missing_rows(self):
        fixture(self.path, 1)
        with closing(sqlite3.connect(self.path)) as db, db:
            doc = json.loads(db.execute("SELECT payload FROM teams WHERE id='team-1'").fetchone()[0])
            del doc["tasks"][0]["phase"]
            doc["phases"][0]["tasks"].remove(29)
            doc["phases"][0]["state"] = "queued"
            db.execute("UPDATE teams SET payload=? WHERE id='team-1'", (json.dumps(doc),))
        history = self.read()
        self.assertEqual(history["tasks"][0]["phase"], 1)
        self.assertEqual(history["phases"][0]["state"], "approved")
        with closing(sqlite3.connect(self.path)) as db, db:
            doc["archive_totals"] = {"tasks": 1, "accepted": 1}
            db.execute("UPDATE teams SET payload=? WHERE id='team-1'", (json.dumps(doc),))
        with self.assertRaisesRegex(ValueError, "Missing archive data"):
            self.read()

    def test_missing_and_inconsistent_rows_are_refused(self):
        for query in ("UPDATE team_attempts SET attempt='other'", "UPDATE team_attempts SET rev=90",
                      "DELETE FROM team_tasks WHERE task=39",
                      "UPDATE teams SET layout=4", "DELETE FROM team_tasks WHERE task=29",
                      "UPDATE team_tasks SET payload='{}'", "UPDATE team_tasks SET ord=10",
                      "UPDATE teams SET payload='{\"id\":\"team-1\",\"id\":\"team-1\"}'"):
            fixture(self.path, 3)
            with closing(sqlite3.connect(self.path)) as db, db:
                db.execute(query)
            with self.assertRaises(ValueError, msg=query):
                self.read()
            self.path.unlink()

    def test_requirements_and_unknown_controls_stay_in_history(self):
        simple = dict(id=3, status="pending", title="Example")
        for extra in (dict(needs=[]), dict(models=["pinned"]), dict(waits={}), dict(phase_build=True),
                      dict(kind="check"), dict(future_policy=False), dict(subteam="other")):
            self.assertTrue(import_fork.project(dict(simple, **extra))["locked"])
        previous = import_fork.project(dict(simple, deps=[dict(task=1)]))
        self.assertEqual((previous["phase"], previous["deps"][0]["kind"]), (1, "hard"))

    def test_link_live_and_incompatible_sources(self):
        fixture(self.path, 3)
        link = self.root / "link"
        link.symlink_to(self.path)
        with self.assertRaises(ValueError):
            import_fork.read_snapshot(link, "team-1")
        with self.assertRaises(ValueError):
            import_fork.read_snapshot(self.path, "wrong")
        with self.assertRaises(ValueError):
            with patch.object(import_fork, "MAX_READ", 20):
                self.read()
        self.path.with_name("backup-wal").touch()
        with self.assertRaises(ValueError):
            self.read()

    def test_large_plan_refused_before_ordering_payloads(self):
        fixture(self.path, 3)
        with closing(sqlite3.connect(self.path)) as db:
            statements = []
            db.set_trace_callback(statements.append)
            with patch.object(import_fork, "MAX_READ", 550), self.assertRaisesRegex(ValueError, "read limit"):
                import_fork.decode(db, "team-1", "f" * 64)
        self.assertTrue(any("FROM team_tasks" in q for q in statements))
        self.assertFalse(any("ORDER BY ord" in q for q in statements))

    def test_review_before_write_and_no_replacement(self):
        fixture(self.path, 3)
        dest = self.root / "install.py"
        command = [sys.executable, "-IB", str(configure.BASE.with_name("configure.py")), "--slots", "6",
                   "--snapshot", str(self.path), "--team", "team-1"]
        digest = json.loads(subprocess.check_output(command))["sha256"]
        args = command + ["--output", str(dest), "--expect"]
        self.assertNotEqual(subprocess.run(args + ["a" * 64], capture_output=True).returncode, 0)
        self.assertFalse(dest.exists())
        subprocess.run(args + [digest], capture_output=True, check=True)
        self.assertNotEqual(subprocess.run(args + [digest], capture_output=True).returncode, 0)
        self.assertEqual(digest, hashlib.sha256(dest.read_bytes()).hexdigest())
        self.assertEqual(dest.stat().st_mode & 0o777, 0o600)


if __name__ == "__main__":
    unittest.main()
