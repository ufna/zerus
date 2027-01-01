"""Run a private coordinator, real Git and measured builds with scripted session owners."""

import json
from contextlib import contextmanager
import subprocess
import sys
import time
import unittest
from unittest.mock import patch

import auto
import control
import runner
import test_control
import test_runner


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Follow(unittest.TestCase):
    def setUp(self):
        self.cli = test_control.Control()
        self.addCleanup(self.cli.doCleanups)
        self.cli.setUp()
        build = self.build = test_runner.Runner()
        self.addCleanup(build.doCleanups)
        build.setUp()
        for target in self.cli.scope["targets"]:
            target["slots"][0]["folder"] = str(build.repo)
        self.cli.config.write_text(json.dumps(self.cli.scope))
        self.cli.install()
        click = self.cli.click
        click("add", "Test the selected change")
        click("open", "1")
        click("pipeline", "release")
        click("home")
        click("approve")
        self.saved = self.cli.root / "build-1-1"
        self.opts = self.cli.args("plan", "--repo", build.repo, "--head", build.head, "--recipe", build.recipe,
                                  "--build-file", self.saved,
                                  "--task", 1, "--attempt", 1, "--until", int(time.time()) + 240)
        waits = patch.object(control, "wait_cycle", return_value=None)
        waits.start()
        self.addCleanup(waits.stop)

    def plan(self, *args):
        return auto.execute(auto.parse([*self.opts, *args]))["scopeSha256"]

    def follow(self, pin, *args):
        return auto.execute(auto.parse(["watch", *self.opts[1:], *args, "--scope", pin]))

    def test_isolated_invocation_and_no_dispatch_before_review(self):
        owner_calls = self.cli.calls.copy()
        digest = self.plan("--full")
        raw = subprocess.check_output([sys.executable, "-IB", auto.__file__, *self.opts, "--full"],
                                      cwd=self.cli.root, timeout=10)
        plan = json.loads(raw)
        self.assertEqual(digest, plan["scopeSha256"])
        self.assertEqual(plan["scope"]["task"]["text"], "Test the selected change")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(digest, "--base", self.build.fixture.head)
        self.build.spec["suites"][0]["seconds"] += 1
        self.build.save()
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(digest, "--full")
        self.assertEqual(self.cli.calls, owner_calls)
        self.assertFalse(self.cli.messages)

    def test_wrong_attempt_and_inactive_operator(self):
        pin = self.plan("--full")
        self.opts[self.opts.index("--attempt") + 1] = "2"
        with self.assertRaisesRegex(control.Refused, "inactive_attempt"):
            self.plan("--full")
        self.cli.cli("revoke")
        with self.assertRaises(control.Refused):
            self.follow(pin, "--full")
        self.assertFalse(self.cli.messages)

    def test_quarantined_suite_blocks_before_dispatch(self):
        approval = self.plan("--full")
        with patch.object(runner, "_suite_state", return_value=({"unit": {}}, {})) as state:
            with self.assertRaisesRegex(control.Refused, "suite_quarantined"):
                self.follow(approval, "--full")
            self.assertEqual([x["name"] for x in state.call_args.args[1]["steps"][1:]], ["unit", "docs"])
        self.assertFalse(self.cli.messages)

    @test_runner.isolated
    def test_reviewed_build_starts_with_an_independent_assignment_outstanding(self):
        self.assertEqual(self.cli.cli("watch", "--seconds", 45)["status"], "build")
        self.cli.click("phases")
        self.cli.click("extend", "Documentation")
        self.cli.click("phases")
        self.cli.click("barrier")
        self.cli.click("home")
        self.cli.click("add", "Independent check")
        self.cli.click("approve")
        approval = self.plan("--full")
        reports = []
        original = auto.watch

        def observe(*args):
            result = original(*args)
            reports.append(result)
            return result

        with patch.object(auto, "watch", observe):
            result = self.follow(approval, "--full")
        self.assertEqual((reports[0]["stop"], reports[0]["status"]), ("gate", "active"))
        self.assertEqual((reports[0]["build_task"], reports[0]["build_attempt"]), (1, 1))
        self.assertTrue(reports[0]["pending"])
        self.assertEqual(result["build"]["verdict"], "pass")
        self.assertEqual(result["session"]["completed"], 2)
        self.assertEqual(result["session"]["stop"], "done")

    def test_changed_recipe_while_awaiting_gate(self):
        pin = self.plan("--full")
        original = auto.watch

        def change(*args):
            report = original(*args)
            self.build.spec["suites"][0]["seconds"] += 1
            self.build.save()
            return report

        with patch.object(auto, "watch", change), patch.object(runner, "run") as run:
            with self.assertRaisesRegex(control.Refused, "changed_plan"):
                self.follow(pin, "--full")
            run.assert_not_called()
        self.assertEqual(self.cli.cli("run")["status"], "build")

    def test_unknown_paths_or_no_test_before_start(self):
        for path in ("../src/", "other/missing", ""):
            with self.assertRaises(runner.ReviewError):
                self.plan("--base", self.build.head, "--path", path)
        self.assertFalse(self.cli.messages)

    def test_working_file_cache_requires_an_explicit_plan_before_dispatch(self):
        args = ["--base", self.build.head, "--path", "src/input.txt"]
        owner_calls = self.cli.calls.copy()
        self.build.spec["buildCacheSeconds"] = 600
        self.build.save()
        first = auto.execute(auto.parse([*self.opts, *args]))
        self.assertNotIn("cacheWorkingFiles", first["scope"])
        self.build.spec["cacheWorkingFiles"] = True
        self.build.save()
        changed = auto.execute(auto.parse([*self.opts, *args]))
        self.assertIs(changed["scope"]["cacheWorkingFiles"], True)
        self.assertEqual(changed["scope"]["buildCacheSeconds"], 600)
        self.assertNotIn("cacheWorkingFiles", auto.execute(auto.parse([*self.opts, "--full"]))["scope"])
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(first["scopeSha256"], *args)
        self.assertEqual(self.cli.calls, owner_calls)
        self.assertFalse(self.cli.messages)

    def test_units_require_committed_inputs_before_dispatch(self):
        self.build.spec["build"].update(argv=["/usr/bin/cc"], units=dict(
            sources=["sum.c", "missing.c"], headers=[], cacheSeconds=60))
        self.build.save()
        calls = self.cli.calls.copy()
        with patch.object(runner.sandbox, "toolchain", return_value={"missing": []}), patch.object(
                auto, "watch", side_effect=AssertionError):
            with self.assertRaisesRegex(control.Refused, "local_committed_units_only"):
                self.plan("--base", self.build.fixture.head, "--path", "src/input.txt")
            with self.assertRaisesRegex(runner.ReviewError, "invalid_unit_entry"):
                self.follow("f" * 64, "--full")
        self.assertEqual(self.cli.calls, calls)
        self.assertFalse(self.cli.messages)
        self.assertFalse(self.saved.exists())

    def test_existing_recovery_file_refuses_before_work(self):
        pin = self.plan("--full")
        self.saved.write_text("kept")
        with self.assertRaisesRegex(control.Refused, "occupied_path"):
            self.follow(pin, "--full")
        self.assertEqual(self.saved.read_text(), "kept")
        self.assertFalse(self.cli.messages)

    def prior(self):
        self.output = self.build.repo / "src/input.txt"
        self.unrelated = self.build.repo / "other/half.txt"
        self.unrelated.write_text("unrelated private change")
        return ["--base", self.build.head, "--path", "src/input.txt", "--prior", "other/half.txt"]

    def test_baseline_preflight_uses_the_installed_message_limit(self):
        import configure
        import test_brief
        self.cli.cli("revoke")
        path = self.cli.root / "extended.py"
        row = dict(test_brief.brief(), pipeline="release")
        path.write_bytes(configure.render(4, plan=test_brief.plan(row)))
        path.chmod(0o600)
        self.cli.scope.update(program=str(path))
        self.cli.config.write_text(json.dumps(self.cli.scope))
        self.cli.operator = self.cli.root / "extended"
        self.opts[self.opts.index("--operator")+1] = str(self.cli.operator)
        self.cli.install()
        self.cli.click("approve")
        args = self.prior()
        self.assertEqual(len(self.plan(*args)), 64)
        # A long prior path can still push the complete instruction over 1 KiB.
        with patch.object(auto, "inspect_files", return_value={}):
            with self.assertRaisesRegex(control.Refused, "baseline_message_too_long"):
                self.plan(*args[:-1], "prior/" + "a"*230)
        self.assertFalse(self.cli.messages)

    def test_baseline_requires_unchanged_review_and_clean_output(self):
        args = self.prior()
        pin = self.plan(*args)
        self.unrelated.write_text("different")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.follow(pin, *args)
        for bad in ("src/input.txt", "other/", "x,y", "bad name", "../sibling", "-opt"):
            with self.assertRaisesRegex(control.Refused, "invalid_baseline_paths"):
                self.plan(*args[:-2], "--prior=" + bad)
        self.output.write_text("dirty")
        with self.assertRaisesRegex(control.Refused, "dirty_output"):
            self.plan(*args)
        self.assertFalse(self.cli.messages)

    def test_prior_file_changed_during_work_never_measured(self):
        args = self.prior()
        pin = self.plan(*args)
        original = auto.watch

        def change(*params):
            report = original(*params)
            self.unrelated.write_text("a new edit")
            return report

        with patch.object(auto, "watch", change), patch.object(runner, "run") as run:
            with self.assertRaisesRegex(control.Refused, "changed_baseline"):
                self.follow(pin, *args)
            run.assert_not_called()
        self.assertEqual(self.cli.cli("run")["status"], "build")

    def test_baseline_requires_the_pinned_directory_of_every_recipient(self):
        args = self.prior()
        with patch.object(control.session_host.Host, "__init__", autospec=True,
                          side_effect=self.changed_directory(control.session_host.Host.__init__)):
            with self.assertRaisesRegex(control.Refused, "different_checkout"):
                self.plan(*args)

    def changed_directory(self, init):
        def change(host, *args, **kwargs):
            init(host, *args, **kwargs)
            list(host.targets.values())[-1]["slots"][0]["folder"] = str(self.cli.folder)
        return change

    def test_dirty_output_after_attachment_has_no_send(self):
        args = self.prior()
        pin = self.plan(*args)
        watch = ["watch", *self.opts[1:], *args, "--scope", pin]
        auto.attach(auto.parse(watch), self.cli.cli("status")["generation"])
        self.output.write_text("changed after review")
        with self.assertRaisesRegex(control.Refused, "dirty_output"):
            self.follow(pin, *args)
        self.assertFalse(self.cli.messages)

    def test_change_during_work_blocks_reviewer_dispatch(self):
        args = self.prior()
        pin = self.plan(*args)

        def owner(host, argv, stdin):
            reply = self.cli.owner(argv, stdin)
            if len(self.cli.messages) == 1 and argv[3:4] == ["send"]:
                self.unrelated.write_text("changed during work")
            return reply

        with patch.object(control.session_host.Host, "_run", owner):
            with self.assertRaisesRegex(control.Refused, "changed_baseline"):
                self.follow(pin, *args)
        self.assertEqual(len(self.cli.messages), 1)

    def test_declined_review_holds_before_unscoped_correction(self):
        args = self.prior()
        pin = self.plan(*args)

        def owner(host, argv, stdin):
            reply = self.cli.owner(argv, stdin)
            if len(self.cli.messages) == 2 and argv[3:4] == ["receipt"]:
                return control.encode(dict(status="confirmed", active=True, value=0))
            return reply

        with patch.object(control.session_host.Host, "_run", owner):
            result = self.follow(pin, *args)
        self.assertEqual(len(self.cli.messages), 2)
        self.assertFalse(result["measured"])
        self.assertEqual(result["session"]["held"], [1])

    @test_runner.isolated
    def test_prior_file_named_in_work_and_review_after_lost_reply(self):
        args = self.prior()
        pin = self.plan(*args)
        invoke = control.session_host.channel.Worker.invoke

        def lose(worker, host, method, event):
            result = invoke(worker, host, method, event)
            if method == "notify":
                raise OSError("lost")
            return result

        with patch.object(control.session_host.channel.Worker, "invoke", lose), self.assertRaises(OSError):
            self.follow(pin, *args)
        self.assertFalse(self.cli.messages)
        original = auto.watch

        def change(*params):
            report = original(*params)
            self.output.write_bytes(b"43")
            return report

        with patch.object(auto, "watch", change):
            result = self.follow(pin, *args)
        self.assertEqual(result["build"]["selected"], 1)
        self.assertEqual(result["session"]["stop"], "build_failed")
        with control.closing(control.session_host.Host(self.cli.operator, cli="/usr/bin/false")) as host:
            rows = host.db.execute("SELECT body FROM effects WHERE op='send' ORDER BY seq").fetchall()
            self.assertEqual(len(rows), 2)
            for row in rows:
                text = json.loads(row[0])["text"]
                self.assertIn("only src/input.txt. Prior edits at approval in other/half.txt.", text)
                self.assertNotIn("private change", text)

    @test_runner.isolated
    def test_lost_build_response_after_gate_can_be_queried(self):
        pin = self.plan("--full")
        notify = control.session_host.Host.notify

        def lose(host, request, payload):
            self.assertEqual(self.saved.stat().st_mode & 0o777, 0o600)
            self.assertEqual(self.saved.read_text().strip(), payload.split()[0])
            notify(host, request, payload)
            raise OSError("lost")

        with patch.object(control.session_host.Host, "notify", lose), self.assertRaises(OSError):
            self.follow(pin, "--full")
        result = runner.status(self.cli.operator, self.saved.read_text().strip())
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["receipt"]["verdict"], "pass")

    def pool(self):
        pool = self.cli.root / "shared"
        pool.mkdir(mode=0o700)
        (pool / "capacity").write_bytes(b"2\n")
        (pool / "capacity").chmod(0o600)
        return str(pool)

    @test_runner.isolated
    def test_deadline_during_artifact_lookup_leaves_no_reservation(self):
        self.build.spec.update(buildCacheSeconds=600, cacheWorkingFiles=True)
        self.build.save()
        args = ["--base", self.build.head, "--path", "check.py"]
        pin = self.plan(*args)
        (self.build.repo / "check.py").write_bytes(test_runner.CHECK + b"\n")
        lookup = runner._build_offer

        def delayed(db, scope):
            result = lookup(db, scope)
            if db.in_transaction and self.saved.exists():
                self.assertIs(scope["cacheWorkingFiles"], True)
                clock.time.return_value = int(self.opts[self.opts.index("--until") + 1])
            return result

        with patch.object(runner, "time", wraps=time) as clock, patch.object(runner, "_build_offer", delayed), \
                patch.object(runner.sandbox, "execute", wraps=runner.sandbox.execute) as commands:
            with self.assertRaisesRegex(runner.ReviewError, "deadline"):
                self.follow(pin, *args)
            self.assertFalse(any(len(c.args) > 2 for c in commands.call_args_list))
        ticket = self.saved.read_text().strip()
        self.assertEqual(runner.status(self.cli.operator, ticket), {"status": "missing"})
        self.assertEqual(self.cli.cli("run")["status"], "build")

    @test_runner.isolated
    def test_revoke_after_queue_wait_stops_before_reservation(self):
        args = ["--full", "--pool", self.pool()]
        pin = self.plan(*args)
        original = runner.slots

        @contextmanager
        def acquire(*a, **kw):
            with original(*a, **kw) as lease:
                self.cli.cli("revoke")
                yield lease

        with patch.object(runner, "slots", acquire), patch.object(runner, "_reserve") as reserve:
            with self.assertRaises((runner.ReviewError, control.Refused)):
                self.follow(pin, *args)
            reserve.assert_not_called()
        self.assertEqual(self.cli.cli("status")["status"], "revoked")

    @test_runner.isolated
    def test_new_change_in_allowed_directory_during_wait(self):
        (self.build.repo / "src/second").write_text("initial")
        self.build.commit()
        self.opts[self.opts.index("--head") + 1] = self.build.head
        args = ["--base", self.build.head, "--path", "src/", "--pool", self.pool()]
        pin = self.plan(*args)
        (self.build.repo / "src/input.txt").write_text("43")
        original = runner.slots

        @contextmanager
        def acquire(*a, **kw):
            with original(*a, **kw) as lease:
                (self.build.repo / "src/second").write_text("another change")
                yield lease

        with patch.object(runner, "slots", acquire), patch.object(runner, "_reserve") as reserve:
            with self.assertRaises((runner.ReviewError, control.Refused)):
                self.follow(pin, *args)
            reserve.assert_not_called()
        self.assertEqual(self.cli.cli("run")["status"], "build")

    @test_runner.isolated
    def test_full_build_lead_and_no_second_build(self):
        pin = self.plan("--full")
        result = self.follow(pin, "--full")
        self.assertEqual(result["session"]["stop"], "done")
        self.assertEqual(result["build"]["verdict"], "pass")
        self.assertEqual(result["build"]["suites"], 2)
        self.assertEqual(len(self.cli.messages), 3)
        self.assertNotIn("ticket", str(result))
        with self.assertRaises(control.Refused):
            self.follow(pin, "--full")
        self.assertEqual(len(self.cli.messages), 3)

    @test_runner.isolated
    def test_changes_after_plan_and_unrelated_broken_file(self):
        args = ["--base", self.build.head, "--path", "src/", "--pool", self.pool(), "--slots", "2"]
        pin = self.plan(*args)
        (self.build.repo / "other/half.txt").write_bytes(b"unfinished")
        (self.build.repo / "src/input.txt").write_bytes(b"43")
        result = self.follow(pin, *args)
        self.assertEqual(result["session"]["stop"], "build_failed")
        self.assertEqual(result["build"]["selected"], 1)
        self.assertEqual(result["build"]["suites"], 1)
        self.assertEqual(len(self.cli.messages), 2)
        # No authority to measure another attempt after a failed build.
        with self.assertRaisesRegex(control.Refused, "inactive_attempt"):
            self.follow(pin, *args)
