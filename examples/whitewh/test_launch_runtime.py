"""Kit window lifecycle over the real local socket. No graphical display or live owner is needed."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import stat
import sys
import threading
import time
import unittest

import console
from console import control, gateway
import launch_runtime as runtime
import test_console
import test_control
import test_launch_gate
import test_runner


@contextmanager
def opened(root, generation):
    ready = threading.Event()
    (root.parent / "panel").mkdir(mode=0o700)
    panel = runtime.Panel(root.parent, generation, ready.set)
    with ThreadPoolExecutor(max_workers=1) as pool:
        future = pool.submit(panel.run)
        try:
            if not ready.wait(5):
                raise AssertionError("panel did not start")
            yield panel
        finally:
            panel.stop.set()
            future.result(timeout=10)


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class LaunchRuntime(unittest.TestCase):
    def team(self):
        team = test_control.Control()
        self.addCleanup(team.doCleanups)
        team.setUp()
        return team

    def test_setup_retry_keeps_every_unrecognized_file(self):
        team = self.team()
        home = team.root / "New"
        def act(prepare):
            return runtime.new_home(home, team.folder, team.config, prepare)

        def refuse():
            raise control.Refused("bad_config")
        with self.assertRaises(control.Refused):
            act(refuse)
        self.assertFalse(home.exists())

        def interrupted():
            (home / "keep").touch()
            refuse()
        with self.assertRaises(control.Refused):
            act(interrupted)
        self.assertTrue((home / "keep").is_file())
        with self.assertRaises(control.Refused):
            act(lambda: self.fail("unexpected retry"))

    def test_panel_stop_before_request_leaves_no_command(self):
        team = self.team()
        info = team.install()
        stop = threading.Event()
        with control.closing(control.OperatorHost(team.operator, cli="/usr/bin/false")) as owner:
            window = console.Console(owner, info["generation"], stop=stop)
            page = window.request(dict(control.PAGE, op="view"))
            stop.set()
            with self.assertRaises(control.Refused):
                window.request(dict(control.PAGE, op="command", token=page["token"], id="add", value="Too late"))
        self.assertNotIn("Too late", str(team.cli("view")))

    def test_idle_wait_is_interruptible_without_process_signals(self):
        team = self.team()
        team.open_free()
        info = team.cli("status")
        stop = threading.Event()
        sleeping = threading.Event()
        original = stop.wait

        def wait(seconds):
            sleeping.set()
            return original(seconds)

        stop.wait = wait
        with ThreadPoolExecutor(max_workers=1) as pool:
            result = pool.submit(runtime.schedule, team.root, info["generation"], info["expires"], stop)
            reached = sleeping.wait(8)
            stop.set()
            self.assertEqual(result.result(timeout=10)["stop"], "signal")
            self.assertTrue(reached)
        self.assertEqual(team.cli("status")["status"], "active")
        self.assertEqual(team.cli("audit")["rows"], [])

    def test_generation_changed_refuses_even_revocation(self):
        team = self.team()
        current = team.install()
        for operation, extra in [(runtime.revoke, []), (runtime.schedule, [current["expires"], threading.Event()])]:
            with self.assertRaises(control.Refused):
                operation(team.root, test_control.ident(), *extra)
        self.assertEqual(team.cli("status")["status"], "active")
        self.assertEqual(runtime.revoke(team.root, current["generation"])["status"], "revoked")

    def test_report_is_private_complete_and_never_replaced(self):
        path = self.team().root / "usage.html"
        runtime.save_report(path, "<p>Γ</p>")
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        with self.assertRaises(control.Refused):
            runtime.save_report(path, "new")
        self.assertEqual(path.read_bytes(), "<p>Γ</p>".encode())

    def test_closed_panel_leaves_draft_and_grant_alone(self):
        team = self.team()
        info = team.install()
        path = team.root / "panel" / "views.sock"
        with opened(team.operator, info["generation"]) as panel:
            view = gateway.connect(path, dict(control.PAGE, op="view"))
            add = dict(control.PAGE, op="command", token=view["token"], id="add", value="Private draft")
            self.assertEqual(gateway.connect(path, add), {"status": "applied"})
        with self.assertRaises(control.Refused):
            panel.propose([], "a" * 64)
        self.assertFalse(path.exists())
        self.assertIn("Private draft", str(team.cli("view")))
        self.assertEqual(team.cli("audit")["rows"], [])
        self.assertEqual(team.cli("status")["status"], "active")

    @test_runner.isolated
    def test_switch_approvals_in_place_and_refuse_old_start(self):
        case = test_launch_gate.LaunchGate()
        self.addCleanup(case.doCleanups)
        case.setup_gate(publication=True)
        f = case.f
        path = f.root.parent / "panel" / "views.sock"
        self.assertEqual(runtime.commit(f.repo), case.case.build.head)

        def ask(op="view", **extra):
            return gateway.connect(path, dict(test_console.PAGE, op=op, **extra))

        def command(key, token=None):
            return ask("command", id=key, token=token or ask()["token"])

        def offer(panel, **changes):
            options, plan = case.prepare(**changes)
            panel.propose(options, plan["scopeSha256"])
            self.assertEqual(command("review"), {"status": "applied"})
            page = ask()
            self.assertIn(plan["scopeSha256"], str(page))
            return page["token"]

        def measure(token, expected):
            self.assertEqual(command("start", token), {"status": "applied"})
            until = time.monotonic() + 15
            while time.monotonic() < until:
                time.sleep(.1)
                result = ask()
                if any(r == {"label": "Status", "value": expected}
                       for r in result.get("view", {}).get("rows", [])):
                    return
            self.fail(result)

        with opened(f.root, f.host.generation) as panel:
            identity = path.stat()
            earlier = offer(panel, until=case.case.build.until - 45)
            approved = offer(panel)
            self.assertEqual(command("start", earlier), {"status": "stale"})
            self.assertEqual(ask("outcome", token=earlier), {"status": "stale"})
            measure(approved, "pass")
            f.fixture.fixture.advance("waiting")
            release = offer(panel, recipe=None, branch=f.ref, until=int(time.time()) + 240)
            self.assertEqual(ask("outcome", token=approved), {"status": "applied"})
            self.assertEqual(command("start", approved), {"status": "stale"})
            self.assertEqual(f.current()["status"], "absent")
            measure(release, "confirmed")
            self.assertEqual(f.current()["status"], "confirmed")
            self.assertEqual(identity.st_ino, path.stat().st_ino)
            self.assertEqual(command("start", release), {"status": "stale"})
