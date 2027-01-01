"""One native approval, two measured Builds and a separately driven desktop."""
from contextlib import contextmanager
import json
import unittest
from unittest.mock import patch

import series
import test_tool as companion

manager = companion.installed.manager
runner = companion.runner
tool = companion.tool


@companion.installed.installed_tools
class BuildSeries(unittest.TestCase):
    @contextmanager
    def team(self, count=2):
        self.console = companion.Companion()
        titles = ["Package client", "Package server", "Package manual", "Package tools", "Package examples"]
        tasks = [companion.test_new_team.task(title, owner=3 if i else 2, pipeline="release")
                 for i, title in enumerate(titles[:count])]
        plan = dict(companion.test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"],
                    phases=[dict(name="Client", barrier=True, tasks=tasks[:1]),
                            dict(name="Other packages", barrier=False, tasks=tasks[1:])])
        with self.console.team("series", companion.configure.render(4, plan=plan)) as f:
            f.tick()
            self.console.check(self.console.review(self.console.request("attach"))[0], "done")
            yield f

    def request(self, pairs="1:1 2:1"):
        f = self.console.fixture
        return self.console.request("series", repo=str(f.repo), head=f.fixture.head,
                                    recipe=str(f.fixture.recipe), pairs=pairs)

    def finish_work(self, f):
        f.click("approve")
        f.run_until("build")
        f.click("phases")
        f.click("select", "2")
        f.click("approve")
        # A released task still has to finish Work before its commit can be reviewed.
        self.assertIn("Work", self.console.check(self.request(), "refused")["message"])
        with manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
            for _ in range(32):
                f.tick()
                with host._lock(), tool.console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                    tasks = db.execute("SELECT data FROM task ORDER BY number LIMIT 5")
                    if all(json.loads(data)["index"] >= 1 for data, in tasks):
                        return
        self.fail("Parallel Work did not finish while the first Build gate was pending")

    def approve(self, f, pairs="1:1 2:1"):
        self.finish_work(f)
        request = self.request(pairs)
        review = tool.handle(request)
        self.assertEqual(review["status"], "review", review)
        self.assertIs(review["unapplied"], True)
        return dict(request, expect=review["scopeSha256"])

    def run_series(self, apply, tick, *, status="done"):
        # A series must release the journal between attempts. All owner
        # traffic and role assignments must come from the desktop ticks.
        f = self.console.fixture
        calls = f.case.calls.copy()

        def desktop():
            self.assertLessEqual(wait.call_count, 32)
            self.assertEqual(f.case.calls, calls)
            tick()
            calls[:] = f.case.calls

        with patch.object(series, "_wait", side_effect=desktop) as wait, \
                patch.object(manager._ToolJournal, "step", side_effect=AssertionError) as step, \
                patch.object(manager._ToolJournal, "pump", side_effect=AssertionError) as pump:
            reply = tool.handle(apply)
        step.assert_not_called()
        pump.assert_not_called()
        self.assertEqual(reply["status"], status, reply)
        self.assertTrue(1 <= wait.call_count <= 32)
        self.assertEqual(f.case.calls, calls)
        return reply["message"].lower()

    def check_builds(self, f, apply, passed):
        with manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
            with host._lock(), tool.console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                builds = db.execute("SELECT task,ordinal,state,ticket,evidence FROM stage_run "
                                    "WHERE kind='build' ORDER BY task LIMIT 3").fetchall()
                self.assertEqual(len(builds), 2)
                self.assertNotEqual(builds[0][3], builds[1][3])
                for number, (task, attempt, state, ticket, evidence) in enumerate(builds, 1):
                    self.assertEqual((task, attempt), (number, 1))
                    result = runner._read_result(host.db, ticket)
                    if number > passed:
                        self.assertEqual((state, evidence, result["status"]), ("gate", None, "missing"))
                        continue
                    self.assertEqual((state, evidence), ("passed", result["evidenceSha256"]))
                    self.assertEqual((result["status"], result["receipt"]["verdict"]), ("applied", "pass"))
                    scope = result["scope"]
                    self.assertEqual((scope["task"], scope["attempt"]), (number, 1))
                    self.assertTrue(scope["full"] and scope["fresh"])
                    self.assertEqual(scope["source"]["head"], f.fixture.head)
                for table in ("whitewh_runs", "whitewh_receipts"):
                    saved = host.db.execute(f"SELECT ticket FROM {table} LIMIT 3")
                    self.assertCountEqual([ticket for ticket, in saved], [row[3] for row in builds[:passed]])
                uses = host.db.execute("SELECT generation,task,attempt,ticket,review "
                                       "FROM whitewh_series ORDER BY task LIMIT 3")
                self.assertEqual([tuple(row) for row in uses], [
                    (host.generation, task, attempt, ticket, apply["expect"])
                    for task, attempt, _, ticket, _ in builds[:passed]])

    def test_one_review_runs_only_the_two_named_attempts_once(self):
        with self.team() as f:
            apply = self.approve(f)
            review = companion.invoke(self.request())
            self.assertEqual(review["scopeSha256"], apply["expect"])
            for secret in [*f.case.secrets, "ticket", str(f.registry)]:
                self.assertNotIn(secret, str(review))
            rows = {r["label"]: r["value"] for r in review["review"]}
            self.assertEqual(rows["Task #1, attempt 1"], "Package client")
            self.assertEqual(rows["Task #2, attempt 1"], "Package server")
            self.assertEqual(rows["Commit"], f.fixture.head)
            self.assertEqual(rows["Recipe SHA-256"], runner._sha(f.fixture.recipe.read_bytes()))
            self.assertIn("Pause", rows["Approval expires"])
            before = len(f.case.messages)
            with patch.object(runner, "_measure", wraps=runner._measure) as measure:
                message = self.run_series(apply, f.tick)
            self.assertGreater(len(f.case.messages), before)
            self.assertEqual(measure.call_count, 2)
            self.assertIn("2", message)
            self.assertIn("passed", message)
            self.console.check(apply, "refused")
            self.check_builds(f, apply, 2)

    def test_pause_and_resume_recipe_edit_or_unlisted_gate_between_polls_stops_the_series(self):
        for change in ("pause", "recipe", "unlisted gate"):
            with self.subTest(change=change), self.team(3) as f:
                apply = self.approve(f, "1:1 3:1" if change == "unlisted gate" else "1:1 2:1")

                def advance():
                    if change == "pause":
                        f.click("pause")
                        f.click("resume")
                    elif change == "recipe":
                        f.fixture.spec["build"]["seconds"] += 1
                        f.fixture.save()
                    f.run_until("build")

                with patch.object(runner, "_measure", wraps=runner._measure) as measure:
                    self.assertIn("stopped", self.run_series(apply, advance))
                self.assertEqual(measure.call_count, 1)
                self.console.check(apply, "refused")
                self.check_builds(f, apply, 1)

    def test_approval_is_bound_to_the_recipe_active_generation_and_access_deadline(self):
        with self.team() as f:
            apply = self.approve(f)
            self.console.check(dict(apply, generation="0"*32), "refused")
            self.console.check(dict(apply, digest="0"*64), "refused")
            f.fixture.spec["build"]["seconds"] += 1
            f.fixture.save()
            self.console.check(apply, "refused")
            changed = tool.handle(self.request())
            self.assertNotEqual(changed["scopeSha256"], apply["expect"])
            before_renewal = dict(apply, expect=changed["scopeSha256"])
            self.console.renew()
            self.console.check(before_renewal, "refused")
            active = tool.handle(self.request())
            self.assertNotEqual(active["scopeSha256"], before_renewal["expect"])
            with manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                with host._lock():
                    root = host.root
                    ticket = tool.console_gate._pending(host)[0]["ticket"]
            f.dispatch("disable", id=f.name, generation=f.row["generation"])
            self.console.check(dict(apply, expect=active["scopeSha256"]), "refused")
            self.assertEqual(runner.status(root, ticket)["status"], "missing")

    def test_only_two_to_four_distinct_exact_attempts_including_the_pending_gate(self):
        with self.team(5) as f:
            apply = self.approve(f)
            four = tool.handle(self.request("1:1 2:1 3:1 4:1"))
            self.assertNotEqual(four["scopeSha256"], apply["expect"])
            for pairs in ("1:1", "1:1 2:1 3:1 4:1 5:1", "2:1 3:1", "1:1 1:1", "1:2 2:1", "1:1 2:2",
                          "1:1 6:1", "1:1 02:1", "1:1,2:1", "1:1  2:1"):
                with self.subTest(pairs=pairs):
                    self.console.check(self.request(pairs), "refused")
            self.console.check(dict(self.request("1:1 3:1"), expect=apply["expect"]), "refused")
            self.assertEqual(tool.handle(self.request())["scopeSha256"], apply["expect"])
            # Each individual recipe is valid. Four would exceed the 30-minute window.
            f.fixture.spec["build"]["seconds"] = 300
            f.fixture.spec["suites"][0]["seconds"] = 300
            f.fixture.save()
            self.assertEqual(tool.handle(self.request())["status"], "review")
            self.console.check(self.request("1:1 2:1 3:1 4:1"), "refused")

    def test_no_series_authority_for_land_or_command_pipelines(self):
        with self.team(3) as f:
            f.click("designer")
            f.click("catalog")
            f.click("publication", "publish")
            f.click("home")
            for key in ("designer", "catalog", "builder"):
                f.click(key)
            f.click("append-gate", "command")
            f.click("save", "preflight")
            f.click("home")
            for task, pipeline in (("2", "publish"), ("3", "preflight")):
                f.click("open", task)
                f.click("pipeline", pipeline)
                f.click("home")
            f.click("phases")
            f.click("select", "1")
            self.finish_work(f)
            self.console.check(self.request("1:1 2:1"), "refused")
            self.console.check(self.request("1:1 3:1"), "refused")
            self.assertIn("task #1", self.console.review(self.console.build())[1]["Action"])

    def test_failed_probe_can_be_reviewed_again_but_interrupted_measurement_cannot(self):
        with self.team() as f:
            apply = self.approve(f)
            with patch.object(runner.backend(), "execute", side_effect=runner.ReviewError("sandbox_unavailable")):
                self.assertEqual(tool.handle(apply)["status"], "refused")
            self.assertEqual(f.status("build")["status"], "missing")
            self.assertEqual(tool.handle(self.request())["scopeSha256"], apply["expect"])
            with patch.object(runner, "_measure", side_effect=TimeoutError) as measure, \
                    patch.object(series, "_wait", side_effect=AssertionError) as wait:
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            measure.assert_called_once()
            wait.assert_not_called()
            self.console.check(apply, "refused")
            self.console.check(self.request(), "refused")
            self.assertEqual(f.status("build")["status"], "unconfirmed")

    def test_failed_suite_records_one_failed_verdict_and_stops_before_the_second_build(self):
        with self.team() as f:
            f.fixture.spec["suites"][0]["stdoutSha256"] = "0"*64
            f.fixture.save()
            apply = self.approve(f)
            with patch.object(runner, "_measure", wraps=runner._measure) as measure, \
                    patch.object(series, "_wait", side_effect=AssertionError) as wait:
                reply = tool.handle(apply)
            measure.assert_called_once()
            wait.assert_not_called()
            self.assertEqual(reply["status"], "done")
            self.assertIn("stopped", reply["message"])
            self.assertIn("0 of 2 passed", reply["message"])
            result = f.status("build")
            self.assertEqual((result["status"], result["scope"]["verdict"]), ("applied", "fail"))
            self.console.check(apply, "refused")

    def test_interruption_during_second_build_preserves_first_result_without_replay(self):
        with self.team() as f:
            apply = self.approve(f)
            measure = runner._measure
            measured = []

            def interrupt(host, job, gate, *args):
                measured.append(gate["task"])
                if gate["task"] == 2:
                    raise TimeoutError
                return measure(host, job, gate, *args)

            with patch.object(runner, "_measure", interrupt):
                self.run_series(apply, f.tick, status="unknown")
            self.assertEqual(measured, [1, 2])
            self.console.check(apply, "refused")
            self.console.check(self.request(), "refused")
            self.console.check(self.console.build(), "refused")
            first = f.status("build")
            self.assertEqual((first["status"], first["scope"]["verdict"]), ("applied", "pass"))
            second = self.console.request("status", stage="build", task="2", attempt="1")
            self.assertIn("Do not repeat", self.console.check(second, "done")["message"])

    def test_pause_between_probe_and_reservation_rejects_the_second_attempt(self):
        with self.team() as f:
            apply = self.approve(f)
            reserve = runner._reserve

            def pause(host, scope, *args, **kwargs):
                if scope["task"] == 2:
                    f.click("pause")
                    f.click("resume")
                return reserve(host, scope, *args, **kwargs)

            with patch.object(runner, "_reserve", side_effect=pause):
                message = self.run_series(apply, f.tick)
            self.assertIn("paused", message)
            self.assertIn("1 of 2 passed", message)
            self.check_builds(f, apply, 1)

    def test_last_deadline_check_rolls_back_the_approval_use_and_the_build(self):
        with self.team() as f:
            apply = self.approve(f)
            reserve = runner._reserve

            def expire(host, scope, *args, **kwargs):
                if scope["task"] == 2:
                    kwargs["deadline"] = (0, 0)
                return reserve(host, scope, *args, **kwargs)

            with patch.object(runner, "_reserve", side_effect=expire):
                message = self.run_series(apply, f.tick)
            self.assertIn("approval window ended", message)
            self.check_builds(f, apply, 1)

    def test_expiry_by_either_clock_or_disable_ends_the_wait(self):
        for stop in ("wall", "elapsed", "disable"):
            with self.subTest(stop=stop), self.team() as f:
                apply = self.approve(f)
                wall, elapsed = series.time.time, series.time.monotonic

                def stop_after_first():
                    f.run_until("build")
                    if stop == "disable":
                        f.dispatch("disable", id=f.name, generation=f.row["generation"])
                    elif stop == "wall":
                        clock.time.side_effect = lambda: wall() + series.WINDOW + 1
                    else:
                        clock.monotonic.side_effect = lambda: elapsed() + series.WINDOW + 1

                with patch.object(series, "time") as clock, patch.object(runner, "_measure",
                                                                          wraps=runner._measure) as measure:
                    clock.time.side_effect, clock.monotonic.side_effect = wall, elapsed
                    message = self.run_series(apply, stop_after_first)
                measure.assert_called_once()
                self.assertIn("1 of 2 passed", message)
                if stop != "disable":
                    self.assertIn("approval window ended", message)
                    self.check_builds(f, apply, 1)
