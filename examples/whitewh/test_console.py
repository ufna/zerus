"""Exercise the standard desktop protocol against a private WhiteWh operator."""

from contextlib import closing, redirect_stderr
import fcntl
from io import StringIO
import json
import os
from pathlib import Path
import select
import signal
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
import test_queue_tools
import test_runner
import test_tools


PAGE = dict(provider=console.PANEL, surface="page", selection=None)


def click(display, action):
    page = display.request(dict(PAGE, op="view"))
    result = display.request(dict(PAGE, op="command", id=action, token=page["token"]))
    if result != {"status": "applied"}:
        raise AssertionError((action, result))
    return page["token"]


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class ConsolePanel(unittest.TestCase):
    def setUp(self):
        source = self.source = test_control.Control()
        self.addCleanup(source.doCleanups)
        source.setUp()
        source.install()
        self.args = ["--operator", str(source.operator), "--generation", source.cli("status")["generation"]]
        self.panel = source.root / "Local console"
        self.panel.mkdir(mode=0o700)
        self.endpoint = self.panel / "views.sock"
        self.command = [sys.executable, "-IB", str(Path(console.__file__).resolve()), "serve", *self.args]

    def test_exactly_one_endpoint_for_serve_only(self):
        with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
            console.parse(["serve", *self.args, "--panel", str(self.panel), "--socket", str(self.endpoint)])
        review = ["--repo", str(self.source.root), "--head", "0" * 40, "--build-file", str(self.source.config),
                  "--until", str(int(time.time()) + 60), "--panel", str(self.panel)]
        with patch.object(gateway, "serve_at", side_effect=AssertionError), \
                patch.object(console.console_gate.Gate, "review", side_effect=AssertionError):
            for action, extra in (("serve", []), ("serve", ["--panel", str(self.panel)] * 2),
                                  ("review", review)):
                with self.assertRaises(control.Refused):
                    console.execute(console.parse([action, *self.args, *extra]))
        self.assertEqual(list(self.panel.iterdir()), [])

    def test_existing_owned_private_directory_only(self):
        missing = self.panel / "missing"
        result = subprocess.run([*self.command, "--panel", str(missing)], capture_output=True, timeout=10)
        self.assertEqual((result.returncode, result.stdout), (1, b""))
        self.assertEqual(json.loads(result.stderr), {"error": "private_panel_required"})
        self.assertFalse(missing.exists())
        alias = self.source.root / "alias"
        alias.symlink_to(self.panel)
        child = self.panel / "child"
        child.mkdir(mode=0o700)
        for path in (alias, alias / "child", child / "..", self.source.config, Path("relative")):
            with self.assertRaisesRegex(control.Refused, "private_panel_required"):
                console.panel_endpoint(str(path))
        with patch.object(os, "geteuid", return_value=os.geteuid() + 1):
            with self.assertRaisesRegex(control.Refused, "private_panel_required"):
                console.panel_endpoint(str(self.panel))
        for mode in (0o500, 0o710, 0o755, 0o1700):
            child.chmod(mode)
            with self.assertRaisesRegex(control.Refused, "private_panel_required"):
                console.panel_endpoint(str(child))
        long_path = self.panel / ("x" * 108)
        long_path.mkdir(mode=0o700)
        with self.assertRaisesRegex(control.Refused, "panel_path_too_long"):
            console.panel_endpoint(str(long_path))

    def test_existing_entries_and_excluded_locations_are_untouched(self):
        self.source.folder.chmod(0o700)
        checkout = self.source.root / "checkout"
        checkout.mkdir(mode=0o700)
        (checkout / ".git").mkdir()
        with patch.object(gateway, "serve_at", side_effect=AssertionError):
            for path, error in ((self.source.folder, "socket_in_worker_folder"),
                                (self.source.operator, "private_socket_required"),
                                (checkout, "external_storage_required")):
                with self.assertRaisesRegex(control.Refused, error):
                    console.execute(console.parse(["serve", *self.args, "--panel", str(path)]))
            self.endpoint.symlink_to(self.source.config)
            with self.assertRaisesRegex(control.Refused, "occupied_panel_socket"):
                console.panel_endpoint(str(self.panel))
            self.assertTrue(self.endpoint.is_symlink())
            self.endpoint.unlink()
            self.endpoint.write_bytes(b"untouched")
            with self.assertRaisesRegex(control.Refused, "occupied_panel_socket"):
                console.execute(console.parse(["serve", *self.args, "--panel", str(self.panel)]))
            self.assertEqual(self.endpoint.read_bytes(), b"untouched")

    def test_directory_replaced_during_startup_is_not_used(self):
        def replaced(*args):
            self.panel.rename(self.panel.with_name("before"))
            self.panel.mkdir(mode=0o700)

        args = console.parse(["serve", *self.args, "--panel", str(self.panel), "--usage"])
        with patch.object(console.usage, "collect", side_effect=replaced), \
                patch.object(gateway, "serve_at", side_effect=AssertionError), \
                self.assertRaisesRegex(control.Refused, "changed_panel"):
            console.execute(args)
        self.assertEqual(list(self.panel.iterdir()), [])

    @test_runner.isolated
    def test_page_protocol_and_reconnect_in_same_directory(self):
        for first in (True, False):
            with subprocess.Popen([*self.command, "--panel", str(self.panel)],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as server:
                try:
                    self.assertTrue(select.select([server.stdout], [], [], 10)[0])
                    self.assertEqual(json.loads(server.stdout.readline()), {"status": "ready"})
                    self.assertTrue(self.endpoint.is_socket())
                    self.assertEqual(self.endpoint.stat().st_uid, os.geteuid())
                    self.assertEqual(self.endpoint.stat().st_mode & 0o077, 0)
                    self.assertEqual(gateway.connect(self.endpoint, dict(op="list")),
                                     dict(providers=[console.TEAM, console.PANEL]))
                    view = gateway.connect(self.endpoint, dict(PAGE, op="view"))
                    self.assertEqual(view["view"]["title"], "WhiteWh operator")
                    team = gateway.connect(self.endpoint, dict(control.PAGE, op="view"))
                    if first:
                        token = team["token"]
                        request = dict(control.PAGE, op="command", id="add", value="Check wording", token=token)
                        self.assertEqual(gateway.connect(self.endpoint, request), {"status": "applied"})
                        query = dict(control.PAGE, op="outcome", token=token)
                        self.assertEqual(gateway.connect(self.endpoint, query), {"status": "applied"})
                    else:
                        self.assertIn("Check wording", str(team["view"]))
                    self.assertEqual(self.source.cli("audit")["rows"], [])
                    server.send_signal(signal.SIGINT)
                    self.assertEqual(server.wait(timeout=5), 0)
                    self.assertFalse(self.endpoint.exists())
                    self.assertTrue(self.panel.is_dir())
                finally:
                    if server.poll() is None:
                        server.terminate()
                        server.wait(timeout=5)


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class ConsoleTools(unittest.TestCase):
    def setUp(self):
        fixture = self.fixture = test_queue_tools.QueueTools()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.owner = control.OperatorHost(fixture.case.root, cli="/usr/bin/false")
        self.addCleanup(self.owner.close)
        self.recipe = fixture.recipe
        self.tools = console.console_gate.tools
        self.source = fixture.case.source
        self.before = list(self.source.calls)

    def display(self):
        return console.Console(self.owner, self.owner.generation, tools=(self.recipe, self.fixture.digest))

    def page(self, display):
        return display.request(dict(PAGE, op="view"))["view"]

    def notices(self, display):
        reply = display.request(dict(op="groups", provider=console.PANEL))
        self.assertEqual(reply, dict(generation=self.owner.generation, groups=[], notices=reply["notices"]))
        self.assertTrue(all(0 < len(value) <= 96 for value in reply["notices"]))
        return reply["notices"]

    def test_missing_and_rejected_tools_only_offer_fixed_advice(self):
        def binary(path):
            if path.name == "bwrap":
                raise FileNotFoundError("private-path")
            raise PermissionError("private-diagnostic")

        before = self.fixture.case.team.path.read_bytes()
        with patch.object(subprocess, "Popen", side_effect=AssertionError), \
                patch.object(self.tools.sandbox, "_binary", side_effect=binary) as check:
            display = self.display()
            notices = self.notices(display)
            self.assertEqual(len(notices), 1)
            self.assertIn("1 missing / 1 rejected", notices[0])
            home = self.page(display)
            self.assertEqual([a["id"] for a in home["actions"]], ["tools", "history"])
            click(display, "tools")
            page = self.page(display)
            self.assertEqual([a["id"] for a in page["actions"]], ["home", "recheck-tools"])
            self.assertIn(self.fixture.digest, str(page))
            self.assertIn("bwrap / missing", str(page))
            self.assertIn("python3 / rejected", str(page))
            self.assertIn("Steps 0, 1. Ask for the approved Bubblewrap runtime.", str(page))
            self.assertEqual(self.notices(display), notices)
            self.assertEqual(check.call_count, 2)
        for secret in (self.fixture.ticket, str(self.source.root), "private-", "private.py",
                       test_queue_tools.test_attention.PRIVATE, display.tools.report["recipeFile"],
                       *self.source.secrets):
            self.assertNotIn(secret, json.dumps([notices, home, page]))
        self.assertEqual(self.source.calls, self.before)
        self.assertEqual(self.fixture.case.team.path.read_bytes(), before)
        self.assertFalse(self.owner._has("whitewh_runs"))
        self.assertIsNone(display.job)

    def test_recheck_is_explicit_nonblocking_and_clears_the_notice_after_repair(self):
        started, finish = threading.Event(), threading.Event()

        def repaired(_):
            started.set()
            if not finish.wait(5):
                raise TimeoutError
            return "b" * 64

        before = self.fixture.case.team.path.read_bytes()
        with patch.object(subprocess, "Popen", side_effect=AssertionError), \
                patch.object(self.tools.sandbox, "_binary", side_effect=FileNotFoundError) as binary:
            display = self.display()
            click(display, "tools")
            self.assertIn("2 missing", self.notices(display)[0])
            self.assertEqual(binary.call_count, 2)
            binary.side_effect = repaired
            token = click(display, "recheck-tools")
            try:
                self.assertTrue(started.wait(2))
                # The worker must release the panel lease. A live read can proceed.
                frame = display.request(dict(PAGE, op="view"))
                self.assertIn("Checking prerequisites", str(frame))
                self.assertEqual([a["id"] for a in frame["view"]["actions"]], ["home"])
                self.assertEqual(display.request(dict(PAGE, op="outcome", token=token)), {"status": "applied"})
                self.assertEqual(display.request(dict(PAGE, op="command", id="recheck-tools", token=token)),
                                 {"status": "stale"})
                self.assertEqual(binary.call_count, 3)
            finally:
                finish.set()
                display.tool_pending.result(timeout=3)
            self.assertEqual(self.notices(display), [])
            self.assertIn("File checks passed", str(self.page(display)))
            self.assertEqual(binary.call_count, 4)
            binary.side_effect = PermissionError("private-error")
            click(display, "recheck-tools")
            display.tool_pending.result(timeout=3)
            self.assertIn("2 rejected", self.notices(display)[0])
            self.assertNotIn("private-error", str(self.page(display)))
            self.assertEqual(binary.call_count, 6)
        self.assertEqual(self.source.calls, self.before)
        self.assertEqual(self.fixture.case.team.path.read_bytes(), before)
        self.assertFalse(self.owner._has("whitewh_runs"))
        self.assertIsNone(display.job)

    def test_recheck_cannot_follow_a_replaced_recipe_or_a_reserved_gate(self):
        with patch.object(self.tools.sandbox, "_binary", side_effect=FileNotFoundError) as binary:
            display = self.display()
            click(display, "tools")
            token = display.request(dict(PAGE, op="view"))["token"]
            command = dict(PAGE, op="command", id="recheck-tools", token=token)
            with self.owner.db as db:
                db.execute("CREATE TABLE whitewh_runs(ticket TEXT PRIMARY KEY)")
                db.execute("INSERT INTO whitewh_runs VALUES(?)", (self.fixture.ticket,))
            self.assertEqual(display.request(command), {"status": "stale"})
            self.assertEqual(binary.call_count, 2)
            self.assertIsNone(display.tool_pending)
            with self.owner.db as db:
                db.execute("DELETE FROM whitewh_runs")
            self.assertEqual(display.request(command), {"status": "stale"})
            release = threading.Event()
            binary.side_effect = lambda _: release.wait(5) and "b" * 64
            click(display, "recheck-tools")
            current = display.tools.current

            def finish_during_validation(owner):
                report = current(owner)
                release.set()
                self.assertEqual(display.tool_pending.result(timeout=3)["status"], "checked")
                return report

            with patch.object(display.tools, "current", side_effect=finish_during_validation):
                self.assertIn("Checking prerequisites", str(self.page(display)))
            # The next read must validate the file again before showing success.
            self.recipe.rename(self.recipe.with_suffix(".before"))
            self.recipe.write_bytes(self.recipe.with_suffix(".before").read_bytes())
            self.recipe.chmod(0o600)
            self.assertEqual(self.notices(display), [])
            page = self.page(display)
            self.assertNotIn(self.fixture.digest, str(page))
            self.assertNotIn("File checks passed", str(page))
            self.assertNotIn("recheck-tools", str(page))
            self.assertIn("Check unavailable", str(page))
            self.assertEqual(display.tools.report["status"], "blocked")

    def test_interrupted_recheck_withholds_old_result_and_allows_explicit_retry(self):
        with patch.object(self.tools.sandbox, "_binary", return_value="b" * 64):
            display = self.display()
            click(display, "tools")
            with patch.object(self.tools, "_inspect", side_effect=RuntimeError("private-failure")):
                click(display, "recheck-tools")
                self.assertIsNone(display.tool_pending.result(timeout=3))
            self.assertIn("interrupted", self.notices(display)[0])
            page = self.page(display)
            self.assertNotIn("private-failure", str(page))
            self.assertNotIn("File checks passed", str(page))
            click(display, "recheck-tools")
            display.tool_pending.result(timeout=3)
            self.assertEqual(self.notices(display), [])
            self.assertIn("File checks passed", str(self.page(display)))

    def test_tools_available_is_advisory_and_recipe_replacement_withdraws_snapshot(self):
        with patch.object(self.tools.sandbox, "_binary", return_value="b" * 64):
            display = self.display()
        self.assertEqual(self.notices(display), [])
        self.assertIn("File checks passed", str(self.page(display)))
        action = dict(PAGE, op="command", token=display.request(dict(PAGE, op="view"))["token"])
        with self.assertRaises(control.channel.ProtocolError):
            display.request(dict(action, id="start"))
        raw = self.recipe.read_bytes()
        self.recipe.rename(self.recipe.with_suffix(".old"))
        self.recipe.write_bytes(raw)
        self.recipe.chmod(0o600)
        self.assertEqual(display.request(dict(action, id="tools")), dict(status="stale"))
        self.assertIn("Check unavailable", str(self.page(display)))
        self.assertNotIn(self.fixture.digest, str(self.page(display)))

    def test_reservation_and_revision_changes_retire_notice_and_details(self):
        with patch.object(self.tools.sandbox, "_binary", side_effect=FileNotFoundError):
            display = self.display()
        self.assertTrue(self.notices(display))
        click(display, "tools")
        with self.owner.db as db:
            db.execute("CREATE TABLE whitewh_runs(ticket TEXT PRIMARY KEY)")
            db.execute("INSERT INTO whitewh_runs VALUES(?)", (self.fixture.ticket,))
        self.assertEqual(self.notices(display), [])
        self.assertIn("Check unavailable", str(self.page(display)))
        with self.owner.db as db:
            db.execute("DELETE FROM whitewh_runs")
        self.fixture.case.click("workflow")
        self.assertEqual(self.notices(display), [])
        self.assertNotIn(self.fixture.digest, str(self.page(display)))

    def test_all_fifteen_issues_fit_two_bounded_pages(self):
        recipe = test_tools._Recipe()
        self.addCleanup(recipe.doCleanups)
        recipe.setUp()
        recipe.save(sorted(self.tools.sandbox.TOOLS))
        with patch.object(self.tools.sandbox, "_binary", side_effect=FileNotFoundError), \
                patch.object(self.tools.sandbox, "_trusted", side_effect=FileNotFoundError):
            display = console.Console(self.owner, self.owner.generation, tools=(recipe.path, recipe.digest))
        expected = 15 if Path("/usr/libexec").is_dir() else 14
        self.assertIn(f"{expected} missing", self.notices(display)[0])
        click(display, "tools")
        first = self.page(display)
        self.assertEqual(len(first["rows"]), 12)
        click(display, "next")
        last = self.page(display)
        self.assertEqual(len(last["rows"]), expected - 9 + 3)
        self.assertEqual([a["id"] for a in last["actions"]], ["home", "recheck-tools", "previous"])
        issues = first["rows"][3:] + last["rows"][3:]
        self.assertEqual(len({row["label"] for row in issues}), expected)
        self.assertNotIn("private-", str(issues))
        click(display, "previous")
        self.assertEqual(self.page(display), first)

    def test_private_socket_exposes_only_the_requested_check(self):
        directory = self.source.root / "console"
        directory.mkdir(mode=0o700)
        path = directory / "view"
        command = [sys.executable, "-IB", str(Path(console.__file__).resolve()), "serve", "--operator",
                   str(self.owner.root), "--generation", self.owner.generation, "--socket", str(path),
                   "--tools", str(self.recipe), self.fixture.digest]
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as server:
            try:
                self.assertTrue(select.select([server.stdout], [], [], 10)[0])
                self.assertEqual(json.loads(server.stdout.readline()), {"status": "ready"})
                frame = gateway.connect(path, dict(PAGE, op="view"))
                self.assertEqual([a["id"] for a in frame["view"]["actions"]], ["tools", "history"])
                request = dict(PAGE, op="command", id="tools", token=frame["token"])
                self.assertEqual(gateway.connect(path, request), {"status": "applied"})
                frame = gateway.connect(path, dict(PAGE, op="view"))
                view = frame["view"]
                self.assertIn(self.fixture.digest, str(view))
                self.assertNotIn(str(self.recipe), str(view))
                self.assertNotIn(self.fixture.ticket, str(view))
                groups = gateway.connect(path, dict(op="groups", provider=console.PANEL))
                self.assertEqual(groups["groups"], [])
                self.assertEqual(len(groups["notices"]), int(len(view["rows"]) > 3))
                recheck = dict(PAGE, op="command", id="recheck-tools", token=frame["token"])
                self.assertEqual(gateway.connect(path, recheck), {"status": "applied"})
                self.assertEqual(gateway.connect(path, recheck), {"status": "stale"})
                deadline = time.monotonic() + 5
                while True:
                    refreshed = gateway.connect(path, dict(PAGE, op="view"))["view"]
                    if "Checking prerequisites" not in str(refreshed):
                        break
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(0.01)
                self.assertIn("Latest check", str(refreshed))
                self.assertEqual(refreshed["rows"][1:], view["rows"][1:])
                self.source.cli("revoke")
                self.assertEqual(server.wait(timeout=5), 0)
                self.assertFalse(path.exists())
            finally:
                if server.poll() is None:
                    server.terminate()
                    server.wait(timeout=5)

    def test_private_recipe_and_one_separate_opt_in_required(self):
        args = ["serve", "--generation", self.owner.generation, "--operator", str(self.owner.root),
                "--socket", str(self.source.root / "display")]
        check = ["--tools", str(self.recipe), self.fixture.digest]
        with patch.object(self.tools.sandbox, "_binary", side_effect=AssertionError), \
                patch.object(gateway, "serve_at", side_effect=AssertionError):
            for extra in (check + check, check + ["--expect", self.fixture.digest], check + ["--full"],
                          [*check[:2], "0" * 64]):
                with self.assertRaises(control.Refused):
                    console.execute(console.parse(args + extra))
            self.recipe.chmod(0o644)
            with self.assertRaisesRegex(control.Refused, "check_build_and_recipe"):
                self.display()
        self.assertEqual(self.source.calls, self.before)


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
