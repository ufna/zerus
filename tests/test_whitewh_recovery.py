"""One real source installation, native HGS receipts and isolated scripted terminals."""

from contextlib import closing
import json
import os
import sys
import time
import unittest
from unittest.mock import patch

import test_pause
import test_provider_session_host as terminals


# The primary deliberately exits only after the owner has confirmed delivery.
# The terminal independently records stage numbers, never ticket contents.
ANSWER = r'''
    key = item.split(".", 1)[0]
    with (home / "received").open("a") as log:
        log.write(key + "\n")
    if key == (home / "crash-on").read_text():
        assert "Read only. No edits, side effects or background work." in item
        deadline = time.monotonic() + 40
        while not (home / "exit-now").exists():
            if time.monotonic() > deadline:
                raise TimeoutError("Fixture held too long")
            time.sleep(.025)
        os._exit(7)
    assert key in ("Work #1 A1", "Review #1 A1", "Work #1 A2", "Review #1 A2", "Work #2 A2", "Review #2 A2")
    value = 1
'''


@unittest.skipUnless(sys.platform == "linux" and test_pause.TMUX and os.getenv("ZERUS_TEST_BWRAP") == "1",
                     "Requires private tmux and opted-in Linux Bubblewrap")
class NativeRecovery(unittest.TestCase):
    def setUp(self):
        owner = self.owner = terminals.SessionHost()
        self.addCleanup(owner.doCleanups)
        with patch.object(terminals, "PROBE", terminals.PROBE.replace(terminals.ANSWER, ANSWER)):
            owner.setUp()
        with patch.object(sys, "path", [str(test_pause.REPO / "examples/whitewh"), *sys.path]):
            import control
            import recovery
            import usage
        self.control, self.recovery, self.usage = control, recovery, usage
        self.fixture = owner.fixture
        self.operator = self.fixture.root / "operator"

    def install(self, primary):
        config = self.fixture.root / "config.json"
        targets = [dict(machine=self.owner.machine,
                        slots=[dict(agent=a, account="native-" + a, folder=str(self.fixture.project))])
                   for a in ("codex", primary, "claude", "claude")]
        control = self.control
        config.touch(mode=0o600)
        config.write_bytes(control.encode(dict(program=str(control.BASE), cli=str(test_pause.HGS),
                                               project=self.owner.project, targets=targets,
                                               limit=32, expires=int(time.time()) + 600)))
        scope, review = control.proposal(self.operator, str(config))
        control.install(self.operator, scope, review["scopeSha256"])

    def cli(self, action, *options):
        argv = [action, "--operator", str(self.operator), *options]
        return self.control.execute(self.control.parse(argv))

    def click(self, key, value=None):
        opts = ["--value", value] if value else []
        self.assertEqual(self.cli("command", "--id", key, "--offer", self.cli("view")["offer"], *opts),
                         {"status": "applied"})

    def test_submitted_work_crash_retires_one_ticket_and_only_approved_standby_runs(self):
        self.install("claude")
        self.exercise(1)

    def test_codex_uses_promoted_conversation_only_after_original_receipt(self):
        (self.fixture.root / "deferred-start").touch()
        # A real Codex transcript starts with a native identity record. Missing
        # or mismatched process history correctly vetoes automatic recovery.
        script = self.fixture.bin / "codex"
        marker = 'path.write_text(json.dumps({"session_id": sid})'
        source = script.read_text()
        self.assertEqual(source.count(marker), 1)
        self.fixture.script("codex", source.replace(
            marker, 'path.write_text(json.dumps({"type":"session_meta","payload":{"id":sid}})'))
        self.install("codex")
        self.exercise(2)

    def exercise(self, task):
        (self.fixture.root / "crash-on").write_text(f"Work #{task} A1")
        if task == 2:
            self.click("add", "Read the sample")
        self.click("add", ("[1] " if task == 2 else "") + "Inspect release notes")
        self.click("open", str(task))
        if task == 2:
            self.click("assign", "2")
        for key in ("settings", "routing", "standby", "home", "approve"):
            self.click(key, "3 read" if key == "standby" else None)
        received = self.fixture.root / "received"
        key = f"work-{task}-1"
        with closing(self.control.OperatorHost(self.operator, cli=test_pause.HGS)) as host:
            deadline = time.monotonic() + 45
            while True:
                self.control.run(host, 1)
                row = host.db.execute(
                    "SELECT * FROM effects WHERE id=? AND state='confirmed' AND delivery='submitted'", (key,)
                ).fetchone()
                if row and received.exists() and f"Work #{task} A1" in received.read_text().splitlines():
                    break
                self.assertLess(time.monotonic(), deadline)
                time.sleep(.05)
            original = self.recovery.bound_origin(host, row)
            self.assertTrue(original)
            if task == 2:
                first = host.db.execute("SELECT * FROM effects WHERE id='work-1-1'").fetchone()
                self.assertEqual(json.loads(first["origin"])["conversation_id"], "")
                self.assertIsNone(self.recovery.bound_origin(host, first))
                receipt = self.fixture.cli("receipt", self.owner.lookups[first["request"]])
                self.assertEqual(receipt["origin"], original)
            name = original["name"]
            self.assertFalse(self.recovery.broken_run(original, json.loads(self.fixture.hgs("inspect", name))))
            (self.fixture.root / "exit-now").touch()
            test_pause.Archive.wait_stopped(self.fixture, name)
            self.fixture.wait(lambda: self.fixture.binding(name).get("exited_at"))
            snap = json.loads(self.fixture.hgs("inspect", name, "--after", str(2**63 - 1)))
            self.assertEqual((snap["completion_source"], snap["exit_code"]), ("supervisor", 7))
            self.assertTrue(self.recovery.broken_run(original, snap))
            # The operator must recover from the durable receipts after it reopens.
        deadline = time.monotonic() + 45
        while True:
            result = self.cli("run", "--steps", "1")
            if result["status"] == "done":
                break
            self.assertEqual(result["status"], "active")
            self.assertLess(time.monotonic(), deadline)
            time.sleep(.05)
        early = ["Work #1 A1", "Review #1 A1"] if task == 2 else []
        self.assertEqual(received.read_text().splitlines(),
                         early + [f"Work #{task} A1", f"Work #{task} A2", f"Review #{task} A2"])
        rows = [r for r in self.cli("audit")["rows"] if r["op"] == "send"][len(early):]
        self.assertEqual([r["id"] for r in rows], [key, f"work-{task}-2", f"review-{task}-2"])
        self.assertEqual([r["result"] for r in rows], [None, 1, 1])
        self.assertEqual(rows[0]["problem"], "result_abandoned")
        self.assertEqual(len({r["request"] for r in rows}), 3)
        decisions = self.cli("audit", "--decisions", "--limit", "100")["rows"]
        self.assertEqual(sum(r["action"] == "abandon_result" for r in decisions), 1)
        slots = self.usage.collect(self.operator)["members"]
        self.assertEqual([slot["activity"] for slot in slots], ["unstarted", "retired", "idle", "idle"])
        self.assertEqual(self.cli("revoke")["status"], "revoked")


if __name__ == "__main__":
    unittest.main()
