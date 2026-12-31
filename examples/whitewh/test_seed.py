"""The offline seed is a reviewed new draft, with no imported execution authority."""
from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import configure
import continuity
import test_continuity as snapshots
import whitewh


class Seed(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.first, self.second = self.root / "early", self.root / "late"

    def prepare(self, layout=3):
        task = snapshots.task
        for path in (self.first, self.second):
            snapshots.snapshot(path, [task(41, deps=[dict(task=50)]), task(50),
                                      task(17, 7, deps=[dict(task=41)]), task(91, status="cancelled")],
                               phases=[dict(n=7, order=2, state="approved", title="Check", barrier=False,
                                            tasks=[17])], layout=layout)
        self.pin = continuity.report(self.first, self.second, snapshots.TEAM)["scopeSha256"]
        return configure.prepare(4, self.second, snapshots.TEAM, before=self.first, cutover=self.pin)

    def test_seed_only_once_with_history_retained_and_no_authority(self):
        for layout in (1, 2, 3):
            with self.subTest(layout=layout):
                review, program = self.prepare(layout)
                self.assertTrue(configure.recognized(program))
                transfer = review["history"]
                self.assertEqual(len(transfer["tasks"]), 4)
                self.assertEqual(continuity.digest(transfer["cutover"]["scope"]), self.pin)
                dest = self.root / str(layout)
                with patch.object(whitewh, "TRANSFER", transfer):
                    for _ in range(2):
                        with whitewh.store(dest) as db:
                            project = whitewh.Project(db)
                            self.assertEqual([t["deps"] for t in project.tasks.values()], [[], [1], [2]])
                            self.assertTrue(all(project.draft(t) for t in project.tasks.values()))
                            self.assertEqual([p["barrier"] for p in project.meta["phases"]], [True, False])
                            self.assertFalse(any(p["released"] for p in project.meta["phases"]))
                            for key in ("targets", "sessions", "effects"):
                                self.assertFalse(project.meta[key])
                            self.assertFalse(project.pending)
                            self.assertFalse(db.execute("SELECT * FROM decision LIMIT 1").fetchone())
                with self.assertRaisesRegex(ValueError, "Wrong WhiteWh snapshot"), whitewh.store(dest):
                    pass

    def test_unrecognized_edits_or_different_sources_cannot_be_substituted(self):
        review, _ = self.prepare()
        for key in ("approve", "dispatch", "home", "add"):
            data = deepcopy(review["history"])
            seed = data["cutover"]
            seed["commands"][0].append(dict(id=key))
            seed["scope"]["commandsSha256"] = continuity.digest(seed["commands"])
            self.assertFalse(configure.recognized(configure.render(4, data)))
        for key in ("rowsSha256", "after", "team", "before", "counts", "commandsSha256", "blockers"):
            data = deepcopy(review["history"])
            data["cutover"]["scope"][key] = "changed"
            self.assertFalse(configure.recognized(configure.render(4, data)))
        for value in ("[2] Impossible", "Different title", "[1] Injected"):
            data = deepcopy(review["history"])
            seed = data["cutover"]
            seed["commands"][0][-1]["value"] = value
            seed["scope"]["commandsSha256"] = continuity.digest(seed["commands"])
            self.assertFalse(configure.recognized(configure.render(4, data)))
        self.assertFalse(configure.recognized(configure.render(4, list(review["history"].items()))))
        for early, pin in [(None, self.pin), (self.first, ""), (None, ""), (self.first, "1" * 64)]:
            with self.assertRaises(ValueError):
                configure.prepare(4, self.second, snapshots.TEAM, before=early, cutover=pin)
        snapshots.snapshot(self.second, [snapshots.task(42)])
        with self.assertRaises(ValueError):
            configure.prepare(4, self.second, snapshots.TEAM, before=self.first, cutover=self.pin)

    def test_isolated_program_requires_both_reviews_and_a_new_output(self):
        review, program = self.prepare()
        cli = [sys.executable, "-IB", configure.__file__, "--slots", "4", "--snapshot", self.second,
               "--team", snapshots.TEAM, "--before", self.first, "--cutover", self.pin]
        self.assertEqual(json.loads(subprocess.check_output(cli)), review)
        path = self.root / "reviewed.py"
        cli.extend(["--output", path, "--expect"])
        self.assertNotEqual(subprocess.run(cli + ["a" * 64], capture_output=True).returncode, 0)
        self.assertFalse(path.exists())
        ack = json.loads(subprocess.check_output(cli + [review["sha256"]]))
        self.assertEqual(ack["sha256"], review["sha256"])
        self.assertEqual(path.read_bytes(), program)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertNotEqual(subprocess.run(cli + [review["sha256"]], capture_output=True).returncode, 0)

    @unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1", "Bubblewrap required")
    def test_actual_generated_program_installs_without_launching(self):
        import test_control
        ctl = test_control.Control()
        self.addCleanup(ctl.doCleanups)
        ctl.setUp()
        _, program = self.prepare()
        path = ctl.root / "reviewed.py"
        path.write_bytes(program)
        path.chmod(0o600)
        ctl.scope["program"] = str(path)
        ctl.config.write_text(json.dumps(ctl.scope))
        self.assertEqual(ctl.install()["status"], "active")
        self.assertIn("approve", {a["id"] for a in ctl.cli("view")["view"]["actions"]})
        self.assertEqual(ctl.cli("run")["status"], "draft")
        self.assertFalse(ctl.cli("audit")["rows"])
        self.assertFalse(ctl.messages)
