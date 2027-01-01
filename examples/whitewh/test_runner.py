"""Disposable WhiteWh release gates and local Git projects. No owner CLI or credentials."""

from dataclasses import replace
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import runner
from runner import ReviewError, canonical, _sha
import test_source_archive as fixtures
from test_whitewh import SOURCE_PAGE as PAGE, token
import whitewh


isolated = unittest.skipUnless(os.environ.get("ZERUS_TEST_BWRAP") == "1", "opt in to Bubblewrap")
PACK = b"""
from pathlib import Path
import os
assert os.getenv('PERSONAL_VALUE') is None
assert not any(Path(path).exists() for path in ('/home','/root','/proc','/etc','/src/.git','/operator'))
assert Path('other/half.txt').read_bytes() == b'finished'
assert not Path('untracked').exists()
try:
    Path('unauthorized').write_text('should be read only')
except OSError:
    pass
else:
    raise AssertionError
Path('/tmp/private').write_text('only this build')
Path('/tmp/program').write_bytes(b'answer=' + Path('src/input.txt').read_bytes())
"""
CHECK = b"""
import sys
from pathlib import Path
assert not Path('/tmp/private').exists()
assert Path('/artifact').read_bytes() == b'answer=42'
print('private diagnostic',file=sys.stderr)
print('checked output')
"""


def resource_pool(root, capacity=2):
    pool = root / "pool"
    pool.mkdir(mode=0o700)
    (pool / "capacity").write_text(f"{capacity}\n")
    (pool / "capacity").chmod(0o600)
    return pool


def spawn(case, args):
    process = subprocess.Popen([sys.executable, "-IB", *args], stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def finish():
        if process.poll() is None:
            process.kill()
        process.communicate(timeout=10)
    case.addCleanup(finish)
    return process


def wait_for(pool, markers, count):
    until = time.monotonic() + 6
    while time.monotonic() < until:
        found = list(pool.glob(markers))
        if len(found) == count:
            return found
        time.sleep(0.01)
    raise AssertionError(f"Expected {count} {markers} markers")


@unittest.skipUnless(sys.platform == "linux", "Linux resource locks")
class Resources(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.pool = resource_pool(self.root)

    def hold(self, units):
        script = """
from pathlib import Path
import sys, time
sys.path.insert(0,sys.argv[1])
import runner
with runner.slots(Path(sys.argv[2]), count=int(sys.argv[3]), wait=20):
    time.sleep(30)
"""
        return spawn(self, ["-c", script, str(Path(runner.__file__).parent), str(self.pool), str(units)])

    def test_fifo_weighted_claim_and_sigkill_recovery(self):
        with runner.slots(self.pool):
            large = self.hold(2)
            wait_for(self.pool, "wait-*", 1)
            small = self.hold(1)
            wait_for(self.pool, "wait-*", 2)
            self.assertEqual(len(list(self.pool.glob("run-*"))), 1)
        wait_for(self.pool, "run-*-02-*", 1)
        self.assertEqual(len(list(self.pool.glob("wait-*-01-*"))), 1)
        large.kill()
        large.wait(timeout=5)
        wait_for(self.pool, "run-*-01-*", 1)
        small.kill()
        small.wait(timeout=5)
        with runner.slots(self.pool, count=2, wait=1) as lease:
            self.assertEqual(lease["count"], 2)
        self.assertEqual([p.name for p in self.pool.iterdir()], ["capacity"])

    def test_dead_waiter_has_no_priority_and_timeout_does_not_take_a_slot(self):
        with runner.slots(self.pool):
            waiter = self.hold(2)
            wait_for(self.pool, "wait-*", 1)
            before = time.monotonic()
            with self.assertRaisesRegex(ReviewError, "resource_busy"), runner.slots(self.pool, wait=1):
                self.fail("skipped earlier request")
            self.assertGreaterEqual(time.monotonic() - before, 0.9)
            waiter.kill()
            waiter.wait(timeout=5)
            with runner.slots(self.pool):
                self.assertEqual(len(list(self.pool.glob("run-*"))), 2)

    def test_invalid_or_changed_pool_and_unknown_entries_are_refused(self):
        for invalid in [dict(count=True), dict(count=3), dict(wait=-1), dict(wait=301)]:
            with self.assertRaisesRegex(ReviewError, "invalid_resources"):
                runner.pool_info(self.pool, **invalid)
        with runner.slots(self.pool):
            (self.pool / "capacity").write_text("4\n")
            with self.assertRaisesRegex(ReviewError, "changed_pool"), runner.slots(self.pool):
                self.fail("reconfigured an active pool")
        unsafe = self.pool / ("run-" + "0"*20 + "-" + "0"*32 + "-01-" + "a"*64)
        unsafe.symlink_to(self.pool / "capacity")
        with self.assertRaisesRegex(ReviewError, "invalid_pool_entry"), runner.slots(self.pool):
            self.fail("followed a link")
        self.assertTrue(unsafe.is_symlink())
        self.assertEqual((self.pool / "capacity").read_text(), "4\n")
        (self.pool / "capacity").chmod(0o644)
        with self.assertRaisesRegex(ReviewError, "invalid_pool"):
            runner.pool_info(self.pool)


@unittest.skipUnless(sys.platform == "linux" and Path("/usr/bin/git").is_file(), "Linux Git companion")
class Runner(unittest.TestCase):
    def setUp(self):
        fixture = self.fixture = fixtures.SourceArchive()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.repo, self.host, self.root = fixture.repo, fixture.host, fixture.root
        self.ticket = fixture.ticket
        for folder in ("src", "other"):
            (self.repo / folder).mkdir()
        for name, data in (("src/input.txt", b"42"), ("other/half.txt", b"finished"),
                           ("pack.py", PACK), ("check.py", CHECK)):
            (self.repo / name).write_bytes(data)
        self.commit()
        self.recipe = self.root.parent / "reviewed.json"
        self.spec = dict(version=1, cacheSeconds=0, build=dict(
            argv=["/usr/bin/python3", "-ISB", "pack.py"], seconds=8, memoryMiB=128,
            output="program", sha256=_sha(b"answer=42")), suites=[
                dict(name=name, paths=paths, argv=["/usr/bin/python3", "-ISB", "check.py"],
                     seconds=5, memoryMiB=128, stdoutSha256=_sha(b"checked output\n"))
                for name, paths in (("unit", ["src/", "other/", "pack.py", "check.py"]), ("docs", ["docs/"]))])
        self.save()
        self.job = runner.Job(self.ticket, self.repo, self.head, self.recipe, base=fixture.head)

    def save(self):
        self.recipe.write_bytes(canonical(self.spec))
        self.recipe.chmod(0o600)

    def commit(self):
        runner.git(self.repo, "add", ".")
        runner.git(self.repo, "commit", "-m", "Fixture")
        self.head = runner.git(self.repo, "rev-parse", "HEAD").decode().strip()

    def next_gate(self, number):
        fixture = self.fixture
        self.assertEqual(fixture.advance("done")["completed"], number - 1)
        for key, value in (("phases", None), ("extend", "More"), ("add", "Measure again"),
                           ("open", str(number)), ("pipeline", "release"), ("home", None), ("approve", None)):
            event = dict(PAGE, id=key, revision=whitewh.view(fixture.path, PAGE)["revision"], request=token())
            if value:
                event["value"] = value
            self.assertEqual(whitewh.command(fixture.path, event), {"status": "applied"})
        return fixture.advance("build")["ticket"]

    def plan(self, job=None):
        return runner.plan(self.host, job or self.job)

    def execute(self, job=None, plan=None):
        job = job or self.job
        return runner.run(self.host, job, (plan or self.plan(job))["scopeSha256"])

    @isolated
    def test_parallel_pump_after_reservation_and_at_notify(self):
        with fixtures.concurrent_pump(self.host, "whitewh_runs") as delayed, \
                patch.object(self.host, "_worker", self.fixture.worker):
            self.assertEqual(self.execute()["status"], "applied")
        self.assertEqual(delayed, {1, "notify"})
        self.assertEqual(runner.recover(self.host, self.ticket)["status"], "applied")
        self.assertEqual(self.fixture.invocations, ["notify"])

    @isolated
    def test_journal_delay_does_not_exhaust_the_retry_budget(self):
        self.spec["suites"][0].update(seconds=1, retries=1)
        self.save()
        with fixtures.concurrent_pump(self.host, "whitewh_runs", writes=(2,)) as delayed:
            result = self.execute()
        self.assertEqual(delayed, {2, "notify"})
        self.assertEqual(result["receipt"]["verdict"], "pass")
        self.assertEqual(result["status"], "applied")

    def queued_cli(self, pool):
        job = replace(self.job, pool=pool, wait=15)
        plan = self.plan(job)
        self.assertEqual(plan["scope"]["resource"], runner.pool_info(pool, wait=15))
        command = [runner.__file__, "run", "--operator", str(self.root), "--recipe", str(job.recipe),
                   "--ticket", job.ticket, "--repo", str(job.repo), "--head", job.head,
                   "--base", job.base, "--pool", str(pool), "--slots", "1", "--wait", "15",
                   "--scope", plan["scopeSha256"]]
        return spawn(self, command)

    @isolated
    def test_two_real_operators_wait_without_holding_operator_locks(self):
        other = Runner()
        self.addCleanup(other.doCleanups)
        other.setUp()
        pool = resource_pool(self.root.parent, 1)
        with runner.slots(pool):
            first = self.queued_cli(pool)
            wait_for(pool, "wait-*", 1)
            second = other.queued_cli(pool)
            wait_for(pool, "wait-*", 2)
            for fixture in (self, other):
                with fixture.host._lock(seconds=1):
                    self.assertFalse(fixture.host._has("whitewh_runs"))
            time.sleep(.12)
        for child in (first, second):
            out, err = child.communicate(timeout=30)
            self.assertEqual(child.returncode, 0, err)
            result = json.loads(out)
            self.assertEqual((result["status"], result["receipt"]["verdict"]), ("applied", "pass"))
            self.assertGreaterEqual(result["receipt"]["resourceWaitMs"], 100)
            self.assertNotIn(str(pool), out.decode())
        self.assertEqual([p.name for p in pool.iterdir()], ["capacity"])

    def test_stale_review_and_busy_pool_leave_no_admission(self):
        pool = resource_pool(self.root.parent, 1)
        with self.assertRaisesRegex(ReviewError, "pool_required"):
            self.plan(replace(self.job, wait=1))
        with runner.slots(pool):
            with self.assertRaisesRegex(ReviewError, "resource_busy"), patch.object(
                    runner.sandbox, "execute", side_effect=AssertionError):
                self.execute(replace(self.job, pool=pool))
            blocked = self.queued_cli(pool)
            wait_for(pool, "wait-*", 1)
            self.spec["build"]["seconds"] += 1
            self.save()
        out, err = blocked.communicate(timeout=10)
        self.assertEqual((out, blocked.returncode), (b"", 2))
        self.assertEqual(json.loads(err), {"error": "different_proposal"})
        self.assertFalse(self.host._has("whitewh_runs"))

    def test_operator_can_decline_once_after_admission_to_pool(self):
        pool = resource_pool(self.root.parent)
        job = replace(self.job, pool=pool)
        review = self.plan(job)
        calls = []

        def decline():
            with self.host._lock(), runner.slots(pool):
                self.assertEqual(len(list(pool.glob("run-*"))), 2)
                self.assertFalse(self.host._has("whitewh_runs"))
            calls.append("decline")
            raise ReviewError("deadline")

        with patch.object(runner.sandbox, "execute") as probe, self.assertRaisesRegex(ReviewError, "deadline"):
            runner.run(self.host, job, review["scopeSha256"], authorize=decline)
        self.assertEqual(calls, ["decline"])
        self.assertEqual(probe.call_count, 1)
        self.assertFalse(self.host._has("whitewh_runs"))
        self.assertEqual([p.name for p in pool.iterdir()], ["capacity"])

    def test_map_limits_and_missing_tool_before_admission(self):
        self.assertEqual([s["name"] for s in self.plan()["scope"]["steps"]], ["build", "unit"])
        full = replace(self.job, full=True, base=None)
        self.assertEqual([s["name"] for s in self.plan(full)["scope"]["steps"]], ["build", "unit", "docs"])
        with self.assertRaisesRegex(ReviewError, "choose_full"):
            self.plan(replace(self.job, base=self.head))
        with patch.object(runner.sandbox, "_binary", side_effect=FileNotFoundError), self.assertRaisesRegex(
                ReviewError, "missing_tools_"):
            self.plan()
        self.spec["suites"][0]["paths"] = ["src/"]
        self.save()
        with self.assertRaisesRegex(ReviewError, "unmapped_change"):
            self.plan()
        self.spec["suites"][0]["seconds"] = 0
        self.save()
        with self.assertRaisesRegex(ReviewError, "invalid_limits"):
            self.plan(full)
        self.assertEqual(runner.status(self.root, self.ticket), {"status": "missing"})

    def test_reject_unsafe_recipe_and_stale_reviews(self):
        plan = self.plan()
        for folder in (self.repo, self.root):
            path = folder / "project.json"
            path.write_bytes(canonical(self.spec))
            with self.assertRaisesRegex(ReviewError, "external_recipe"):
                self.plan(replace(self.job, recipe=path))
        original = self.spec["build"].copy()
        for changes in (dict(argv=["/bin/sh", "-c", "anything"]), dict(argv=["./run"]),
                        dict(output="../outside"), dict(memoryMiB=True), dict(env={})):
            self.spec["build"] = dict(original, **changes)
            self.save()
            with self.assertRaises(ReviewError):
                self.plan()
        self.spec["build"] = dict(original, seconds=9)
        self.save()
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.execute(plan=plan)
        self.recipe.write_text('{"build":1,"build":2}')
        with self.assertRaisesRegex(ReviewError, "duplicate_key"):
            self.plan()
        self.assertEqual(runner.status(self.root, self.ticket), {"status": "missing"})

    def test_wrong_ticket_and_explicit_cache_pins(self):
        with self.assertRaisesRegex(ReviewError, "stale_gate"):
            self.plan(replace(self.job, ticket=token()))
        self.spec["cacheSeconds"] = 600
        del self.spec["suites"][0]["stdoutSha256"]
        self.save()
        with self.assertRaisesRegex(ReviewError, "output_pin_required"):
            self.plan()
        with patch.object(sys, "platform", "unsupported"), self.assertRaisesRegex(ReviewError, "unsupported_host"):
            self.plan()

    def test_explicit_retry_and_history_bounds(self):
        for value in (True, -1, 3, 0.5):
            self.spec["suites"][0]["retries"] = value
            self.save()
            with self.assertRaisesRegex(ReviewError, "invalid_retries"):
                self.plan()
        self.spec["suites"][0]["retries"] = 1
        self.spec["build"]["retries"] = 1
        self.save()
        with self.assertRaisesRegex(ReviewError, "invalid_limits"):
            self.plan()
        for invalid in (dict(limit=0), dict(limit=21), dict(before=-1), dict(suite="../path")):
            with self.assertRaisesRegex(ReviewError, "invalid_page"):
                runner.history(self.root, **invalid)
        self.assertEqual(runner.history(self.root), {"items": [], "nextBefore": None})
        self.assertEqual(runner.diagnostics(self.root, self.ticket), {"status": "missing"})

    @isolated
    def test_signal_sanitizer_timeout_wrong_output_and_overflow_never_retry(self):
        cases = [
            ("import os; os.kill(os.getpid(), 9)", "crashed"),
            ("import sys; sys.exit(139)", "crashed"),
            ("import sys; print('AddressSanitizer',file=sys.stderr); sys.exit(1)", "crashed"),
            ("print('ERROR: AddressSanitizer: buffer overflow')", "crashed"),
            ("import sys; print('Built with AddressSanitizer',file=sys.stderr); print('checked output')", "passed"),
            ("import time; time.sleep(2)", "timeout"),
            ("print('wrong answer')", "wrong_output"),
            ("import sys; sys.stderr.write('x' * 1100000)", "output_limit"),
        ]
        tree = self.root.parent / "empty"
        tree.mkdir()
        platform = runner.sandbox.toolchain(self.spec["suites"])
        for code, state in cases:
            step = dict(self.spec["suites"][0], retries=2, seconds=1, argv=["/usr/bin/python3", "-ISB", "-c", code])
            with self.subTest(state=state):
                result, _ = runner._attempts(step, lambda **kw: runner.sandbox.execute(platform, tree, step, **kw))
                self.assertEqual(result["state"], state)
                self.assertNotIn("attempts", result)

    @isolated
    def test_failed_suite_uses_one_deadline_redacts_both_pipes_and_does_not_quarantine(self):
        self.spec["suites"][0].update(retries=2, argv=["/usr/bin/python3", "-ISB", "-c",
            "import sys; print('private output'); print('private diagnostic',file=sys.stderr); sys.exit(7)"])
        self.save()
        # All attempts receive the same step deadline. The sandbox uses
        # wall time and converts it after each operator lease wait.
        original, deadlines = runner._attempts, []

        def attempts(step, execute, *, clock):
            def invoke(**kwargs):
                if "deadline" in kwargs:
                    deadlines.append(kwargs["deadline"])
                return execute(**kwargs)
            return original(step, invoke, clock=clock)

        with patch.object(runner, "_attempts", attempts):
            result = self.execute()
        self.assertEqual((len(deadlines), len(set(deadlines))), (3, 1))
        self.assertEqual(result["receipt"]["verdict"], "fail")
        report = runner.diagnostics(self.root, self.ticket)
        self.assertEqual(report["held"], {})
        test = report["steps"][1]
        self.assertEqual((test["state"], test["tool"]), ("failed", "python3"))
        self.assertEqual([attempt["exit"] for attempt in test["attempts"]], [7, 7, 7])
        self.assertEqual(test["attempts"][0]["stderrSha256"], _sha(b"private diagnostic\n"))
        self.assertEqual(test["attempts"][0]["stdoutBytes"], len(b"private output\n"))
        for private in ("private output", "private diagnostic"):
            self.assertNotIn(private, json.dumps([result, report]))
            self.assertNotIn(private.encode(), (self.root / "operator.db").read_bytes())

    @isolated
    def test_real_flake_holds_only_this_suite_until_an_applied_clean_full_recheck(self):
        (self.repo / "docs").mkdir()
        (self.repo / "docs/guide").write_text("guide")
        self.commit()
        self.job = replace(self.job, head=self.head)
        suite = self.spec["suites"][0]
        suite["retries"] = 2
        original = suite["argv"]
        self.spec["cacheSeconds"] = 3600
        self.save()
        first = self.execute()
        self.assertEqual(first["receipt"]["verdict"], "pass")
        failed = replace(self.job, ticket=self.next_gate(2))
        # A transient condition clears before the first failure returns. Both
        # attempts run the identical approved command in real, fresh sandboxes.
        until = time.monotonic() + 3
        script = ("import sys,time; left=" + repr(until) + "-time.monotonic(); "
                  "time.sleep(max(0,left)); print('checked output'); sys.exit(int(left>0))")
        suite.update(argv=["/usr/bin/python3", "-ISB", "-c", script], seconds=10)
        self.save()
        flaky = self.execute(failed)
        self.assertEqual((flaky["status"], flaky["receipt"]["verdict"]), ("applied", "fail"))
        step = flaky["receipt"]["steps"][-1]
        self.assertEqual(step["state"], "flaky")
        self.assertEqual([a["exit"] for a in step["attempts"]], [1, 0])
        self.assertEqual(runner.diagnostics(self.root, failed.ticket)["steps"][-1]["state"], "not_run")
        with self.host._lock(), self.assertRaisesRegex(ReviewError, "suite_quarantined"):
            runner.verified(self.host, self.ticket)

        suite.update(argv=original, seconds=5)
        self.save()
        next_job = replace(self.job, ticket=self.fixture.advance("build")["ticket"])
        full = replace(next_job, base=None, full=True)
        for job in (next_job, replace(next_job, fresh=True), full):
            with self.assertRaisesRegex(ReviewError, "suite_quarantined"):
                self.plan(job)
        with self.assertRaisesRegex(ReviewError, "recheck_needs_full_commit"):
            self.plan(replace(next_job, recheck=True))
        (self.repo / "docs/guide").write_text("edited")
        docs = replace(next_job, files=("docs/guide",), base=self.head)
        self.assertEqual([s["name"] for s in self.plan(docs)["scope"]["steps"]], ["build", "docs"])
        with self.assertRaisesRegex(ReviewError, "recheck_needs_full_commit"):
            self.plan(replace(full, recheck=True, files=docs.files))

        recheck = replace(full, recheck=True)
        planned = self.plan(recheck)
        self.assertEqual(planned["scope"]["quarantine"]["unit"]["ticket"], failed.ticket)
        self.assertFalse(any(s["retries"] for s in planned["scope"]["steps"]))
        invoke = self.fixture.invoke

        def lose(*args):
            invoke(*args)
            raise fixtures.LostReply()

        with patch.object(self.host, "_worker", self.fixture.worker):
            with patch.object(self.fixture, "invoke", lose), self.assertRaises(fixtures.LostReply):
                self.execute(recheck, planned)
            pending = runner.diagnostics(self.root, recheck.ticket)
            self.assertEqual(pending["status"], "unknown")
            self.assertIn("unit", pending["held"])
            with patch.object(runner.sandbox, "execute", side_effect=AssertionError):
                clean = runner.recover(self.host, recheck.ticket)
        self.assertEqual((clean["status"], clean["receipt"]["verdict"]), ("applied", "pass"))
        self.assertEqual([s["state"] for s in clean["receipt"]["steps"]], ["passed"] * 3)
        with self.host._lock():
            self.assertTrue(runner.verified(self.host, recheck.ticket)["full"])
            with self.assertRaisesRegex(ReviewError, "suite_quarantined"):
                runner.verified(self.host, self.ticket)
        fresh = replace(self.job, ticket=self.next_gate(3))
        self.assertIsNone(self.plan(fresh)["scope"]["reuse"])
        with self.assertRaisesRegex(ReviewError, "nothing_quarantined"):
            self.plan(replace(fresh, full=True, base=None, recheck=True))

        def cli(verb, *args):
            return json.loads(subprocess.check_output([sys.executable, "-IB", runner.__file__, verb,
                              "--operator", str(self.root), *args], timeout=10))

        report = cli("diagnostics", "--ticket", failed.ticket)
        self.assertEqual(report["clearedBy"], {"unit": recheck.ticket})
        self.assertEqual(report["held"], {})
        page = cli("history", "--limit", "1")
        self.assertEqual([r["ticket"] for r in page["items"]], [recheck.ticket])
        previous = cli("history", "--suite", "unit", "--before", str(page["nextBefore"]))
        self.assertEqual([r["ticket"] for r in previous["items"]], [failed.ticket, self.ticket])
        self.assertEqual(previous["items"][0]["steps"][0]["state"], "flaky")
        self.assertIsNone(previous["nextBefore"])

    def test_artifact_cache_requires_private_storage_and_separate_opt_in(self):
        self.assertFalse(self.plan()["scope"]["buildCacheSeconds"])
        for value in (True, -1, 86401, 1.5, None):
            self.spec["buildCacheSeconds"] = value
            self.save()
            with self.assertRaisesRegex(ReviewError, "invalid_build_cache"):
                self.plan()
        self.spec.update(buildCacheSeconds=3600, cacheSeconds=3600)
        self.save()
        with self.assertRaisesRegex(ReviewError, "invalid_build_cache"):
            self.plan()
        self.spec["cacheSeconds"] = 0
        sha = self.spec["build"].pop("sha256")
        self.save()
        with self.assertRaisesRegex(ReviewError, "output_pin_required"):
            self.plan()
        self.spec["build"]["sha256"] = sha
        del self.spec["suites"][0]["stdoutSha256"]
        self.save()
        self.assertIsNone(self.plan()["scope"]["buildReuse"])
        self.assertFalse(self.host._has("whitewh_builds"))
        os.link(self.root / "operator.db", self.root.parent / "other-name")
        with self.assertRaisesRegex(ValueError, "private operator"):
            self.plan()

    @isolated
    @unittest.skipUnless(Path("/usr/bin/cc").exists(), "C compiler")
    def test_cached_executable_crosses_worktrees_and_reruns_tests_only(self):
        self.spec["build"] = dict(output="program", argv=["/usr/bin/cc", "sum.c", "-o", "/tmp/program"],
                                  seconds=15, memoryMiB=512)
        self.spec["suites"][0].update(argv=["/artifact"], stdoutSha256=_sha(b"9455\n"))
        self.spec["suites"].pop()
        self.save()
        baseline = self.execute(replace(self.job, full=True, base=None))
        self.assertEqual(baseline["receipt"]["verdict"], "pass")
        self.assertFalse(self.host._has("whitewh_builds"))
        self.spec["build"]["sha256"] = baseline["receipt"]["artifactSha256"]
        self.spec["buildCacheSeconds"] = 1800
        self.save()
        built = self.execute(replace(self.job, ticket=self.next_gate(2)))
        self.assertEqual(built["receipt"]["steps"][0]["state"], "passed")
        other = self.root.parent / "linked"
        runner.git(self.repo, "worktree", "add", "--detach", str(other), self.head)
        job = replace(self.job, repo=other, ticket=self.next_gate(3))
        review = self.plan(job)
        command = [sys.executable, "-IB", runner.__file__, "plan", "--operator", str(self.root),
                   "--ticket", job.ticket, "--repo", str(other), "--head", job.head,
                   "--recipe", str(job.recipe), "--base", job.base]
        self.assertEqual(json.loads(subprocess.check_output(command, timeout=30)), review)
        scope = review["scope"]
        self.assertIsNone(scope["reuse"])
        self.assertNotEqual(scope["source"]["checkout"], built["scope"]["source"]["checkout"])
        self.assertEqual(scope["buildReuse"]["ticket"], built["scope"]["ticket"])
        self.assertEqual(scope["buildReuse"]["evidenceSha256"], built["evidenceSha256"])
        with patch.object(runner.sandbox, "execute", wraps=runner.sandbox.execute) as execute:
            hit = self.execute(job, review)
        self.assertEqual([call.args[2]["argv"] for call in execute.call_args_list if len(call.args) > 1],
                         [["/artifact"]])
        self.assertEqual([s["state"] for s in hit["receipt"]["steps"]], ["reused", "passed"])
        self.assertEqual(hit["receipt"]["artifactSha256"], built["receipt"]["artifactSha256"])
        self.assertNotEqual(hit["evidenceSha256"], built["evidenceSha256"])
        clear = [sys.executable, "-IB", runner.__file__, "clear-build-cache", "--operator", str(self.root)]
        self.assertEqual(json.loads(subprocess.check_output(clear)), {"cleared": 1})
        self.assertEqual(runner.clear_build_cache(self.host), {"cleared": 0})
        self.assertEqual(hit, runner.status(self.root, job.ticket))
        with self.host._lock():
            self.assertEqual(runner.verified(self.host, job.ticket)["task"], 3)
        with self.host.db:
            self.host.db.execute("DELETE FROM notifications WHERE request=?", (built["request"],))
        with self.assertRaisesRegex(ReviewError, "invalid_build_origin"):
            runner.status(self.root, job.ticket)

    def prepare_cached_job(self):
        self.spec["buildCacheSeconds"] = 120
        self.save()
        first = self.execute()
        self.assertEqual(first["receipt"]["verdict"], "pass")
        self.assertNotIn("answer=42", json.dumps(first))
        return replace(self.job, ticket=self.next_gate(2))

    @isolated
    def test_artifact_reuse_fences_repository_commit_recipe_tool_and_expiration(self):
        job = self.prepare_cached_job()
        ref = self.plan(job)["scope"]["buildReuse"]
        self.assertEqual(ref["artifactSha256"], _sha(b"answer=42"))
        for options in (dict(full=True, base=None), dict(fresh=True)):
            self.assertIsNone(self.plan(replace(job, **options))["scope"]["buildReuse"])
        (self.repo / "src/input.txt").write_bytes(b"43")
        self.assertIsNone(self.plan(replace(job, files=("src/input.txt",)))["scope"]["buildReuse"])
        (self.repo / "src/input.txt").write_bytes(b"42")
        # A separate clone with even the same Git objects has another common directory.
        other = self.root.parent / "separate"
        other.mkdir()
        runner.git(other, "init", "--template=")
        common, _ = runner.source.repository(self.repo)
        shutil.copytree(common / "objects", other / ".git/objects", dirs_exist_ok=True)
        (other / ".git/HEAD").write_text(self.head + "\n")
        self.assertIsNone(self.plan(replace(job, repo=other))["scope"]["buildReuse"])
        platform = runner.sandbox.toolchain([self.spec["build"], self.spec["suites"][0]])
        platform["tools"]["python3"] = "0" * 64
        with patch.object(runner.sandbox, "toolchain", return_value=platform):
            self.assertIsNone(self.plan(job)["scope"]["buildReuse"])
        self.spec["build"]["seconds"] += 1
        self.save()
        self.assertIsNone(self.plan(job)["scope"]["buildReuse"])
        self.spec["build"]["seconds"] -= 1
        self.save()
        self.assertEqual(self.plan(job)["scope"]["buildReuse"], ref)
        for delta in (-1, 121):
            with patch.object(runner.time, "time", return_value=ref["measuredAt"] + delta):
                self.assertIsNone(self.plan(job)["scope"]["buildReuse"])
        (self.repo / "other/half.txt").write_text("different")
        self.commit()
        self.assertIsNone(self.plan(replace(job, head=self.head))["scope"]["buildReuse"])

    @isolated
    def test_artifact_corruption_and_replacement_between_preview_and_reservation(self):
        job = self.prepare_cached_job()
        proposal = self.plan(job)
        call = runner.sandbox.execute

        def alter_cache(*args):
            result = call(*args)
            with self.host.db:
                self.host.db.execute("UPDATE whitewh_builds SET artifact=?", (b"answer=43",))
            return result

        with patch.object(runner.sandbox, "execute", side_effect=alter_cache) as execute, \
                self.assertRaisesRegex(ReviewError, "corrupt_build_cache"):
            self.execute(job, proposal)
        self.assertEqual(execute.call_count, 1)  # Only the empty sandbox probe.
        self.assertEqual(runner.status(self.root, job.ticket), {"status": "missing"})
        with self.assertRaisesRegex(ReviewError, "corrupt_build_cache"):
            self.plan(job)
        fresh = self.execute(replace(job, fresh=True))
        self.assertEqual([s["state"] for s in fresh["receipt"]["steps"]], ["passed", "passed"])
        third = replace(job, ticket=self.next_gate(3))
        proposal = self.plan(third)
        self.assertEqual(proposal["scope"]["buildReuse"]["ticket"], job.ticket)
        runner.clear_build_cache(self.host)
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.execute(third, proposal)

    @isolated
    def test_build_hit_still_fails_for_a_different_affected_suite(self):
        previous = self.head
        (self.repo / "docs").mkdir()
        (self.repo / "docs/guide").write_text("guide")
        self.commit()
        self.spec["buildCacheSeconds"] = 600
        self.spec["suites"][0]["stdoutSha256"] = "0" * 64
        self.save()
        first = self.execute(replace(self.job, head=self.head, base=previous))
        self.assertEqual([s["name"] for s in first["receipt"]["steps"]], ["build", "docs"])
        self.assertEqual(first["receipt"]["verdict"], "pass")
        job = replace(self.job, head=self.head, ticket=self.next_gate(2))
        failed = self.execute(job)
        self.assertEqual(failed["scope"]["buildReuse"]["ticket"], self.ticket)
        self.assertEqual([s["state"] for s in failed["receipt"]["steps"]], ["reused", "wrong_output"])
        self.assertEqual((failed["status"], failed["receipt"]["verdict"]), ("applied", "fail"))
        with self.host._lock(), self.assertRaisesRegex(ReviewError, "no_applied_pass"):
            runner.verified(self.host, job.ticket)

    @isolated
    def test_full_and_overlay_builds_bypass_artifact_storage(self):
        self.spec["buildCacheSeconds"] = 120
        self.save()
        first = self.execute(replace(self.job, full=True, base=None))
        self.assertEqual([s["state"] for s in first["receipt"]["steps"]], ["passed"] * 3)
        self.assertFalse(self.host._has("whitewh_builds"))
        (self.repo / "check.py").write_bytes(CHECK + b"\n")
        job = replace(self.job, ticket=self.next_gate(2), files=("check.py",))
        overlay = self.execute(job)
        self.assertEqual([s["state"] for s in overlay["receipt"]["steps"]], ["passed"] * 2)
        self.assertFalse(self.host._has("whitewh_builds"))

    def test_working_file_cache_requires_boolean_and_positive_build_lifetime(self):
        (self.repo / "check.py").write_bytes(CHECK + b"\n")
        job = replace(self.job, files=("check.py",))
        self.spec["buildCacheSeconds"] = 120
        self.save()
        self.assertNotIn("cacheWorkingFiles", self.plan(job)["scope"])
        for value in (0, 1, 1.0, "true", None):
            self.spec["cacheWorkingFiles"] = value
            self.save()
            with self.subTest(value=value), self.assertRaisesRegex(ReviewError, "invalid_build_cache"):
                self.plan(job)
        for enabled in (False, True):
            self.spec["cacheWorkingFiles"] = enabled
            del self.spec["buildCacheSeconds"]
            self.save()
            with self.assertRaisesRegex(ReviewError, "invalid_build_cache"):
                self.plan(job)
            self.spec["buildCacheSeconds"] = 0
            self.save()
            with self.assertRaisesRegex(ReviewError, "invalid_build_cache"):
                self.plan(job)
            self.spec["buildCacheSeconds"] = 120
            self.save()
            scope = self.plan(job)["scope"]
            self.assertIs(scope.get("cacheWorkingFiles", False), enabled)
            self.assertIs(runner._cache_build(scope), enabled)
        self.assertFalse(self.host._has("whitewh_builds"))

    @isolated
    def test_working_file_cache_across_worktrees_runs_fresh_suites_and_renews_on_fresh(self):
        self.spec.update(buildCacheSeconds=600, cacheWorkingFiles=True)
        self.spec["build"]["sha256"] = _sha(b"answer=43")
        self.save()
        linked = self.root.parent / "linked"
        runner.git(self.repo, "worktree", "add", "--detach", str(linked), self.head)
        for repo in (self.repo, linked):
            (repo / "src/input.txt").write_bytes(b"43")
            (repo / "check.py").write_bytes(CHECK.replace(b"answer=42", b"answer=43"))
        (linked / "other/half.txt").write_text("another worker's draft")
        job = replace(self.job, files=("src/input.txt", "check.py"))
        full = self.execute(replace(job, full=True, base=None))
        self.assertEqual([s["state"] for s in full["receipt"]["steps"]], ["passed"] * 3)
        self.assertFalse(self.host._has("whitewh_builds"))
        built = self.execute(replace(job, ticket=self.next_gate(2)))
        self.assertEqual(built["receipt"]["artifactSha256"], _sha(b"answer=43"))
        peer = replace(job, repo=linked, files=job.files[::-1], ticket=self.next_gate(3))
        review = self.plan(peer)
        scope = review["scope"]
        self.assertEqual(scope["snapshotSha256"], built["scope"]["snapshotSha256"])
        self.assertNotEqual(scope["selection"], built["scope"]["selection"])
        self.assertEqual(scope["buildReuse"]["evidenceSha256"], built["evidenceSha256"])
        self.assertIsNone(scope["reuse"])
        self.assertIsNone(self.plan(replace(peer, files=()))["scope"]["buildReuse"])
        self.assertIsNone(self.plan(replace(peer, full=True, base=None))["scope"]["buildReuse"])
        with patch.object(runner.sandbox, "execute", wraps=runner.sandbox.execute) as commands:
            hit = self.execute(peer, review)
        self.assertEqual([c.args[2].get("name", "build") for c in commands.call_args_list if len(c.args) > 2],
                         ["unit"])
        self.assertEqual([s["state"] for s in hit["receipt"]["steps"]], ["reused", "passed"])
        self.assertEqual(hit["receipt"]["artifactSha256"], built["receipt"]["artifactSha256"])
        self.assertNotEqual(hit["evidenceSha256"], built["evidenceSha256"])
        fresh = replace(peer, fresh=True, ticket=self.next_gate(4))
        rebuilt = self.execute(fresh)
        self.assertEqual([s["state"] for s in rebuilt["receipt"]["steps"]], ["passed", "passed"])
        later = replace(job, ticket=self.next_gate(5))
        self.assertEqual(self.plan(later)["scope"]["buildReuse"]["ticket"], fresh.ticket)
        self.assertEqual(runner.status(self.root, peer.ticket), hit)

    @isolated
    def test_working_file_cache_misses_changes_and_requires_an_unchanged_review(self):
        self.spec.update(buildCacheSeconds=600, cacheWorkingFiles=True)
        self.save()
        self.execute()  # A clean build cannot supply an overlay, even with the same artifact pin.
        path, data = self.repo / "check.py", CHECK + b"\n"
        path.write_bytes(data)
        job = replace(self.job, files=("check.py",), ticket=self.next_gate(2))
        self.assertIsNone(self.plan(job)["scope"]["buildReuse"])
        self.execute(job)
        later = replace(job, ticket=self.next_gate(3))
        review = self.plan(later)
        ref = review["scope"]["buildReuse"]
        self.assertEqual(ref["ticket"], job.ticket)
        self.assertEqual(self.plan(replace(later, files=()))["scope"]["buildReuse"]["ticket"], self.ticket)
        (self.repo / "pack.py").write_bytes(data)
        for names in (("pack.py",), ("pack.py", "check.py")):
            self.assertIsNone(self.plan(replace(later, files=names))["scope"]["buildReuse"])
        path.write_bytes(data + b"\n")
        self.assertIsNone(self.plan(later)["scope"]["buildReuse"])
        with patch.object(runner.sandbox, "execute", side_effect=AssertionError), self.assertRaisesRegex(
                ReviewError, "different_proposal"):
            self.execute(later, review)

        def replace_file():
            tmp = path.with_suffix(".replacement")
            tmp.write_bytes(data)
            tmp.replace(path)

        replace_file()
        current = self.plan(later)
        self.assertEqual(current["scope"]["buildReuse"], ref)
        self.assertNotEqual(current["scopeSha256"], review["scopeSha256"])
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.execute(later, review)
        probe = runner.sandbox.execute

        def race(platform):
            probe(platform)
            replace_file()

        with patch.object(runner.sandbox, "execute", race), self.assertRaisesRegex(ReviewError, "changed_inputs"):
            self.execute(later, current)
        self.assertEqual(runner.status(self.root, later.ticket), {"status": "missing"})
        self.assertEqual(self.plan(later)["scope"]["buildReuse"], ref)

    @isolated
    def test_unconfirmed_build_cannot_supply_a_cached_artifact(self):
        self.spec["buildCacheSeconds"] = 600
        self.save()
        with patch.object(self.host, "notify", side_effect=fixtures.LostReply), self.assertRaises(fixtures.LostReply):
            self.execute()
        self.assertEqual(runner.recover(self.host, self.ticket)["status"], "unconfirmed")
        with self.assertRaisesRegex(ReviewError, "invalid_build_origin"):
            self.plan()
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            self.execute(replace(self.job, fresh=True))

    @isolated
    def test_erased_build_during_suite_cannot_attest_or_restart(self):
        job = self.prepare_cached_job()
        call = runner.sandbox.execute

        def erase_after_suite(*args):
            result = call(*args)
            if len(args) > 1:
                self.assertEqual(args[2]["name"], "unit")
                runner.clear_build_cache(self.host)
            return result

        with patch.object(runner.sandbox, "execute", side_effect=erase_after_suite), \
                patch.object(self.host, "notify", side_effect=AssertionError), \
                self.assertRaisesRegex(ReviewError, "changed_build_cache"):
            self.execute(job)
        self.assertEqual(runner.recover(self.host, job.ticket)["status"], "unconfirmed")
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            self.execute(job)

    @isolated
    def test_cache_size_bounded_and_only_successful_fresh_builds_published(self):
        self.spec["buildCacheSeconds"] = 3600
        self.spec["suites"][0]["stdoutSha256"] = "0" * 64
        self.save()
        self.assertEqual(self.execute()["receipt"]["verdict"], "fail")
        self.assertFalse(self.host._has("whitewh_builds"))
        self.spec["suites"][0]["stdoutSha256"] = _sha(b"checked output\n")
        ticket = self.fixture.advance("build")["ticket"]
        for n in range(1, runner.BUILD_CACHE_SLOTS + 2):
            self.spec["build"]["seconds"] = 10 + n
            self.save()
            result = self.execute(replace(self.job, ticket=ticket))
            self.assertEqual(result["receipt"]["verdict"], "pass")
            ticket = self.next_gate(n + 1)
        self.assertEqual(self.host.db.execute("SELECT COUNT(*) FROM whitewh_builds").fetchone()[0],
                         runner.BUILD_CACHE_SLOTS)
        self.spec["build"]["seconds"] = 11
        self.save()
        self.assertIsNone(self.plan(replace(self.job, ticket=ticket))["scope"]["buildReuse"])

    @isolated
    @unittest.skipUnless(Path("/usr/bin/cc").exists(), "C compiler")
    def test_cli_compile_test_and_verify_applied_pass_without_locks_or_writes(self):
        self.spec["build"] = dict(output="program", argv=["/usr/bin/cc", "sum.c", "-o", "/tmp/program"],
                                  seconds=15, memoryMiB=512)
        self.spec["suites"] = [dict(name="sum", paths=["sum.c"], argv=["/artifact"],
                                    seconds=5, memoryMiB=128, stdoutSha256=_sha(b"9455\n"))]
        self.save()

        def cli(action, *extra):
            args = [sys.executable, "-IB", runner.__file__, action, "--operator", str(self.root),
                    "--ticket", self.ticket, *extra]
            result = subprocess.run(args, timeout=30, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            return json.loads(result.stdout)

        inputs = ["--recipe", str(self.recipe), "--repo", str(self.repo), "--head", self.head, "--full"]
        plan = cli("plan", *inputs)
        result = cli("run", *inputs, "--scope", plan["scopeSha256"])
        self.assertEqual(result["status"], "applied")
        self.assertEqual(result["receipt"]["verdict"], "pass")
        self.assertEqual(result, cli("status"))
        self.assertEqual(result, cli("recover"))
        self.assertEqual(self.fixture.advance("done")["completed"], 1)
        with self.host._lock():
            self.host.db.execute("PRAGMA query_only=ON")
            proof = runner.verified(self.host, self.ticket)
            self.assertEqual(proof["evidenceSha256"], result["evidenceSha256"])
            self.assertEqual((proof["task"], proof["attempt"], proof["selected"], proof["full"]), (1, 1, 0, True))
            self.assertEqual(proof["repository"], plan["scope"]["source"]["repository"])
            self.assertEqual(proof["head"], self.head)
        self.assertEqual(self.host.db.execute("SELECT COUNT(*) FROM effects").fetchone()[0], 0)

    @isolated
    def test_shared_checkout_exact_overlay_and_redaction(self):
        (self.repo / "src/input.txt").write_bytes(b"unfinished")
        self.commit()
        (self.repo / "src/input.txt").write_bytes(b"42")
        (self.repo / "other/half.txt").write_text("do not include")
        (self.repo / "untracked").write_text("private")
        job = replace(self.job, head=self.head, files=("src/input.txt",))
        with patch.dict(os.environ, {"PERSONAL_VALUE": "inherited secret"}):
            result = self.execute(job)
        self.assertEqual(result["receipt"]["verdict"], "pass")
        self.assertEqual(result["scope"]["selected"], 1)
        for private in ("do not include", "inherited secret", "private diagnostic", "checked output",
                        "pack.py", "check.py", str(self.repo), str(self.root)):
            self.assertNotIn(private, json.dumps(result))
        self.assertEqual((self.repo / "other/half.txt").read_text(), "do not include")
        self.assertFalse((self.repo / "unauthorized").exists())

    @isolated
    def test_verified_cache_across_worktrees_full_and_fresh_bypass(self):
        self.spec["cacheSeconds"] = 3600
        self.save()
        first = self.execute()
        second = self.next_gate(2)
        other = self.root.parent / "other"
        runner.git(self.repo, "worktree", "add", "--detach", str(other), self.head)
        job = replace(self.job, repo=other, ticket=second)
        plan = self.plan(job)
        self.assertNotEqual(plan["scope"]["source"]["checkout"], first["scope"]["source"]["checkout"])
        self.assertEqual(plan["scope"]["reuse"], dict(ticket=self.ticket, evidenceSha256=first["evidenceSha256"]))
        self.assertIsNone(self.plan(replace(job, fresh=True))["scope"]["reuse"])
        self.assertIsNone(self.plan(replace(job, full=True, base=None))["scope"]["reuse"])
        with patch.object(runner, "_measure", side_effect=AssertionError):
            cached = self.execute(job, plan)
        self.assertEqual(cached["receipt"]["steps"], [])
        self.assertNotEqual(first["evidenceSha256"], cached["evidenceSha256"])
        self.assertEqual(first["receipt"]["artifactSha256"], cached["receipt"]["artifactSha256"])
        with self.host._lock():
            self.assertEqual(runner.verified(self.host, second)["task"], 2)
        third = self.next_gate(3)
        fresh = self.execute(replace(job, ticket=third, base=None, full=True))
        self.assertEqual([r["name"] for r in fresh["receipt"]["steps"]], ["build", "unit", "docs"])
        with self.host.db:
            self.host.db.execute("DELETE FROM notifications WHERE request=?", (first["request"],))
        with self.host._lock(), self.assertRaisesRegex(ReviewError, "invalid_reuse"):
            runner.verified(self.host, second)

    @isolated
    def test_failed_check_not_a_pass_and_new_attempt_remeasures(self):
        self.spec["suites"][0]["stdoutSha256"] = "0" * 64
        self.save()
        failed = self.execute()
        self.assertEqual((failed["status"], failed["receipt"]["verdict"]), ("applied", "fail"))
        self.assertEqual(failed["receipt"]["steps"][-1]["state"], "wrong_output")
        with self.host._lock(), self.assertRaisesRegex(ReviewError, "no_applied_pass"):
            runner.verified(self.host, self.ticket)
        second = self.fixture.advance("build")["ticket"]
        self.assertNotEqual(second, self.ticket)
        self.spec["suites"][0]["stdoutSha256"] = _sha(b"checked output\n")
        self.save()
        result = self.execute(replace(self.job, ticket=second))
        self.assertEqual(result["scope"]["attempt"], 2)
        self.assertIsNone(result["scope"]["reuse"])
        self.assertEqual(result["receipt"]["verdict"], "pass")

    @isolated
    def test_time_limit_and_invalid_build_artifact(self):
        self.spec["suites"][0].update(argv=["/usr/bin/python3", "-ISB", "-c", "import time; time.sleep(8)"],
                                       seconds=1)
        self.save()
        result = self.execute()
        self.assertEqual(result["receipt"]["steps"][-1]["state"], "timeout")
        self.assertEqual(result["receipt"]["verdict"], "fail")
        second = self.fixture.advance("build")["ticket"]
        self.spec["build"]["argv"] = ["/usr/bin/python3", "-ISB", "-c",
                                      "import os; os.symlink('/src/pack.py','/tmp/program')"]
        self.save()
        failed = self.execute(replace(self.job, ticket=second))
        self.assertEqual([s["state"] for s in failed["receipt"]["steps"]], ["invalid_artifact"])
        self.assertEqual(failed["receipt"]["verdict"], "fail")

    @isolated
    def test_lost_reply_only_queries_original_request(self):
        fixture = self.fixture
        invoke = fixture.invoke

        def lose(*args):
            invoke(*args)
            raise fixtures.LostReply()

        with patch.object(self.host, "_worker", fixture.worker):
            with patch.object(fixture, "invoke", lose), self.assertRaises(fixtures.LostReply):
                self.execute()
            unresolved = runner.status(self.root, self.ticket)
            self.assertEqual(unresolved["status"], "unknown")
            with patch.object(runner.sandbox, "execute", side_effect=AssertionError):
                answer = runner.recover(self.host, self.ticket)
                self.assertEqual(answer, runner.recover(self.host, self.ticket))
        self.assertEqual(answer, dict(unresolved, status="applied"))
        self.assertEqual(fixture.invocations, ["notify", "outcome"])

    @isolated
    def test_unadmitted_notification_never_auto_submits_or_repeats(self):
        with patch.object(self.host, "notify", side_effect=fixtures.LostReply), self.assertRaises(fixtures.LostReply):
            self.execute()
        result = runner.status(self.root, self.ticket)
        self.assertEqual(result["status"], "unconfirmed")
        with patch.object(self.host, "notify", side_effect=AssertionError):
            self.assertEqual(result, runner.recover(self.host, self.ticket))
            with self.assertRaisesRegex(ReviewError, "already_reserved"):
                self.execute()
            with self.assertRaisesRegex(ReviewError, "already_reserved"):
                args = self.host, self.repo, self.head, self.ticket
                runner.source.run(*args, runner.source.proposal(*args)[0]["scopeSha256"])

    @isolated
    def test_exclusive_ticket_and_change_after_execution(self):
        original = runner._measure

        def edit(*args):
            result = original(*args)
            self.recipe.write_bytes(b" " + self.recipe.read_bytes())
            return result

        with patch.object(runner, "_measure", side_effect=edit), self.assertRaisesRegex(ReviewError, "changed_inputs"):
            self.execute()
        self.assertEqual(runner.status(self.root, self.ticket)["status"], "unconfirmed")
        self.assertFalse(self.host._has("notifications"))
        with self.assertRaisesRegex(ReviewError, "already_reserved"):
            self.execute()

    @isolated
    def test_moved_head_and_changed_overlay_block_admission(self):
        proposal = self.plan()
        (self.repo / "src/input.txt").write_bytes(b"43")
        changed = replace(self.job, files=("src/input.txt",))
        staged = self.plan(changed)
        (self.repo / "src/input.txt").write_bytes(b"44")
        with self.assertRaisesRegex(ReviewError, "different_proposal"):
            self.execute(changed, staged)
        self.commit()
        with self.assertRaisesRegex(ReviewError, "changed_head"):
            self.execute(plan=proposal)
        self.assertEqual(runner.status(self.root, self.ticket), {"status": "missing"})

    @isolated
    def test_revocation_interrupts_before_suites(self):
        call = runner.sandbox.execute

        def revoke(*args):
            result = call(*args)
            if len(args) > 1:
                self.host.revoke()
            return result

        with patch.object(runner.sandbox, "execute", side_effect=revoke) as action:
            with self.assertRaisesRegex(ReviewError, "inactive_operator"):
                self.execute()
            self.assertEqual(action.call_count, 2)
        self.assertEqual(runner.status(self.root, self.ticket)["status"], "unconfirmed")
        self.assertFalse(self.host._has("notifications"))

    @isolated
    def test_sandbox_or_snapshot_failure_cannot_create_a_pass(self):
        with patch.object(runner.sandbox, "execute", side_effect=ReviewError("sandbox_unavailable")):
            with self.assertRaisesRegex(ReviewError, "sandbox_unavailable"):
                self.execute()
        self.assertEqual(runner.status(self.root, self.ticket), {"status": "missing"})
        call = runner.sandbox.execute

        def replace_source(*args):
            result = call(*args)
            if len(args) > 1:
                (args[1] / "another").write_text("extra file")
            return result

        with patch.object(runner.sandbox, "execute", side_effect=replace_source):
            with self.assertRaisesRegex(ReviewError, "changed_snapshot"):
                self.execute()
        self.assertFalse(self.host._has("notifications"))

    @isolated
    def test_receipt_approval_and_generation_tampering(self):
        original = self.execute()
        db = self.host.db
        cases = [
            ("UPDATE whitewh_receipts SET receipt=?", canonical(dict(original["receipt"], artifactBytes=43))),
            ("UPDATE whitewh_runs SET approved=?", "0" * 64),
            ("UPDATE notifications SET digest=?", "a" * 64),
            ("UPDATE control SET input_digest=? WHERE action='notify' AND outcome='applied'", "0" * 64),
            ("UPDATE installation SET generation=?", token()),
        ]
        for operation, change in cases:
            with self.subTest(operation=operation), self.host._lock():
                db.execute("BEGIN")
                try:
                    db.execute(operation, (change,))
                    with self.assertRaises(ReviewError):
                        runner.verified(self.host, self.ticket)
                finally:
                    db.rollback()
        self.assertEqual(runner.status(self.root, self.ticket), original)


if __name__ == "__main__":
    unittest.main()
