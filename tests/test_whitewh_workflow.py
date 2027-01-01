"""Install a one-slot Session Workflow and reopen a pending person review."""

from contextlib import chdir
from hashlib import sha256
import json
import os
import sys
import time
import unittest
from unittest.mock import patch

import test_pause
import test_provider_session_host as terminals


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


@unittest.skipUnless(sys.platform == "linux" and test_pause.TMUX and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Requires private tmux and opted-in Linux Bubblewrap")
class WorkflowDesktop(unittest.TestCase):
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

    def offer(self, manager):
        return manager("display", request=dict(PAGE, op="view"))

    def click(self, manager, offer, action, **args):
        self.assertIn(action, [a["id"] for a in offer["view"]["actions"]], offer["view"])
        command = dict(PAGE, op="command", token=offer["token"], id=action, **args)
        self.assertEqual(manager("display", request=command), {"status": "applied"})
        return command

    def test_one_slot_person_review_survives_restart(self):
        ready, = self.dispatch("add", source=self.program.decode())["providers"]
        digest = sha256(self.program).hexdigest()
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
