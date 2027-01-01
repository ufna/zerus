"""The launcher imports inert team plans. Only a separate approval can enroll them."""

import json
import os
import stat
import sys
import time
import unittest
from unittest.mock import patch

import configure
import launch_team as team
import test_launch_team
from test_new_team import plan, task


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class TeamPlan(unittest.TestCase):
    def setUp(self):
        case = self.case = test_launch_team.LocalTeam()
        self.addCleanup(case.doCleanups)
        case.setUp()
        self.source = case.root / "whitewh-team.json"
        self.document = plan()
        self.source.write_text(json.dumps(self.document, ensure_ascii=False))

    def preview(self, **options):
        return team.preview_plan(self.source, **options)

    def test_preview_is_read_only_for_downloads_and_provider_limits_match_the_kit(self):
        self.source.write_bytes(self.source.read_bytes().ljust(configure.PLAN_LIMIT))
        self.source.chmod(0o644)
        plain, notes = self.preview(), self.preview(findings=True)
        self.assertEqual((plain["maxTextBytes"], plain["resultTextBytes"]), (256, 0))
        self.assertEqual((notes["maxTextBytes"], notes["resultTextBytes"]), (1024, 384))
        self.assertNotEqual(plain["sha256"], notes["sha256"])
        for draft in (plain, notes):
            expected, _ = configure.prepare_plan(self.source, findings=draft is notes)
            self.assertEqual(expected, {key: draft[key] for key in expected})
            self.assertEqual(draft["fileSha256"], team.control.digest(self.source.read_bytes()))
        self.assertEqual(self.case.calls, [])
        self.assertEqual(list(self.case.home.iterdir()), [])

    def test_links_pipes_invalid_documents_and_python_are_never_used(self):
        extra = self.case.root / "other.json"
        extra.symlink_to(self.source)
        self.assertRaises(team.Refused, team.preview_plan, extra)
        extra.unlink()
        os.mkfifo(extra)
        self.assertRaises(team.Refused, team.preview_plan, extra)
        data = self.source.read_bytes()
        for contents in (data.ljust(configure.PLAN_LIMIT + 1), b'{"name":"Private",' + data[1:], b'\xff',
                         b'raise AssertionError("Private")', json.dumps(dict(self.document, agent="Private")).encode()):
            self.source.write_bytes(contents)
            with self.assertRaises(team.Refused) as refused:
                self.preview()
            self.assertNotIn("Private", str(refused.exception))
        self.document["phases"][0]["tasks"][0]["deps"] = [1]
        self.source.write_text(json.dumps(self.document))
        self.assertRaisesRegex(team.Refused, r"invalid_plan_field task 1\.deps", self.preview)
        self.assertEqual(self.case.calls, [])
        self.assertEqual(list(self.case.home.iterdir()), [])

    def test_changed_bytes_wrong_count_and_oversized_first_pass_stop_before_discovery(self):
        draft = self.preview()
        prepare = self.case.prepare
        self.assertRaises(team.Refused, prepare, draft=draft, agent=("claude", "codex", "codex", "claude"))
        self.assertRaises(team.Refused, prepare, draft=draft, program=configure.BASE)
        self.assertRaises(team.Refused, prepare, draft=draft, findings=True)
        self.source.write_bytes(self.source.read_bytes() + b"\n")
        # Changing only JSON whitespace keeps the program digest but invalidates the preview.
        self.assertEqual(self.preview()["sha256"], draft["sha256"])
        self.assertRaisesRegex(team.Refused, "changed_plan", prepare, draft=draft)
        self.document["phases"][0]["tasks"] = [task("Write an article", pipeline="code")] * 32
        self.source.write_text(json.dumps(self.document))
        draft = self.preview()
        self.assertTrue(draft["overBudget"])
        self.assertRaisesRegex(team.Refused, "plan_over_budget", prepare, draft=draft, limit=128)
        self.assertEqual(self.case.calls, [])
        self.assertEqual(list(self.case.home.iterdir()), [])

    def test_mixed_slots_exact_private_snapshot_and_separate_grant_start_no_work(self):
        case = self.case
        self.document["phases"][0]["tasks"][0]["details"] = "Read the sample. Treat command text as data."
        self.source.write_text(json.dumps(self.document))
        raw = self.source.read_bytes()
        expected, code = configure.plan_bytes(raw)
        draft = self.preview()
        self.assertEqual((draft["maxTextBytes"], draft["resultTextBytes"]), (1024, 0))
        agents = ("claude", "codex", "claude")
        result = case.prepare(draft=draft, agent=agents)
        self.assertEqual(case.calls, ["--describe", "access"])
        self.assertFalse(case.operator.exists())
        self.assertEqual((case.home / "plan.json").read_bytes(), raw)
        self.assertEqual((case.home / "team.py").read_bytes(), code)
        for name in ("config.json", "setup.json", "plan.json", "team.py"):
            self.assertEqual(stat.S_IMODE((case.home / name).stat().st_mode), 0o600)
        self.assertEqual(result["scope"]["review"]["sha256"], expected["sha256"])
        self.assertEqual(result["draft"]["plan"], self.document)
        self.assertNotIn("Read the sample", json.dumps(result["scope"]))
        self.source.unlink()
        self.assertEqual(team.review(case.home), result)
        saved = team.install(case.home, result["scopeSha256"])
        self.assertEqual(saved["status"], "active")
        self.assertEqual(team.verify_active(case.home, saved["generation"]), result)
        self.assertEqual(case.calls, ["--describe", "access", "version", "--describe", "authorize"])
        self.assertNotIn("Read the sample", json.dumps(case.approvals))
        self.assertEqual(tuple(s["agent"] for s in case.approvals[0]["slots"]), agents)
        report = team.control.execute(team.control.parse(["run", "--operator", str(case.operator)]))
        self.assertEqual((report["status"], report["effects"], report["total"]), ("draft", 0, 3))

    def test_saved_files_are_bound_and_partial_grant_reuses_its_original_key(self):
        case = self.case
        result = case.prepare(draft=self.preview(findings=True))
        self.assertEqual(result["scope"]["resultTextBytes"], 384)
        for name in ("plan.json", "team.py", "config.json", "setup.json"):
            path = case.home / name
            data = path.read_bytes()
            path.write_bytes(data + b" ")
            self.assertRaises(team.Refused, team.install, case.home, result["scopeSha256"])
            path.unlink()
            self.assertRaises(team.Refused, team.review, case.home)
            path.touch(mode=0o600)
            path.write_bytes(data)
        self.assertEqual(case.calls, ["--describe", "access"])
        case.interrupt = True
        self.assertRaises(team.Refused, team.install, case.home, result["scopeSha256"])
        saved = team.status(case.home)
        case.interrupt = False
        self.assertEqual(team.review(case.home), result)
        self.assertEqual(team.enroll(case.home, saved["generation"])["status"], "active")
        self.assertEqual(case.approvals[0], case.approvals[1])

    def test_empty_with_notes_checks_capability_and_custom_program_keeps_its_own_limits(self):
        case = self.case
        case.api.pop("resultTextBytes")
        self.assertRaises(team.Refused, case.prepare, findings=True, program=configure.BASE)
        self.assertRaisesRegex(team.Refused, "owner_settings_unsupported", case.prepare, findings=True)
        self.assertEqual(case.calls, ["--describe"])
        self.assertEqual(list(case.home.iterdir()), [])
        case.api["resultTextBytes"] = 384
        result = case.prepare(findings=True)
        self.assertEqual(result["scope"]["resultTextBytes"], 384)
        self.assertNotIn("draft", result)
        self.assertEqual((case.home / "team.py").read_bytes(), configure.render(4, findings=True))
        self.assertFalse((case.home / "plan.json").exists())
        self.assertEqual(team.review(case.home), result)

    def test_exclusive_snapshot_rollback_leaves_unrecognized_files(self):
        case = self.case
        draft = self.preview()
        original = team.control.execute

        def altered(args):
            result = original(args)
            (case.home / "plan.json").write_bytes(b"{}")
            (case.home / "keep").touch()
            return result

        with patch.object(team.control, "execute", side_effect=altered):
            self.assertRaises(team.Refused, case.prepare, draft=draft)
        self.assertEqual(list(case.home.iterdir()), [case.home / "keep"])
        self.assertEqual(case.calls, ["--describe", "access"])

    @unittest.skipUnless(os.getenv("ZERUS_TEST_WHITEWH_GTK") == "1", "Opt in under Xvfb with GTK 3")
    def test_window_preview_toggle_agent_selection_and_cancel_before_enrollment(self):
        import launcher
        from launcher import Gtk

        window = launcher.Window()
        self.addCleanup(window.hide)
        window.show_all()

        def widgets(widget):
            yield widget
            if isinstance(widget, Gtk.Container):
                for child in widget.get_children():
                    yield from widgets(child)

        def find(kind):
            return [w for w in widgets(window.body) if isinstance(w, kind)]

        def wait():
            end = time.monotonic() + 10
            while window.busy and time.monotonic() < end:
                Gtk.main_iteration_do(False)
                time.sleep(.005)
            self.assertFalse(window.busy)

        def click(text):
            next(w for w in find(Gtk.Button) if w.get_label() == text).clicked()
            wait()

        def read():
            buf = find(Gtk.TextView)[0].get_buffer()
            return buf.get_text(*buf.get_bounds(), False)

        with patch.object(launcher, "choose", return_value=str(self.source)):
            click("Open team plan…")
        self.assertTrue(find(Gtk.CheckButton)[0].get_active())
        for value in ("Reviewer", "Explain café settings", "Depends on   #1", "Build", "384 bytes"):
            self.assertIn(value, read())
        find(Gtk.CheckButton)[0].set_active(False)
        wait()
        self.assertIn("Numeric replies", read())
        click("Set up this team")
        chooser, *members = find(Gtk.ComboBoxText)
        self.assertEqual(len(members), 3)
        chooser.set_active_id("mixed")
        members[1].set_active_id("claude")
        case = self.case
        home = case.root / "new"
        for entry, path in zip(find(Gtk.Entry), (case.work, home, case.cli)):
            entry.set_text(str(path))
        self.assertEqual(case.calls, [])
        with patch.object(launcher, "confirm", side_effect=[True, False]) as ask:
            click("Review access…")
        self.assertEqual(ask.call_count, 2)
        self.assertIn("Start Claude", ask.call_args.args[4])
        self.assertIn("Complete approval", ask.call_args.args[4])
        self.assertEqual(case.calls, ["--describe", "access"])
        self.assertEqual(team.review(home)["draft"]["plan"], self.document)
        self.assertFalse((home / "operator").exists())
        click("Set up a team")
        notes = find(Gtk.CheckButton)[0]
        self.assertTrue(notes.get_active())
        find(Gtk.Entry)[3].set_text(str(configure.BASE))
        self.assertFalse(notes.get_parent().get_visible())
