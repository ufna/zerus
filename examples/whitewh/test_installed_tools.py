"""One desktop schedule, isolated provider and real local gate tools. Synthetic agent inputs."""
from contextlib import closing
import io
import json
import os
import sys
import threading
import time
import unittest
from unittest.mock import patch

import configure
import console
import console_gate
import control
import integration
import runner
import test_control
import test_guide
import test_landing_check

from scripts.extensions.provider_lab import channel, session_host

manager = console_gate.session_desktop
installed_tools = (unittest.skipUnless(os.environ.get("ZERUS_TEST_MACOS_BUILD") == "1",
                                        "Opt in with ZERUS_TEST_MACOS_BUILD=1 and Apple developer tools")
                   if sys.platform == "darwin" else test_guide.isolated)


class InstalledWorkflow:
    desktop_key = None

    def setUp(self):
        suite = self.fixture = test_guide.Builds()
        self.addCleanup(suite.doCleanups)
        suite.setUp()
        case = self.case = suite.case
        self.repo = suite.area("candidate-release").resolve(strict=True)
        self.registry = case.root.resolve(strict=True) / "private-registry"
        self.install()

    def dispatch(self, op, **args):
        return manager.dispatch(self.registry, dict(op=op, **args), cli=self.case.scope["cli"])

    def install(self):
        self.name = control.PAGE["provider"]
        source = control.BASE.read_bytes()
        if self.desktop_key:
            self.name += "-" + self.desktop_key
            source = configure.desktop_variant(source, self.desktop_key)
        self.program = source.decode()
        providers = self.dispatch("add", source=self.program)["providers"]
        item = next(row for row in providers if row["id"] == self.name)
        self.assertEqual(item["digest"], control.digest(source))
        info = self.repo.stat()
        targets = [dict(computer="", folder=str(self.repo), agent="codex", inode=str(info.st_ino),
                        device=str(info.st_dev), selected={k: origin[k] for k in manager._SESSION_FIELDS})
                   for origin in self.case.origins.values()]
        with patch.object(manager, "_local", return_value=self.case.machine), \
                patch.object(manager._OwnerCLI, "_run", self.case.owner):
            limits = {k: str(item["session"][k]) for k in ("operationLimit", "resultTextBytes")
                      if k in item["session"]}
            providers = self.dispatch("enable", id=self.name, digest=item["digest"],
                                      generation=item["generation"], scope=dict(targets=targets), **limits)["providers"]
        self.row = next(row for row in providers if row["id"] == self.name)
        self.assertEqual(self.row["session"]["phase"], "active")
        self.inputs = ["--registry", str(self.registry), "--program", self.row["digest"]]
        if self.desktop_key:
            self.inputs += ["--desktop-key", self.desktop_key]

    def click(self, key, value=None, *, status="applied"):
        item = self.dispatch("display", request=dict(control.PAGE, provider=self.name, op="view"))
        cmd = dict(control.PAGE, provider=self.name, op="command", token=item["token"], id=key)
        if value is not None:
            cmd.update(value=value)
        reply = self.dispatch("display", request=cmd)
        self.assertEqual(reply["status"], status, (key, reply, item["view"]["rows"][:2]))

    def tick(self):
        return self.dispatch("tick", id=self.name, generation=self.row["generation"])

    def run_until(self, kind):
        for _ in range(32):
            self.tick()
            with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
                with host._lock(), console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                    team = runner.source.checked_team(db, self.program.encode())
                    if kind and team["gate"] and team["gate"]["kind"] == kind:
                        return
                    if not kind and json.loads(db.execute("SELECT data FROM task").fetchone()[0])["state"] == "accepted":
                        return
        self.fail("No transition to " + str(kind))

    def check_package(self, scope):
        self.assertEqual(scope["program"], self.row["digest"])
        if self.desktop_key:
            self.assertEqual(scope["package"], self.name)
        else:
            self.assertNotIn("package", scope)

    def tool(self, action, *options, approve=False):
        args = [action, *self.inputs, *map(str, options)]
        review = console.installed(args)
        self.assertEqual(review["status"], "review")
        self.check_package(review["scope"])
        if action == "build":
            self.assertIs(review["scope"]["full"], True)
            self.assertIs(review["scope"]["fresh"], True)
        self.assertNotIn("ticket", json.dumps(review).lower())
        if not approve:
            return review
        with self.assertRaisesRegex(control.Refused, "changed_proposal"):
            console.installed(args + ["--expect", "0"*64])
        result = console.installed(args + ["--expect", review["scopeSha256"]])
        self.assertEqual(result["status"], "applied", result)
        return result

    @staticmethod
    def attempt(stage):
        return ["--stage", stage, "--task", "1", "--attempt", "1"]

    def status(self, stage):
        result = console.installed(["status", *self.inputs, *self.attempt(stage)])
        self.check_package(result["scope"])
        return result

    def reject_plain_recovery(self, stage):
        if not self.desktop_key:
            return
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as attached:
            with attached._lock(), console_gate.attention.snapshot(attached.state_dir / "checkpoint") as db:
                # Land uses the verified Build's ticket in the publication journal.
                kind = "command" if stage == "command" else "build"
                ticket, = db.execute("SELECT ticket FROM stage_run WHERE id=?", (kind + "-1-1",)).fetchone()
            root = attached.root
        with closing(session_host.Host(root, cli="/usr/bin/false")) as plain:
            before = plain.db.total_changes
            if stage == "land":
                expected = integration.find(plain.db, ticket)["scopeSha256"]
                calls = [(integration.cancel, expected), (integration.deliver,)]
            elif stage == "build":
                calls = [(runner.recover,), (runner.source.recover,)]
            else:
                calls = [(console_gate.command_stage.recover,)]
            with patch.object(plain, "notify", side_effect=AssertionError):
                for call, *args in calls:
                    with self.subTest(operation=call.__module__ + "." + call.__name__):
                        with self.assertRaisesRegex(runner.ReviewError, "^wrong_installation$"):
                            call(plain, ticket, *args)
                        self.assertEqual(plain.db.total_changes, before)

    def publish(self):
        f = self.fixture
        target = "refs/heads/integration"
        runner.git(f.repo, "branch", "integration", f.base)
        self.click("designer")
        self.click("catalog")
        self.click("publication", "publish")
        self.click("home")
        self.click("add", "Verify the committed release")
        self.click("open", "1")
        self.click("pipeline", "publish")
        self.click("home")
        self.tool("attach", approve=True)
        self.click("approve")
        self.run_until("build")
        return target, ["--repo", self.repo, "--head", f.head]

    def publish_candidate(self):
        """Leave a divergent two-parent commit at HEAD for the pending Build."""
        target, _ = self.publish()
        base, feature = self.fixture.base, self.fixture.head
        runner.git(self.repo, "switch", "--detach", base)
        (self.repo / "release.txt").write_text("Release notes\n", encoding="utf-8")
        runner.git(self.repo, "add", "release.txt")
        runner.git(self.repo, "commit", "-m", "Record release notes on the target")
        old = runner.git(self.repo, "rev-parse", "HEAD").strip().decode()
        runner.git(self.repo, "update-ref", target, old, base)
        runner.git(self.repo, "merge", "--no-ff", "-m", "Combine release notes and feature", feature)
        head = runner.git(self.repo, "rev-parse", "HEAD").strip().decode()
        return target, old, feature, head

    def test_terminal_merge_review_and_receipt_name_the_measured_parents_and_tree(self):
        target, old, feature, head = self.publish_candidate()
        for action in ("attach", "build", "command", "status", "recover", "cancel"):
            with self.subTest(action=action), self.assertRaisesRegex(control.Refused, "merge_requires_land"):
                console.installed([action, *self.inputs, "--merge-from", feature])
        inputs = ["--repo", self.repo, "--head", head]
        self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.run_until("land")
        land = [*inputs, "--branch", target, "--merge-from", feature]
        for value, expected in ((old, "wrong_merge_parents"), (feature[:8], "wrong_merge_parents")):
            with self.subTest(value=value), patch.object(sys, "stderr", new_callable=io.StringIO) as error:
                cmd = ["installed", "land", *self.inputs, *map(str, land[:-1]), value]
                self.assertEqual(console.main(cmd), 1)
                self.assertEqual(json.loads(error.getvalue()), {"error": expected})
        review = self.tool("land", *land)["scope"]
        tree = runner.git(self.repo, "rev-parse", "HEAD^{tree}").strip().decode()
        self.assertEqual((review["old"], review["commit"]), (old, head))
        self.assertEqual(integration.tracked(self.repo, target), old)
        self.assertEqual(self.tool("land", *land, approve=True)["decision"], "confirmed")
        self.assertEqual(integration.tracked(self.repo, target), head)
        for scope in (review, self.status("land")["scope"]):
            self.assertEqual((scope["mergeFrom"], scope["mergeBase"], scope["mergeTree"]),
                             (feature, self.fixture.base, tree))
        self.run_until(None)

    def test_existing_installation_runs_to_a_measured_build_then_confirmed_local_update(self):
        f = self.fixture
        target, inputs = self.publish()
        messages = self.case.messages.copy()
        with patch.object(manager._ToolJournal, "notify", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("build", *inputs, "--recipe", f.recipe, approve=True)
        saved = self.status("build")["scope"]
        self.assertEqual(saved["outcome"], "unconfirmed")
        self.assertEqual((saved["verdict"], saved["commit"]), ("pass", f.head))
        self.assertTrue(saved["evidenceSha256"])
        self.reject_plain_recovery("build")
        with patch.object(runner, "_measure", side_effect=AssertionError):
            self.tool("recover", *self.attempt("build"), approve=True)
            with self.assertRaisesRegex(control.Refused, "no_saved_result"):
                self.tool("recover", *self.attempt("build"))
        self.assertEqual(self.status("build")["scope"]["evidenceSha256"], saved["evidenceSha256"])
        self.assertEqual(self.status("build")["status"], "applied")
        self.assertEqual(integration.tracked(self.repo, target), f.base)
        self.assertEqual(self.case.messages, messages)
        self.run_until("land")
        with self.assertRaisesRegex(control.Refused, "different_gate"):
            self.tool("build", *inputs, "--recipe", f.recipe)
        self.assertEqual(integration.tracked(self.repo, target), f.base)
        with patch.object(manager._ToolJournal, "notify", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("land", *inputs, "--branch", target, approve=True)
        self.assertEqual(self.status("land")["status"], "confirmed")
        self.assertEqual(integration.tracked(self.repo, target), f.head)
        self.reject_plain_recovery("land")
        with patch.object(integration, "advance", side_effect=AssertionError), \
                patch.object(integration, "_publish", side_effect=AssertionError):
            self.tool("recover", *self.attempt("land"), approve=True)
            with patch.object(channel.Worker, "invoke", side_effect=AssertionError):
                self.tool("recover", *self.attempt("land"), approve=True)
        self.assertEqual(integration.tracked(self.repo, target), f.head)
        self.run_until(None)
        self.assertEqual(len(self.case.keys), 1)
        self.assertEqual(len(self.case.messages), len(set(self.case.messages)))
        self.assertEqual(len(list(self.registry.glob("sessions-*"))), 1)

    def command_inputs(self):
        (self.repo / "src").mkdir(exist_ok=True)
        (self.repo / "src/input.txt").write_bytes(b"42")
        command = test_landing_check.COMMAND
        if sys.platform == "darwin":
            # The Apple sandbox uses a disposable source tree in place of
            # Bubblewrap's /src mount. Keep the write and input checks intact.
            mount = b"assert Path.cwd() == Path('/src')"
            self.assertIn(mount, command)
            command = command.replace(mount, b"assert Path.cwd().name == 'source' and "
                                             b"Path.cwd().parent.parent == Path('/private/tmp')")
        (self.repo / "ready.py").write_bytes(command)
        runner.git(self.repo, "add", "ready.py", "src/input.txt")
        runner.git(self.repo, "commit", "-m", "New check")
        head = runner.git(self.repo, "rev-parse", "HEAD").strip().decode()
        policy = self.case.root / "private.json"
        policy.write_bytes(runner.canonical(test_landing_check.policy()))
        policy.chmod(0o600)
        self.tool("attach", approve=True)
        for key in ("designer", "catalog", "builder"):
            self.click(key)
        self.click("append-gate", "command")
        self.click("save", "preflight")
        self.click("home")
        self.click("add", "Run one committed check")
        self.click("open", "1")
        self.click("pipeline", "preflight")
        self.click("home")
        self.click("approve")
        self.run_until("command")
        return ["--repo", self.repo, "--head", head, "--policy", policy]

    def test_command_on_the_same_desktop_scheduler(self):
        inputs = self.command_inputs()
        invoke = channel.Worker.invoke
        def lost_reply(worker, host, method, event):
            result = invoke(worker, host, method, event)
            if method == "notify":
                raise TimeoutError
            return result
        with patch.object(channel.Worker, "invoke", lost_reply), self.assertRaises(TimeoutError):
            self.tool("command", *inputs, approve=True)
        self.assertEqual(self.status("command")["status"], "unknown")
        self.reject_plain_recovery("command")
        with patch.object(channel.Worker, "invoke", lost_reply), \
                patch.object(console_gate.command_stage, "run", side_effect=AssertionError):
            self.tool("recover", *self.attempt("command"), approve=True)
            with self.assertRaisesRegex(control.Refused, "no_saved_result"):
                self.tool("recover", *self.attempt("command"))
        self.assertEqual(self.status("command")["status"], "applied")
        self.run_until(None)
        self.assertEqual(len(self.case.keys), 1)


@installed_tools
class InstalledTools(InstalledWorkflow, unittest.TestCase):
    def test_disable_before_command_commit_keeps_only_the_reservation(self):
        inputs = self.command_inputs()
        stage = console_gate.command_stage
        message = stage._message
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
            root = host.root
            with host._lock():
                ticket = console_gate._pending(host)[0]["ticket"]

        def finish(*args):
            output = message(*args)
            self.dispatch("disable", id=self.name, generation=self.row["generation"])
            return output

        with patch.object(stage, "_message", finish), self.assertRaises(manager.Failure):
            self.tool("command", *inputs, approve=True)
        self.assertEqual(stage.status(root, ticket)["status"], "unconfirmed")

    def test_quarantined_suite_requires_a_separate_full_check_on_a_new_attempt(self):
        target, inputs = self.publish()
        f = self.fixture
        f.spec["suites"][0]["retries"] = 1
        f.save()
        args = [*inputs, "--recipe", f.recipe]
        with self.assertRaisesRegex(control.Refused, "nothing_quarantined"):
            self.tool("build", *args, "--recheck")
        executor = runner.backend()
        original = executor.execute
        calls = []

        def fail_first_test(*params, **options):
            event = original(*params, **options)
            if len(params) > 2 and params[2].get("name") == "unit":
                calls.append(params[2].get("retries", 0))
                if len(calls) == 1:
                    return dict(event[0], state="failed", exit=1), b""
            return event

        with patch.object(executor, "execute", fail_first_test):
            self.assertEqual(self.tool("build", *args, approve=True)["verdict"], "fail")
            self.run_until("build")
            with self.assertRaisesRegex(control.Refused, "suite_quarantined"):
                self.tool("build", *args)
            proposal = self.tool("build", *args, "--recheck")["scope"]
            self.assertEqual((proposal["attempt"], proposal["recheck"], proposal["retries"]), (2, ["unit"], 0))
            self.assertEqual(calls, [1, 1])
            with patch.object(manager._ToolJournal, "notify", side_effect=TimeoutError), self.assertRaises(TimeoutError):
                self.tool("build", *args, "--recheck", approve=True)
            attempt = ["--task", "1", "--attempt", "2", "--stage", "build"]
            status = console.installed(["status", *self.inputs, *attempt])
            self.assertEqual(status["status"], "unconfirmed")
            with patch.object(runner, "_measure", side_effect=AssertionError):
                self.tool("recover", *attempt, approve=True)
            self.assertEqual(calls, [1, 1, 0])
        self.run_until("land")
        with self.assertRaisesRegex(control.Refused, "recheck_requires_build"):
            self.tool("land", *inputs, "--branch", target, "--recheck")
        self.tool("land", *inputs, "--branch", target, approve=True)
        self.assertEqual(integration.tracked(self.repo, target), f.head)

    @unittest.skipUnless(sys.platform == "darwin", "Native installed team on macOS")
    def test_mac_refuses_private_operators_and_caches_before_admission(self):
        _, inputs = self.publish()
        f = self.fixture
        build = dict(f.spec["build"], sha256="0" * 64)
        units = dict(sources=["sum.c", "part.c"], headers=[], cacheSeconds=60)
        original = f.spec
        for changes in (dict(cacheSeconds=60, build=build), dict(buildCacheSeconds=60, build=build),
                        dict(build=dict(build, units=units, argv=["/usr/bin/cc"]))):
            f.spec = dict(original, **changes)
            f.save()
            with self.assertRaisesRegex(control.Refused, "macos_requires_uncached_full_build"):
                self.tool("build", *inputs, "--recipe", f.recipe)
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
            self.assertFalse(runner._exists(host.db, "whitewh_runs"))
            with closing(session_host.Host(host.root, cli="/usr/bin/false")) as plain:
                with self.assertRaisesRegex(runner.ReviewError, "wrong_installation"):
                    runner.source.require_installation(plain)

    def test_aborted_land_needs_exact_cancellation_and_does_not_change_the_ref(self):
        target, inputs = self.publish()
        self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.run_until("land")
        with patch.object(integration, "advance", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("land", *inputs, "--branch", target, approve=True)
        self.assertEqual(self.status("land")["status"], "queued")
        self.tool("cancel", *self.attempt("land"), approve=True)
        self.assertEqual(self.status("land")["status"], "cancelled")
        self.assertEqual(integration.tracked(self.repo, target), self.fixture.base)

    def test_hold_spends_the_build_ticket_and_refuses_a_late_measurement(self):
        _, inputs = self.publish()
        measure = runner._measure

        def late_receipt(*args):
            proof = measure(*args)
            self.click("workflow")
            self.click("waiting")
            self.click("hold-build", "hold")
            return proof

        with patch.object(runner, "_measure", late_receipt), self.assertRaisesRegex(runner.ReviewError, "stale_gate"):
            self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.assertEqual(self.status("build")["status"], "unconfirmed")
        with self.assertRaisesRegex(control.Refused, "no_saved_result"):
            self.tool("recover", *self.attempt("build"))
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
            with host._lock(), console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                row = db.execute("SELECT state,ticket FROM stage_run WHERE id='build-1-1'").fetchone()
                self.assertEqual(row[0], "blocked")
                self.assertEqual(json.loads(db.execute("SELECT data FROM task").fetchone()[0])["state"], "held")
                self.assertEqual(host.db.execute("SELECT count(*) FROM whitewh_receipts").fetchone()[0], 0)
            self.assertEqual(host.notify("8" * 32, row[1] + " pass " + "7"*64)["status"], "stale")

    def test_approved_recovery_can_deliver_the_same_measurement_only_after_proven_absence(self):
        _, inputs = self.publish()
        with patch.object(manager._ToolJournal, "_worker", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        first = self.status("build")["scope"]
        self.assertEqual(first["outcome"], "unknown")
        args = ["recover", *self.inputs, *self.attempt("build")]
        check = console.installed(args)
        with patch.object(runner, "_measure", side_effect=AssertionError):
            reply = console.installed([*args, "--expect", check["scopeSha256"]])
            self.assertEqual(reply["status"], "refused")
            with self.assertRaisesRegex(control.Refused, "changed_proposal"):
                console.installed([*args, "--expect", check["scopeSha256"]])
            self.tool("recover", *self.attempt("build"), approve=True)
        saved = self.status("build")["scope"]
        self.assertEqual(saved["outcome"], "applied")
        self.assertEqual(saved["notificationAttempt"], 2)
        self.assertEqual(saved["evidenceSha256"], first["evidenceSha256"])
        self.run_until("land")

        # A missing replacement notification is not a new opportunity to
        # send the original result, even if the first request was refused.
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
            with host._lock(), host.db:
                ticket, request = host.db.execute("SELECT ticket, request FROM whitewh_runs").fetchone()
                host.db.execute("DELETE FROM notifications WHERE request=?", (runner._notification(request, 1),))
                broken = runner._read_result(host.db, ticket)
            self.assertEqual(broken["status"], "unconfirmed")
            self.assertTrue(broken["missingNotification"])
            with patch.object(host, "notify", side_effect=AssertionError), self.assertRaisesRegex(
                    runner.ReviewError, "changed_notification"):
                runner.recover(host, ticket, reviewed=broken)
        self.assertTrue(self.status("build")["scope"]["missingNotification"])
        with self.assertRaisesRegex(control.Refused, "missing_notification"):
            console.installed(args)

    def test_disabled_during_measurement_does_not_record_an_approval(self):
        target, inputs = self.publish()
        messages = self.case.messages.copy()
        measure = runner._measure

        def disable(*args, **kwargs):
            result = measure(*args, **kwargs)
            self.dispatch("disable", id=self.name, generation=self.row["generation"])
            return result

        with patch.object(runner, "_measure", disable), self.assertRaises(manager.Failure):
            self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.assertEqual(self.dispatch("list")["providers"][0]["session"]["phase"], "ended")
        with self.assertRaises(manager.Failure):
            self.status("build")
        self.assertEqual(self.case.messages, messages)
        self.assertEqual(integration.tracked(self.repo, target), self.fixture.base)

    def test_interrupted_attach_can_only_retry_after_an_absence_proof(self):
        self.click("designer")
        with patch.object(manager._ToolJournal, "_worker", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("attach", approve=True)
        self.tool("attach", approve=True)
        self.tool("attach", approve=True)
        with manager.local_tool(self.registry, self.name, self.row["digest"]) as host:
            self.assertEqual([r[0] for r in host.db.execute("SELECT status FROM notifications ORDER BY rowid")],
                             ["refused", "applied"])

    def test_receipt_waits_for_a_concurrent_desktop_tick(self):
        _, inputs = self.publish()
        measure = runner._measure
        entered = threading.Event()
        def busy():
            with manager.local_tool(self.registry, self.name, self.row["digest"]) as rival:
                with rival._lock():
                    entered.set()
                    time.sleep(1.7)
        def compete(*args):
            result = measure(*args)
            thread = threading.Thread(target=busy)
            thread.start()
            self.addCleanup(thread.join)
            self.assertTrue(entered.wait(3))
            return result
        with patch.object(runner, "_measure", compete):
            self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.assertEqual(self.status("build")["status"], "applied")

    def test_old_approval_cannot_attach_to_a_reinstalled_team(self):
        proposal = self.tool("attach")
        disabled, = self.dispatch("disable", id=self.name, generation=self.row["generation"])["providers"]
        with self.assertRaises(manager.Failure):
            self.tool("attach")
        self.dispatch("remove", id=self.name, generation=disabled["generation"])
        self.install()
        with self.assertRaisesRegex(control.Refused, "changed_proposal"):
            console.installed(["attach", *self.inputs, "--expect", proposal["scopeSha256"]])
        self.assertFalse(self.case.messages)

    def test_moved_branch_can_decline_before_land_queue(self):
        target, inputs = self.publish()
        build = self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.assertEqual(build["verdict"], "pass")
        self.run_until("land")
        self.tool("land", *inputs, "--branch", target)
        runner.git(self.repo, "update-ref", target, self.fixture.head, self.fixture.base)
        with self.assertRaisesRegex(runner.ReviewError, "wrong_repository_or_tip"):
            self.tool("land", *inputs, "--branch", target)
        review = self.tool("cancel", *self.attempt("land"))
        proof = review["scope"]
        self.assertEqual((proof["outcome"], proof["head"]), ("absent", self.fixture.head))
        self.assertEqual(proof["evidenceSha256"], self.status("build")["scope"]["evidenceSha256"])
        self.assertEqual(self.status("land")["status"], "absent")
        with patch.object(integration, "_publish", side_effect=AssertionError):
            decision = console.installed(["cancel", *self.inputs, *self.attempt("land"),
                                          "--expect", review["scopeSha256"]])
        self.assertEqual((decision["status"], decision["decision"]), ("applied", "cancelled"))
        self.assertEqual(self.status("land")["status"], "cancelled")
        self.assertEqual(integration.tracked(self.repo, target), self.fixture.head)
        self.run_until("build")

    def test_decline_cannot_cancel_a_racing_enqueue(self):
        target, inputs = self.publish()
        self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.run_until("land")
        review = self.tool("cancel", *self.attempt("land"))
        args = ["cancel", *self.inputs, *self.attempt("land"), "--expect", review["scopeSha256"]]
        decline = integration.decline

        def enqueue_first(host, ticket):
            plan = integration.plan(host, self.repo, ticket, target)
            integration.enqueue(host, self.repo, ticket, target, plan["scopeSha256"])
            return decline(host, ticket)

        with patch.object(integration, "decline", enqueue_first), self.assertRaisesRegex(
                runner.ReviewError, "already_reserved"):
            console.installed(args)
        self.assertEqual(self.status("land")["status"], "queued")
        with self.assertRaisesRegex(control.Refused, "changed_proposal"):
            console.installed(args)
        self.assertEqual(integration.tracked(self.repo, target), self.fixture.base)

    def test_unknown_land_cannot_decline_or_recover(self):
        target, inputs = self.publish()
        self.tool("build", *inputs, "--recipe", self.fixture.recipe, approve=True)
        self.run_until("land")
        with patch.object(integration, "_publish", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.tool("land", *inputs, "--branch", target, approve=True)
        self.assertEqual(self.status("land")["status"], "unknown")
        for action in ("cancel", "recover"):
            with self.assertRaises(control.Refused):
                self.tool(action, *self.attempt("land"))
        self.assertEqual(self.status("land")["status"], "unknown")


@installed_tools
class NamedInstalledTools(InstalledWorkflow, unittest.TestCase):
    desktop_key = "release-1"

    def test_named_approvals_require_their_own_key_and_program(self):
        first = self.inputs
        review = self.tool("attach")

        # Install another real package in this same registry using separate
        # scripted sessions. The two programs differ only in their headers.
        self.case = test_control.Control()
        self.addCleanup(self.case.doCleanups)
        self.case.setUp()
        self.desktop_key = "release-2"
        self.install()
        second = self.inputs
        other = self.tool("attach")
        self.assertNotEqual(review["scope"]["program"], other["scope"]["program"])
        self.assertNotEqual(review["scopeSha256"], other["scopeSha256"])
        self.assertEqual(len(self.dispatch("list")["providers"]), 2)

        with patch.object(manager._ToolJournal, "notify", side_effect=AssertionError):
            for args, wrong, approval in ((first, second, review), (second, first, other)):
                for bad in (args[:-2], [*args[:-1], "missing"], [*args[:-1], wrong[-1]]):
                    with self.assertRaises(manager.Failure):
                        console.installed(["attach", *bad, "--expect", approval["scopeSha256"]])
                with self.assertRaisesRegex(control.Refused, "invalid_desktop_key"):
                    console.installed(["attach", *args[:-1], "Invalid/key"])
                with self.assertRaisesRegex(control.Refused, "changed_proposal"):
                    console.installed(["attach", *wrong, "--expect", approval["scopeSha256"]])
        for args, approval in ((first, review), (second, other)):
            result = console.installed(["attach", *args, "--expect", approval["scopeSha256"]])
            self.assertEqual(result["status"], "applied")
