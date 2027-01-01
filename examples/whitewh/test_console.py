"""Exercise the standard desktop protocol against a private WhiteWh operator."""

from contextlib import closing
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import time
import unittest
from unittest.mock import patch

import console
from console import control, gateway
import test_console_gate
import test_control
import test_runner


PAGE = dict(provider=console.PANEL, surface="page", selection=None)


def click(display, action):
    page = display.request(dict(PAGE, op="view"))
    result = display.request(dict(PAGE, op="command", id=action, token=page["token"]))
    if result != {"status": "applied"}:
        raise AssertionError((action, result))
    return page["token"]


@test_runner.isolated
@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Console(unittest.TestCase):
    def setUp(self):
        fixture = test_console_gate.ConsoleGate()
        self.addCleanup(fixture.doCleanups)
        fixture.setup_gate(policy=True)
        self.case, self.owner = fixture, fixture.f.host
        self.generation = self.owner.generation

    def display(self, gate):
        return console.Console(self.owner, self.generation, gate=gate, expected=gate.plan()["scopeSha256"])

    def test_build_history_local_publication_and_receipt_recovery(self):
        display = self.display(self.case.build)
        self.assertEqual(display.request(dict(op="list")), dict(providers=[console.TEAM, console.PANEL]))
        self.assertEqual(display.request(dict(op="groups", provider=console.PANEL)), {"status": "unsupported"})
        click(display, "review")
        old = display.request(dict(PAGE, op="view"))
        self.assertNotIn(self.case.f.ticket, json.dumps(old))
        token = click(display, "start")
        for key in (old["token"], token):
            self.assertEqual(display.request(dict(PAGE, op="command", id="start", token=key)), dict(status="stale"))
        display.job.join(20)
        self.assertFalse(display.job.is_alive())
        done = display.request(dict(PAGE, op="view"))["view"]
        self.assertEqual(done["rows"][-1]["value"], "pass")
        self.assertNotIn("start", [action["id"] for action in done["actions"]])
        click(display, "home")
        click(display, "history")
        history = display.request(dict(PAGE, op="view"))
        self.assertNotIn(self.case.f.ticket, json.dumps(history))
        self.assertIn("pass", str(history).lower())
        self.case.f.fixture.fixture.advance("waiting")
        other = self.display(self.case.land)
        self.assertEqual(other.request(dict(PAGE, op="outcome", token=token)), {"status": "applied"})
        click(other, "review")
        click(other, "start")
        other.job.join(20)
        self.assertEqual(other.request(dict(PAGE, op="view"))["view"]["rows"][-1]["value"], "confirmed")
        self.assertEqual(console.console_gate.integration.tracked(self.case.f.repo, self.case.f.ref),
                         self.case.build.head)

    def test_lost_worker_and_same_approval_on_second_socket(self):
        gate = self.case.build
        first = self.display(gate)
        second = self.display(gate)
        click(first, "review")
        with patch.object(type(gate), "run", side_effect=EOFError) as dispatch:
            submitted = click(first, "start")
            first.job.join(5)
            click(second, "review")
            after = second.request(dict(PAGE, op="view"))
            self.assertIn("Outcome unknown", str(after))
            self.assertEqual(second.request(dict(PAGE, op="outcome", token=submitted)), dict(status="applied"))
            with self.assertRaises(control.channel.ProtocolError):
                second.request(dict(PAGE, op="command", id="start", token=after["token"]))
            self.assertEqual(dispatch.call_count, 1)

    def test_outcome_on_another_connection_cannot_retire_a_live_admission(self):
        gate = self.case.build
        display = self.display(gate)
        click(display, "review")
        with closing(control.OperatorHost(gate.operator, cli="/usr/bin/false")) as other:
            peer = console.Console(other, self.generation, gate=gate, expected=gate.plan()["scopeSha256"])
            submit = display.submit

            def between_writes(token):
                row = other.db.execute("SELECT status FROM view_tickets WHERE token=?", (token,)).fetchone()
                self.assertEqual(row[0], "unknown")
                with self.assertRaises(BlockingIOError):
                    peer.request(dict(PAGE, op="outcome", token=token))
                return submit(token)

            with patch.object(display, "submit", side_effect=between_writes), \
                    patch.object(type(gate), "run", side_effect=EOFError) as dispatch:
                token = click(display, "start")
                display.job.join(5)
                self.assertEqual(peer.request(dict(PAGE, op="outcome", token=token)), dict(status="applied"))
                dispatch.assert_called_once()

    def test_reservation_requires_an_unsettled_ticket(self):
        display = self.display(self.case.build)
        click(display, "review")
        token = display.request(dict(PAGE, op="view"))["token"]
        self.assertEqual(display.submit(token), dict(status="refused"))
        self.assertEqual(display.request(dict(PAGE, op="outcome", token=token)), dict(status="stale"))
        self.assertEqual(display.submit(token), dict(status="refused"))
        self.assertEqual(self.owner.db.execute("SELECT count(*) FROM whitewh_console").fetchone()[0], 0)

    def test_short_display_read_after_receipt_does_not_strand_the_build(self):
        gate = self.case.build
        worker = console.console_gate._Worker
        original = worker.notify
        fd = os.open(gate.operator, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, fd)

        def delayed(host, *args):
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            release = threading.Timer(.15, fcntl.flock, args=(fd, fcntl.LOCK_UN))
            release.start()
            try:
                return original(host, *args)
            finally:
                release.join()

        with patch.object(worker, "notify", delayed):
            self.assertEqual(gate.run(gate.plan()["scopeSha256"])["status"], "applied")

    def test_interrupted_land_is_inspectable_and_cancellable_but_not_transferable(self):
        case, git = self.case, console.console_gate.integration
        self.assertEqual(case.build.run(case.build.plan()["scopeSha256"])["status"], "applied")
        case.f.fixture.fixture.advance("waiting")
        proposal = case.land.review()
        old = git.tracked(case.f.repo, case.f.ref)
        with patch.object(git, "advance", side_effect=EOFError), \
                self.assertRaises(console.console_gate.ReviewError):
            case.land.run(proposal["scopeSha256"])
        row = git.find(self.owner.db, case.f.ticket)
        self.assertEqual(row["status"], "queued")
        self.assertEqual(row["scopeSha256"], proposal["scope"]["actionSha256"])
        for issuer in (None, os.urandom(32)):
            with self.assertRaisesRegex(console.console_gate.ReviewError, "different_issuer"):
                git.advance(self.owner, case.f.repo, case.f.ticket, land_check=case.land.land_check, custody=issuer)
        self.assertEqual(git.cancel(self.owner, case.f.ticket, row["scopeSha256"])["status"], "cancelled")
        self.assertEqual(git.tracked(case.f.repo, case.f.ref), old)

    def test_expired_replaced_and_forged_decisions_never_start(self):
        gate = self.case.build
        display = self.display(gate)
        with self.assertRaises(control.Refused):
            console.Console(self.owner, self.generation, gate=gate, expected="0"*64)
        with self.assertRaises(control.Refused):
            console.Console(self.owner, "other")
        click(display, "review")
        frame = display.request(dict(PAGE, op="view"))
        action = dict(PAGE, op="command", token=frame["token"], id="start")
        with self.assertRaises(control.channel.ProtocolError):
            display.request(dict(action, value="override"))
        with self.assertRaises(control.channel.ProtocolError):
            display.request(dict(action, operator="/tmp"))
        with patch.object(time, "time", return_value=gate.until + 1):
            self.assertEqual(display.request(action), dict(status="stale"))
        self.assertIsNone(display.job)

    def test_usage_pages_have_only_the_captured_counts_and_known_labels(self):
        snapshot = dict(format=console.usage.FORMAT, captured=int(time.time()), remaining=32,
                        attention={}, members=[
                            dict(activity="idle", attached=False, coverage="complete", counts=dict(total=1000+i))
                            for i in range(16)])
        display = console.Console(self.owner, self.generation, snapshot=snapshot)
        click(display, "usage")
        page = display.request(dict(PAGE, op="view"))["view"]
        self.assertEqual(len(page["rows"]), 12)
        self.assertEqual(page["rows"][-1], dict(label="Slot 10", value="1,009 tokens, Reported, Idle"))
        click(display, "next")
        page = display.request(dict(PAGE, op="view"))["view"]
        self.assertEqual(len(page["rows"]), 8)
        self.assertEqual(page["rows"][-1]["label"], "Slot 16")
        self.assertNotIn("next", [a["id"] for a in page["actions"]])
        snapshot["members"][0]["extra"] = "private"
        with self.assertRaises(console.usage.attention.Invalid):
            console.Console(self.owner, self.generation, snapshot=snapshot)

    def test_private_socket_routes_both_pages_and_isolated_tabs(self):
        owner = test_control.Control()
        self.addCleanup(owner.doCleanups)
        owner.setUp()
        owner.install()
        generation = owner.cli("status")["generation"]
        directory = owner.root / "console"
        directory.mkdir(mode=0o700)
        path = directory / "view"
        command = [sys.executable, "-IB", str(Path(console.__file__).resolve()), "serve", "--operator",
                   str(owner.operator), "--generation", generation, "--socket", str(path)]
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as server:
            try:
                for _ in range(250):
                    if path.exists() or server.poll() is not None:
                        break
                    time.sleep(.02)
                self.assertTrue(path.exists())
                self.assertEqual(gateway.connect(path, dict(op="list"))["providers"], [console.TEAM, console.PANEL])
                self.assertEqual(gateway.connect(path, dict(op="groups", provider=console.TEAM))["groups"], [])
                tab = gateway.connect(path, dict(PAGE, op="view", surface="tab", selection="1"*32))
                self.assertEqual(tab["view"]["actions"], [])
                page = gateway.connect(path, dict(control.PAGE, op="view"))
                self.assertEqual(gateway.connect(path, dict(PAGE, op="command", id="history",
                                                            token=page["token"])), dict(status="stale"))
                result = gateway.connect(path, dict(control.PAGE, op="command", id="add", value="Test",
                                                    token=page["token"]))
                self.assertEqual(result, dict(status="applied"))
                self.assertEqual(owner.cli("audit")["rows"], [])
                owner.cli("revoke")
                server.wait(timeout=5)
                self.assertEqual(server.returncode, 0)
                self.assertFalse(path.exists())
            finally:
                if server.poll() is None:
                    server.terminate()
                    server.wait(timeout=5)
