"""The five WhiteWh guide scenarios, using only private fixtures and scripted owners."""

import json
import os
from pathlib import Path
import sys
import time
import unittest
from unittest.mock import patch

import auto
import control
import intake
import integration
import runner
import selection
import test_control
import test_whitewh
from provider_build import fixture


isolated = unittest.skipUnless(sys.platform == "linux" and os.getenv("ZERUS_TEST_BWRAP") == "1",
                              "Opt in to the Linux Bubblewrap worker with ZERUS_TEST_BWRAP=1")


class Writers(unittest.TestCase):
    def test_docs_or_research_team(self):
        team = test_whitewh.WhiteWh()
        self.addCleanup(team.doCleanups)
        team.setUp()
        click, owner = team.click, team.owner
        click("designer")
        click("members")
        for name in ("2 Researcher", "3 Editor", "4 Peer"):
            click("role", name)
        for pool in ("research 2", "editing 3", "peer 4"):
            click("pool", pool)
        click("default-role", "research")
        click("home")
        click("add", "Summarize source material")
        click("open", "1")
        click("criteria", "Cite two sources")
        click("settings")
        click("routing")
        click("stage", "review research", status="refused")
        click("stage", "review peer")
        click("home")
        click("add", "[1] Edit the report")
        click("open", "2")
        click("pipeline", "check")
        click("settings")
        click("routing")
        click("work-role", "editing")
        click("home")
        owner.votes["review-1-1"] = 3
        owner.hold.add("review-1-2")
        click("approve")
        result = team.until(lambda r: "review-1-2" in r["pending"])
        self.assertEqual((result["completed"], result["returns"]), (0, 1))
        self.assertNotIn("work-2-1", owner.requests)
        self.assertIn("Cite two sources", owner.requests["review-1-1"]["text"])
        self.assertIn("incomplete work", owner.requests["work-1-2"]["text"])
        owner.replies["review-1-2"]["result"] = 1
        self.assertEqual(team.state("done")["completed"], 2)
        sends = [(key, owner.handles.index(req["session"]) + 1) for key, req in owner.requests.items()
                 if req["op"] == "send"]
        self.assertEqual(sends, [("work-1-1", 2), ("review-1-1", 4), ("work-1-2", 2),
                                 ("review-1-2", 4), ("work-2-1", 3), ("lead-2-1", 1)])


@isolated
class Operator(unittest.TestCase):
    """Run the actual worker. Only the owner CLI transport and poll delay are scripted."""

    def setUp(self):
        self.case = test_control.Control()
        self.addCleanup(self.case.doCleanups)
        self.case.setUp()
        self.click = self.case.click
        self.cli = self.case.cli
        wait = patch.object(control, "wait_cycle", return_value=None)
        wait.start()
        self.addCleanup(wait.stop)

    def install(self, folders):
        self.assertEqual(len(folders), 4)
        for target, folder in zip(self.case.scope["targets"], folders):
            target["slots"][0]["folder"] = str(folder)
        self.case.config.write_text(json.dumps(self.case.scope))
        self.case.install()
        self.host = control.session_host.Host(self.case.operator, cli="/usr/bin/false")
        self.addCleanup(self.host.close)

    def watch(self, state):
        result = self.cli("watch", "--seconds", 40, "--until-done")
        self.assertEqual(result["status"], state)
        self.assertEqual(result["stop"], "done" if state == "done" else "gate")
        return result

    def slots(self):
        return [int(name.rsplit("member", 1)[1]) for name in self.case.messages]

    def prompts(self):
        rows = self.host.db.execute("SELECT body FROM effects WHERE op='send' ORDER BY seq LIMIT 16")
        return [json.loads(row[0])["text"] for row in rows]


class Stream(Operator):
    def test_long_stream_in_free_plan_mode(self):
        self.install([self.case.folder] * 4)
        click = self.click
        click("phases")
        click("mode")
        click("auto", "1")
        click("home")
        click("auto-add", "Prepare routine status report")
        review = intake.plan(self.host, ["Check queue depth", "Inspect error counters"], 1, int(time.time()) + 90)
        monitor = intake.Watch(self.host, review)
        incident = dict(key=monitor.key, request=test_whitewh.token())
        self.assertEqual(monitor.submit(dict(incident, title="Replace the plan"))["status"], "refused")
        self.assertEqual(monitor.submit(dict(incident, key="0" * 64))["status"], "refused")
        for _ in range(2):
            self.assertEqual(monitor.submit(incident), {"status": "applied"})
        self.assertEqual(monitor.submit(dict(incident, request=test_whitewh.token())), {"status": "limit"})
        self.assertFalse(self.case.messages)
        with patch.object(time, "sleep", return_value=None):
            report = self.cli("run", "--steps", 32)
        self.assertEqual((report["status"], report["total"], report["completed"]), ("open", 3, 3))
        prompts = self.prompts()
        self.assertIn("Check queue depth", prompts[0])
        self.assertEqual(len(prompts), 6)
        click("append", "Close the incident")
        click("phases")
        click("close")
        self.assertEqual(self.watch("done")["completed"], 4)
        with self.assertRaisesRegex(runner.ReviewError, "need_open_free_phase"):
            intake.plan(self.host, "Late incident", 1, int(time.time()) + 90)


@unittest.skipUnless(all(Path(p).is_file() for p in ("/usr/bin/git", "/usr/bin/cc")), "Linux Git and C compiler")
class Builds(Operator):
    def setUp(self):
        super().setUp()
        sample = fixture()
        self.repo = sample.__enter__().checkout
        self.addCleanup(sample.__exit__, None, None, None)
        self.base = integration.tracked(self.repo, "refs/heads/base")
        self.head = integration.tracked(self.repo, "refs/heads/candidate")
        self.recipe = self.case.root / "recipe.json"
        self.spec = dict(version=1, cacheSeconds=0, build=dict(
            argv=["/usr/bin/cc", "sum.c", "-o", "/tmp/program"], output="program", seconds=15,
            memoryMiB=512), suites=[
                dict(name=name, paths=[path], argv=["/artifact"], seconds=5, memoryMiB=128,
                     stdoutSha256=runner._sha(b"9455\n"))
                for name, path in (("unit", "sum.c"), ("smoke", "docs/"))])
        self.save()

    def save(self):
        self.recipe.write_bytes(runner.canonical(self.spec))
        self.recipe.chmod(0o600)

    def area(self, key):
        args = (self.repo, "refs/heads/candidate", self.case.root, key)
        review = integration.area(*args)
        created = integration.area(*args, create=review["scopeSha256"])
        self.assertEqual(created["status"], "created")
        return self.case.root / key

    def measured_code(self):
        # Preserve the three code stages, inserting a mandatory operator Build before Lead.
        click = self.click
        for action in ("designer", "catalog", "builder", "append-review", "append-test"):
            click(action)
        click("append-gate", "build")
        click("append-lead")
        click("save", "measured")
        click("default", "measured")
        click("home")

    def gate(self, task=1, attempt=1):
        report = self.watch("build")
        self.assertEqual((report["build_task"], report["build_attempt"]), (task, attempt))
        self.click("workflow")
        self.click("waiting")
        path = self.case.root / f"build-{task}-{attempt}"
        frame = self.cli("view", "--build-file", path)
        ticket = path.read_text().strip()
        self.assertNotIn(ticket, str(frame))
        self.click("home")
        return ticket

    def measure(self, job):
        review = runner.plan(self.host, job)
        result = runner.run(self.host, job, review["scopeSha256"])
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["scope"], review["scope"])
        return result

    def test_feature_in_git_worktrees(self):
        folders = [self.area(key) for key in ("lead", "task-a", "task-b", "peer")]
        self.install(folders)
        self.measured_code()
        self.click("add", "Measure the candidate compiler output")
        self.click("add", "[1] Check the candidate in task B")
        self.click("add", "[2] Recheck the same commit in task A")
        self.click("approve")
        first = runner.Job(self.gate(), folders[1], self.head, self.recipe, base=self.base)
        self.assertEqual(self.slots(), [2, 4, 3])
        suite = self.spec["suites"][0]
        suite["paths"] = ["other/"]
        self.save()
        with self.assertRaisesRegex(runner.ReviewError, "unmapped_change"):
            runner.plan(self.host, first)
        self.assertEqual(self.cli("run")["completed"], 0)
        suite["paths"] = ["sum.c"]
        self.save()
        initial = self.measure(first)
        self.assertEqual([s["name"] for s in initial["receipt"]["steps"]], ["build", "unit"])
        self.spec["build"]["sha256"] = initial["receipt"]["artifactSha256"]
        self.spec["buildCacheSeconds"] = 600
        self.save()
        second = runner.Job(self.gate(2), folders[2], self.head, self.recipe, base=self.base)
        built = self.measure(second)
        self.assertIsNone(built["scope"]["buildReuse"])
        third = runner.Job(self.gate(3), folders[1], self.head, self.recipe, base=self.base)
        reused = self.measure(third)
        self.assertNotEqual(built["scope"]["source"]["checkout"], reused["scope"]["source"]["checkout"])
        self.assertEqual(reused["scope"]["buildReuse"]["ticket"], second.ticket)
        self.assertEqual([s["state"] for s in reused["receipt"]["steps"]], ["reused", "passed"])
        self.assertEqual(self.watch("done")["completed"], 3)
        self.assertEqual(self.slots(), [2, 4, 3, 1, 3, 4, 2, 1, 2, 4, 3, 1])

    def test_game_in_one_shared_folder(self):
        # The checked-in file is valid. Its incomplete working version breaks a direct build.
        header = self.repo / "asset.h"
        code = self.repo / "sum.c"
        header.write_text("#define LIMIT 30\n")
        runner.git(self.repo, "add", "asset.h")
        runner.git(self.repo, "commit", "-m", "Shared game fixture")
        head = runner.git(self.repo, "rev-parse", "HEAD").decode().strip()
        header.write_text("#error incomplete asset\n")
        source = code.read_text()

        def options_for(task, output):
            return self.case.args("plan", "--repo", self.repo, "--head", head, "--recipe", self.recipe,
                                  "--base", head, "--path", "sum.c", "--prior", "asset.h",
                                  "--task", task, "--attempt", 1, "--until", int(time.time()) + 240,
                                  "--build-file", output)

        def follow(options, scope):
            sent = len(self.case.messages)

            def dispatch(args, body):
                reply = self.case.owner(args, body)
                if args[3:4] == ["send"] and len(self.case.messages) == sent + 1:
                    code.write_text('#include "asset.h"\n' + source.replace("<= 30", "<= LIMIT"))
                return reply

            with patch.object(control.session_host.Host, "_run", side_effect=dispatch):
                return auto.execute(auto.parse(["watch", *options[1:], "--scope", scope]))

        self.install([self.repo] * 4)
        self.measured_code()
        self.click("add", "Use the asset limit")
        self.click("approve")
        ticket_file = self.case.root / "shared-build"
        options = options_for(1, ticket_file)
        first = auto.execute(auto.parse(options))
        self.assertNotIn("cacheWorkingFiles", first["scope"])
        pin = first["scopeSha256"]
        header.write_text("#error another draft\n")
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            auto.execute(auto.parse(["watch", *options[1:], "--scope", pin]))
        self.assertFalse(self.case.messages)
        header.write_text("#error incomplete asset\n")
        # Restoring the bytes also changed the file identity used for review.
        refreshed = auto.execute(auto.parse(options))["scopeSha256"]
        self.assertNotEqual(refreshed, pin)
        result = follow(options, refreshed)
        self.assertEqual(result["session"]["stop"], "done")
        self.assertEqual(result["build"]["verdict"], "pass")
        self.assertEqual((result["build"]["selected"], result["build"]["suites"]), (1, 1))
        self.assertEqual(self.slots(), [2, 4, 3, 1])
        for prompt in self.prompts():
            self.assertIn("sum.c. Prior edits at approval in asset.h. Preserve them.", prompt)
            self.assertNotIn("#error incomplete asset", prompt)
        self.assertEqual(header.read_text(), "#error incomplete asset\n")
        self.assertIn("<= LIMIT", code.read_text())
        self.assertEqual(runner.git(self.repo, "show", ":sum.c"), source.encode())

        # Pin the measured artifact. The new suite also checks the actual
        # snapshot header every time, including on an artifact cache hit.
        original = runner.status(self.case.operator, ticket_file.read_text().strip())
        self.spec["build"]["sha256"] = original["receipt"]["artifactSha256"]
        self.spec.update(cacheWorkingFiles=True, buildCacheSeconds=600)
        self.spec["suites"].append(dict(
            name="asset-limit", paths=["sum.c"], seconds=5, memoryMiB=128,
            argv=["/usr/bin/python3", "-ISB", "-c", "with open('asset.h') as f: print(f.read(), end='')"],
            stdoutSha256=runner._sha(b"#define LIMIT 30\n")))
        self.save()
        self.click("phases")
        self.click("extend", "Recheck the shared game")
        self.click("add", "Build the selected game changes")
        self.click("approve")
        ticket = self.gate(2)
        files = selection.select(self.repo, head, ["sum.c"])
        self.assertEqual(files, ["sum.c"])
        built = self.measure(runner.Job(ticket, self.repo, head, self.recipe, base=head, files=tuple(files)))
        self.assertIs(built["scope"]["cacheWorkingFiles"], True)
        self.assertIsNone(built["scope"]["buildReuse"])
        self.assertEqual(built["scope"]["selection"], original["scope"]["selection"])
        self.assertEqual([s["state"] for s in built["receipt"]["steps"]], ["passed"] * 3)
        self.assertEqual(self.watch("done")["completed"], 2)

        # A new --prior review needs clean outputs. The next Work recreates
        # the same selected bytes while the unrelated draft stays untouched.
        code.write_text(source)
        self.click("phases")
        self.click("extend", "Reproduce the game build")
        self.click("add", "Apply the same asset limit")
        self.click("approve")
        next_file = self.case.root / "shared-recheck"
        options = options_for(3, next_file)
        plan = auto.execute(auto.parse(options))
        self.assertIs(plan["scope"]["cacheWorkingFiles"], True)
        self.assertEqual(plan["scope"]["buildCacheSeconds"], 600)
        with patch.object(runner.sandbox, "execute", wraps=runner.sandbox.execute) as execute:
            result = follow(options, plan["scopeSha256"])
        self.assertEqual(result["session"]["stop"], "done")
        self.assertIs(result["build"]["buildReused"], True)
        self.assertEqual(result["build"]["verdict"], "pass")
        self.assertEqual((result["build"]["selected"], result["build"]["suites"]), (1, 2))
        calls = [c.args[2].get("name", "build") for c in execute.call_args_list if len(c.args) > 2]
        self.assertEqual(calls, ["unit", "asset-limit"])
        hit = runner.status(self.case.operator, next_file.read_text().strip())
        self.assertIsNone(hit["scope"]["reuse"])
        self.assertEqual(hit["scope"]["snapshotSha256"], original["scope"]["snapshotSha256"])
        self.assertEqual(hit["receipt"]["artifactSha256"], self.spec["build"]["sha256"])
        self.assertEqual(hit["scope"]["buildReuse"]["ticket"], ticket)
        self.assertEqual(hit["scope"]["buildReuse"]["evidenceSha256"], built["evidenceSha256"])
        self.assertEqual([s["state"] for s in hit["receipt"]["steps"]], ["reused", "passed", "passed"])
        self.assertEqual(header.read_text(), "#error incomplete asset\n")
        self.assertIn("<= LIMIT", code.read_text())
        self.assertEqual(runner.git(self.repo, "show", ":sum.c"), source.encode())

    def test_two_workers_build_distinct_selections_in_one_dirty_folder(self):
        source = self.repo / "sum.c"
        header = self.repo / "asset.h"
        program = ('#include <stdio.h>\n#include "asset.h"\n'
                   'int main(void) { printf("%d\\n", VALUE); return 0; }\n')
        source.write_text(program)
        header.write_text("#define VALUE 5\n")
        runner.git(self.repo, "add", "sum.c", "asset.h")
        runner.git(self.repo, "commit", "-m", "Shared baseline")
        head = runner.git(self.repo, "rev-parse", "HEAD").decode().strip()
        self.install([self.repo] * 4)
        self.measured_code()
        snapshots = []
        for task, selected, draft, change, expected in (
                (1, source, header, program.replace("VALUE", "VALUE + 1"), b"6\n"),
                (2, header, source, "#define VALUE 7\n", b"7\n")):
            if task == 2:
                self.click("phases")
                self.click("extend", "Other worker")
            self.click("add", "Change " + selected.name)
            self.click("approve")
            ticket = self.gate(task)
            selected.write_text(change)
            draft.write_text("#error unfinished by the other worker\n")
            self.spec["suites"] = [dict(name="value", paths=[selected.name], argv=["/artifact"],
                                        seconds=5, memoryMiB=128, stdoutSha256=runner._sha(expected))]
            self.save()
            files = selection.select(self.repo, head, [selected.name])
            result = self.measure(runner.Job(ticket, self.repo, head, self.recipe, base=head, files=tuple(files)))
            self.assertEqual([step["state"] for step in result["receipt"]["steps"]], ["passed", "passed"])
            self.assertEqual(result["scope"]["selected"], 1)
            snapshots.append(result["scope"]["snapshotSha256"])
            self.assertEqual(self.watch("done")["completed"], task)
            self.assertEqual(selected.read_text(), change)
            self.assertEqual(draft.read_text(), "#error unfinished by the other worker\n")
        self.assertNotEqual(*snapshots)
        self.assertEqual(self.slots(), [2, 4, 3, 1, 3, 4, 2, 1])
        self.assertEqual(runner.git(self.repo, "show", ":sum.c"), program.encode())
        self.assertEqual(runner.git(self.repo, "show", ":asset.h"), b"#define VALUE 5\n")

    def test_release_with_a_full_run(self):
        repo = self.area("task-release")
        self.install([repo] * 4)
        runner.git(self.repo, "branch", "integration", self.base)
        target = "refs/heads/integration"
        click = self.click
        click("designer")
        click("catalog")
        click("publication", "publish")
        click("home")
        click("add", "Ship the reviewed candidate")
        click("open", "1")
        click("pipeline", "publish")
        click("home")
        click("approve")
        first = self.gate()
        with self.assertRaisesRegex(runner.ReviewError, "need_full_committed_run"):
            runner.plan(self.host, runner.Job(first, repo, self.head, self.recipe, base=self.base))
        # The unchanged binary passes the unit suite but lacks the version flag.
        self.spec["suites"][1].update(argv=["/artifact", "--version"], stdoutSha256=runner._sha(b"fixture 1\n"))
        self.save()
        failure = self.measure(runner.Job(first, repo, self.head, self.recipe, full=True))
        self.assertEqual(failure["receipt"]["verdict"], "fail")
        self.assertEqual([s["state"] for s in failure["receipt"]["steps"]], ["passed", "passed", "wrong_output"])
        with self.assertRaisesRegex(runner.ReviewError, "no_applied_pass"):
            integration.plan(self.host, repo, first, target)
        self.assertEqual(integration.tracked(repo, target), self.base)

        def rework(args, body):
            reply = self.case.owner(args, body)
            if args[3:4] == ["send"] and len(self.case.messages) == 4:
                # Replace only the test-owned task tip. The failed candidate is retained by its own branch.
                source = repo / "sum.c"
                code = source.read_text().replace("int main(void) {", (
                    "int main(int argc, char **argv) {\n"
                    '    if (argc == 2 && !strcmp(argv[1], "--version")) return puts("fixture 1") < 0;'))
                source.write_text("#include <string.h>\n" + code)
                runner.git(repo, "commit", "--amend", "-am", "Implement the version switch")
            return reply

        with patch.object(control.session_host.Host, "_run", side_effect=rework):
            second = self.gate(attempt=2)
        self.assertNotEqual(first, second)
        self.assertEqual(self.slots(), [2, 4, 3, 2, 4, 3])
        corrected = runner.git(repo, "rev-parse", "HEAD").decode().strip()
        self.assertNotEqual(corrected, self.head)
        passed = self.measure(runner.Job(second, repo, corrected, self.recipe, full=True))
        self.assertEqual(passed["scope"]["recipeSha256"], failure["scope"]["recipeSha256"])
        self.assertEqual(passed["scope"]["attempt"], 2)
        self.assertEqual([s["name"] for s in passed["receipt"]["steps"]], ["build", "unit", "smoke"])
        self.assertEqual(passed["receipt"]["verdict"], "pass")
        args = self.host, repo, second, target
        with self.assertRaisesRegex(runner.ReviewError, "need_landing_gate"):
            integration.plan(*args)
        self.assertEqual(self.watch("waiting")["completed"], 0)
        self.assertEqual(self.slots()[-1], 1)
        review = integration.plan(*args)
        self.assertEqual(integration.enqueue(*args, review["scopeSha256"])["status"], "queued")
        with self.assertRaisesRegex(runner.ReviewError, "no_landing_outcome"):
            integration.deliver(self.host, second)
        self.assertEqual(integration.advance(self.host, repo, second)["status"], "confirmed")
        self.assertEqual(integration.tracked(repo, target), corrected)
        self.assertEqual(self.cli("run")["completed"], 0)
        self.assertEqual(integration.deliver(self.host, second)["decision"], "confirmed")
        self.assertEqual(self.watch("done")["completed"], 1)


if __name__ == "__main__":
    unittest.main()
