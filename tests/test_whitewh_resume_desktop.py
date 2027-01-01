"""Verify desktop restarts during WhiteWh Teams and Session Workflow reviews."""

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
class ManagerTest(unittest.TestCase):
    def dispatch(self, op, **args):
        return self.desktop.dispatch(self.providers, dict(op=op, **args), cli=test_pause.HGS)

    def restart(self, op, **args):
        kit = test_pause.REPO / "scripts/extensions/provider_lab"
        result = self.owner.custody.run(
            [sys.executable, "-IB", "-c", "import sys; sys.path.insert(0,sys.argv.pop(1)); "
             "import session_desktop; session_desktop.main()", kit, self.providers, test_pause.HGS],
            env=self.owner.env, cwd=self.owner.project, input=json.dumps(dict(op=op, **args)),
            capture_output=True, text=True, timeout=30, check=True)
        response = json.loads(result.stdout)
        self.assertEqual(set(response), {"ok"})
        return response["ok"]


class ResumedDesktop(ManagerTest):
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
        self.owner = app.owner
        self.folder = self.owner.project
        self.enterContext(chdir(self.folder))
        app.request = lambda body: self.dispatch("display", request=body)
        self.before, self.after, self.team = test_resume.demo(app.root)
        self.frozen = [p.read_bytes() for p in (self.before, self.after)]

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
        # Real local grant and CLI, with a scripted worker holding a ticket.
        # Move the deadline through the manager running in a fresh process.
        before, = app.owner.cli("access", {})["entries"]
        previous = enabled["session"]["expires"]
        expires = int(time.time()) + 86400
        self.assertGreater(expires, previous)
        renewed, = self.restart("renew", **pin, digest=digest, previous=str(previous), expires=str(expires))["providers"]
        self.assertEqual(renewed, dict(enabled, session=dict(enabled["session"], expires=expires)))
        after, = app.owner.cli("access", {})["entries"]
        self.assertEqual(after, dict(before, expires=expires))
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


PAGE = dict(provider="whitewh.workflow", surface="page", selection=None)
DEFINITION = dict(
    schema=1, revision=1,
    nodes=[
        dict(id="start", label="Start", kind=dict(type="start")),
        dict(id="solve", label="Solve", kind=dict(type="agent", role="worker",
                                                  instructions="Give one example.", outcomes=["done", "failed"])),
        dict(id="review", label="Review", kind=dict(type="review", reviewer=dict(type="person"),
                                                    outcomes=["accept", "return"])),
        dict(id="finish", label="Finish", kind=dict(type="finish")),
    ],
    edges=[{"from": source, "outcome": outcome, "to": target} for source, outcome, target in (
        ("start", "next", "solve"), ("solve", "done", "review"), ("solve", "failed", "finish"),
        ("review", "accept", "finish"), ("review", "return", "solve"),
    )],
)
RESULT = '{"fruit":"pear"}'
# Count deliveries inside the scripted terminal, including any from a fresh
# manager process. Never copy the assignment or its result ticket to the log.
ANSWER = r'''
    with (home / "received").open("a") as log:
        log.write("received\n")
    assert "Name a fruit." in item and "Give one example." in item
    assert 'You may add a "text" field' in text
    value = 1
'''


class WorkflowDesktop(ManagerTest):
    def setUp(self):
        with patch.object(sys, "path", [str(test_pause.REPO), str(test_pause.REPO / "examples/whitewh"), *sys.path]):
            import flow_program
            from scripts.extensions.provider_lab import session_desktop
        self.program = flow_program.build(slots=1)
        self.desktop = session_desktop
        host = self.host = terminals.SessionHost()
        self.addCleanup(host.doCleanups)
        old = 'result["text"] = "One stone inside the ripe fruit."'
        self.assertEqual(terminals.PROBE.count(old), 1)
        probe = terminals.PROBE.replace(terminals.ANSWER, ANSWER).replace(old, 'result["text"] = ' + repr(RESULT))
        with patch.object(terminals, "PROBE", probe):
            host.setUp()
        self.owner = host.fixture
        self.providers = self.owner.root / "providers"
        self.enterContext(chdir(self.owner.project))

    def offer(self, manager):
        return manager("display", request=dict(PAGE, op="view"))

    def click(self, manager, offer, action, **args):
        self.assertIn(action, [a["id"] for a in offer["view"]["actions"]], offer["view"])
        command = dict(PAGE, op="command", token=offer["token"], id=action, **args)
        self.assertEqual(manager("display", request=command), {"status": "applied"})
        return command

    def test_one_slot_person_review_survives_restart(self):
        ready, = self.dispatch("add", source=self.program.decode())["providers"]
        digest = hashlib.sha256(self.program).hexdigest()
        self.assertEqual((ready["id"], ready["digest"], ready["session"]["targets"],
                          ready["session"]["resultTextBytes"]), (PAGE["provider"], digest, 1, 384))
        info = self.owner.project.stat()
        slot = dict(computer="", folder=str(self.owner.project), device=str(info.st_dev),
                    inode=str(info.st_ino), agent="claude")
        approval = dict(id=ready["id"], generation=ready["generation"], digest=digest)
        with self.assertRaises(self.desktop.Failure):
            self.dispatch("enable", **approval, scope=dict(targets=[slot, slot]), resultTextBytes="384")
        with self.assertRaises(self.desktop.Failure):
            self.dispatch("enable", **approval, scope=dict(targets=[slot]))
        self.assertEqual(self.owner.cli("access", {})["entries"], [])
        enabled, = self.dispatch("enable", **approval, scope=dict(targets=[slot]), resultTextBytes="384")["providers"]
        pin = dict(id=enabled["id"], generation=enabled["generation"])

        self.click(self.dispatch, self.offer(self.dispatch), "import", document=json.dumps(DEFINITION))
        self.assertTrue(self.dispatch("tick", **pin)["idle"])
        imported = self.offer(self.dispatch)
        self.assertNotIn("run", [a["id"] for a in imported["view"]["actions"]])
        self.click(self.dispatch, imported, "enable")
        self.assertTrue(self.dispatch("tick", **pin)["idle"])
        self.assertFalse(self.host.admissions)
        run = self.click(self.dispatch, self.offer(self.dispatch), "run", value="Name a fruit.")
        deadline = time.monotonic() + 80
        while not self.dispatch("tick", **pin)["idle"]:
            self.assertLess(time.monotonic(), deadline)
            time.sleep(.05)
        self.assertEqual([op for _, op, _ in self.host.admissions.values()], ["start", "send"])
        (_, request, _), = self.host.sends
        receipt = self.owner.cli("receipt", self.host.lookups[request])
        self.assertEqual((receipt["status"], receipt["value"], receipt["text"]), ("confirmed", 1, RESULT))
        self.assertIn("decide", [a["id"] for a in self.offer(self.dispatch)["view"]["actions"]])

        self.assertTrue(self.restart("tick", **pin)["idle"])
        outcome = dict(PAGE, op="outcome", token=run["token"])
        self.assertEqual(self.restart("display", request=outcome), {"status": "applied"})
        self.assertEqual(self.restart("display", request=run), {"status": "stale"})
        decision = self.click(self.restart, self.offer(self.restart), "decide", value="accept")
        self.assertEqual(self.restart("display", request=decision), {"status": "stale"})
        self.assertTrue(self.restart("tick", **pin)["idle"])
        self.assertIn(dict(label="Status", value="Finished"), self.offer(self.restart)["view"]["rows"])
        self.assertEqual((self.owner.root / "received").read_text().splitlines(), ["received"])

        ended, = self.dispatch("disable", **pin)["providers"]
        self.assertFalse(self.owner.cli("receipt", self.host.lookups[request])["active"])
        self.assertEqual(self.dispatch("remove", id=pin["id"], generation=ended["generation"]), {"providers": []})
        self.assertEqual(self.restart("list"), {"providers": []})


if __name__ == "__main__":
    unittest.main()
