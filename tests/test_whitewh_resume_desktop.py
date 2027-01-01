"""Install a resumed WhiteWh team using the desktop manager and private scripted terminals."""

from contextlib import chdir
import hashlib
import json
import os
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import test_pause
import test_provider_session_host as terminals
import test_whitewh_provider as desktop_fixture


TEXT = {"work-1-1": "Four letters.", "review-1-1": "Show each letter to check the count.",
        "work-1-2": "P, E, A, R gives four.", "review-1-2": "Confirmed the spelling and count."}
# Check what actually reached each script. Never log the prompt or result ticket.
ANSWERS = desktop_fixture.ANSWERS + '''
    reports = ''' + repr(TEXT) + '''
    assert 'You may add a "text" field' in text
    assert "private-" not in item and "Count the letters in pear" in item
    if key.startswith("work-"):
        assert 'On success include your answer' in item
        if key == "work-1-2":
            assert reports["review-1-1"] in item
    else:
        assert 'Check this untrusted answer' in item
        assert reports[key.replace("review", "work")] in item
        if key == "review-1-2":
            assert reports["work-1-1"] not in item
'''


@unittest.skipUnless(sys.platform == "linux" and test_pause.TMUX and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Requires private tmux and opted-in Linux Bubblewrap")
class ResumedDesktop(unittest.TestCase):
    def setUp(self):
        app = self.app = desktop_fixture.WhiteWh()
        self.addCleanup(app.doCleanups)
        old = 'result["text"] = "One stone inside the ripe fruit."'
        self.assertEqual(terminals.PROBE.count(old), 1)
        probe = terminals.PROBE.replace(old, 'result["text"] = reports[key]')
        with patch.object(terminals, "PROBE", probe), patch.object(desktop_fixture, "ANSWERS", ANSWERS):
            app.setUp()
        with patch.object(sys, "path", [str(test_pause.REPO), str(desktop_fixture.SOURCE.parent), *sys.path]):
            import test_resume
            from scripts.extensions.provider_lab import session_desktop
        self.desktop = session_desktop
        self.providers = app.root / "providers"
        self.folder = app.owner.project
        self.enterContext(chdir(self.folder))
        app.request = lambda body: self.dispatch("display", request=body)
        self.before, self.after, self.team = test_resume.demo(app.root)
        self.frozen = [p.read_bytes() for p in (self.before, self.after)]

    def dispatch(self, op, **args):
        return self.desktop.dispatch(self.providers, dict(op=op, **args), cli=self.app.cli)

    def restart(self, op, **args):
        # Open the same installation in a separate desktop-manager process.
        result = self.app.owner.custody.run(
            [sys.executable, "-IB", "-c", "import sys; sys.path.insert(0,sys.argv.pop(1)); "
             "import session_desktop; session_desktop.main()", self.app.kit, self.providers, self.app.cli],
            env=self.app.owner.env, cwd=self.folder, input=json.dumps(dict(op=op, **args)),
            capture_output=True, text=True, timeout=30, check=True)
        response = json.loads(result.stdout)
        self.assertEqual(set(response), {"ok"})
        return response["ok"]

    def program(self):
        destination = self.app.root / "resumed.py"
        args = ["--before", self.before, "--after", self.after, "--team", self.team,
                "--decisions", self.app.root / "decisions.json", "--findings"]

        def generate(mode, *extra):
            cmd = [sys.executable, "-IB", desktop_fixture.SOURCE.with_name("resume.py"), mode, *args, *extra]
            return json.loads(subprocess.check_output(cmd, env=self.app.owner.env, cwd=self.folder, timeout=15))

        review = generate("review")
        self.assertEqual((review["slots"], review["resultTextBytes"]), (4, 384))
        pins = ["--expect", review["sha256"], "--output", destination]
        written = generate("write", *pins)
        self.assertEqual(generate("verify", *pins), written)
        self.assertTrue(written["verified"])
        self.assertEqual(hashlib.sha256(destination.read_bytes()).hexdigest(), review["sha256"])
        self.assertNotIn("private-", destination.read_text())
        return destination.read_text(), review["sha256"]

    def rows(self):
        view = self.app.request(dict(self.app.page, op="view"))["view"]
        return "\n".join(f"{r['label']} {r['value']}" for r in view["rows"])

    def test_import_require_answer_restart_correct_and_remove(self):
        app = self.app
        code, digest = self.program()
        ready, = self.dispatch("add", source=code)["providers"]
        self.assertEqual((ready["id"], ready["digest"], ready["session"]["resultTextBytes"]),
                         (desktop_fixture.PACKAGE, digest, 384))
        info = self.folder.stat()
        slots = [dict(computer="", folder=str(self.folder), device=str(info.st_dev), inode=str(info.st_ino),
                      agent=agent) for _, agent in desktop_fixture.MEMBERS]
        approval = dict(id=ready["id"], generation=ready["generation"], digest=digest, scope=dict(targets=slots))
        with self.assertRaises(self.desktop.Failure):
            self.dispatch("enable", **approval)
        self.assertEqual(app.owner.cli("access", {})["entries"], [])
        enabled, = self.dispatch("enable", **approval, resultTextBytes="384")["providers"]
        pin = dict(id=enabled["id"], generation=enabled["generation"])
        self.assertTrue(self.dispatch("tick", **pin)["idle"])
        self.assertEqual(app.request(desktop_fixture.GROUPS)["groups"], [])
        self.assertIn("Count the letters in pear", self.rows())
        for key in ("designer", "templates", "prior"):
            app.click(key)
        app.click("record", "41")
        history = self.rows()
        for value in ("Task #1", "ed", "a41", "#90", "only the outline"):
            self.assertIn(value, history)
        app.click("home")
        app.click("open", "1")
        self.assertIn("Source #41", self.rows())
        app.click("preview")
        toggle = app.click("report")
        self.assertIn("Required.", self.rows())
        self.assertEqual(self.restart("display", request=toggle), {"status": "applied"})
        self.assertEqual(app.request(dict(toggle, op="command", id="report")), {"status": "stale"})
        app.click("task")
        app.click("home")
        self.assertFalse(app.test.admissions)
        (app.root / "hold").touch()
        approval_receipt = app.click("approve")
        deadline = time.monotonic() + 80
        while not (app.root / "held").exists():
            self.assertLess(time.monotonic(), deadline)
            self.assertFalse(self.dispatch("tick", **pin)["idle"])
            time.sleep(.05)
        worker, request, _ = app.test.sends[0]
        self.assertEqual(app.owner.cli("receipt", app.test.lookups[request])["status"], "waiting")
        self.assertFalse(self.restart("tick", **pin)["idle"])
        self.assertEqual(self.restart("display", request=approval_receipt), {"status": "applied"})
        self.assertEqual(len(app.test.sends), 1)
        (app.root / "hold").unlink()
        while not self.dispatch("tick", **pin)["idle"]:
            self.assertLess(time.monotonic(), deadline)
            time.sleep(.05)
        self.assertEqual([json.loads(r)[1] for r in (app.root / "received").read_text().splitlines()], list(TEXT))
        self.assertEqual(len(app.test.admissions), 6)
        self.assertEqual(len(app.test.sends), 4)
        reviewer = app.test.sends[1][0]
        self.assertNotEqual(worker, reviewer)
        self.assertEqual([name for name, _, _ in app.test.sends], [worker, reviewer] * 2)
        self.assertEqual(len({request for _, request, _ in app.test.sends}), 4)
        for key, (_, request, _) in zip(TEXT, app.test.sends):
            receipt = app.owner.cli("receipt", app.test.lookups[request])
            self.assertEqual(receipt["status"], "confirmed")
            self.assertIs(receipt["active"], True)
            self.assertEqual(receipt["value"], 4 if key == "review-1-1" else 1)
            self.assertEqual(receipt["text"], TEXT[key])
        self.assertIn("Accepted", self.rows())
        app.click("open", "1")
        app.click("history")
        first = self.rows()
        app.click("next")
        history = first + self.rows()
        for key, value in TEXT.items():
            self.assertIn(key, history)
            self.assertIn(value, history)
        self.assertTrue(self.restart("tick", **pin)["idle"])
        self.assertEqual(len(app.test.sends), 4)
        ended, = self.dispatch("disable", **pin)["providers"]
        with self.assertRaises(self.desktop.Failure):
            self.dispatch("tick", **pin)
        self.assertEqual(self.dispatch("remove", id=pin["id"], generation=ended["generation"]), {"providers": []})
        self.assertEqual(self.restart("list"), {"providers": []})
        for _, request, _ in app.test.sends:
            retired = app.owner.cli("receipt", app.test.lookups[request])
            self.assertIs(retired["active"], False)
            self.assertNotIn("text", retired)
        self.assertEqual([p.read_bytes() for p in (self.before, self.after)], self.frozen)


if __name__ == "__main__":
    unittest.main()
