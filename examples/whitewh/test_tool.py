"""Desktop companion protocol with a real installation, runner and local Git."""

from contextlib import contextmanager
from itertools import product
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import configure
import control
import integration
import runner
import test_installed_tools as installed
import test_new_team

HERE = Path(__file__).resolve().parent
ENTRY = HERE / "tool.py" if (HERE / "tool.py").exists() else HERE.parents[1] / "tool.py"
sys.path.insert(0, str(ENTRY.parent))
try:
    import tool
finally:
    sys.path.pop(0)


def invoke(request):
    raw = request if type(request) is bytes else json.dumps(request).encode()
    env = dict(PATH="/usr/bin:/bin", LC_ALL="C", TMPDIR=tempfile.gettempdir())
    run = subprocess.run(["/usr/bin/python3", "-ISB", ENTRY], cwd="/usr/bin", env=env, input=raw,
                         capture_output=True, check=True, timeout=60)
    if run.stderr:
        raise AssertionError("Unexpected diagnostics")
    return json.loads(run.stdout)


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "Local session providers")
class Protocol(unittest.TestCase):
    def test_isolated_entrypoint_refuses_malformed_input_without_diagnostics(self):
        for raw in (b"{", b'{"a":1,"a":2}', b"x" * 65537, b"\xff"):
            reply = invoke(raw)
            self.assertEqual(set(reply), {"status", "message"})
            self.assertEqual(reply["status"], "refused")

    def test_pre_admission_lease_and_schema_errors_are_refusals(self):
        request = dict(version=1, registry=str(HERE), generation="a"*32, provider="whitewh.teams",
                       digest="1"*64, operation="attach", values={})
        for error, advice in (("busy", "busy"), ("unsupported", "compatible")):
            for expected in (None, "2"*64):
                with patch.object(installed.manager, "local_tool", side_effect=installed.manager.Failure(error)):
                    reply = tool.response(json.dumps(dict(request, expect=expected)).encode())
                    self.assertEqual(reply["status"], "refused")
                    self.assertIn(advice, reply["message"])

    def test_descriptor_and_form_types(self):
        actions = json.loads(ENTRY.with_suffix(".json").read_bytes())["actions"]
        self.assertEqual([a["id"] for a in actions],
                         ["attach", "recover-attach", "build", "series", "command", "land", "status", "recover", "cancel"])
        self.assertEqual(actions[1]["fields"], [])
        self.assertTrue(all(0 < len(a["description"]) <= 240 for a in actions))
        request = dict(version=1, registry=str(HERE), generation="a"*32, provider="whitewh.teams",
                       digest="1"*64, operation="build", expect=None)
        form = dict(repo=str(HERE), head="", base="", recipe=str(ENTRY), recheck=False)
        self.assertEqual(tool._arguments(dict(request, values=form)).recipe, ENTRY)
        for change in (dict(repo="relative"), dict(head="\u202e"), dict(head="a"*241), dict(recheck=0),
                       dict(recipe=None), dict(attempt="1"), dict(recipe=str(HERE))):
            with self.assertRaises(control.Refused):
                tool._arguments(dict(request, values=dict(form, **change)))

    def test_longest_recipe_and_retries_fit_the_desktop_execution_window(self):
        # A full recipe permits one build and eight suites, each up to 300 s.
        # Two extra diagnostic executions share their suite's original deadline.
        with tempfile.TemporaryDirectory() as work:
            root = Path(work).resolve()
            recipe = root / "long.json"
            build = dict(output="program", argv=["/usr/bin/cc", "sum.c", "-o", "/tmp/program"],
                         seconds=300, memoryMiB=512)
            suites = [dict(name=f"suite-{i}", paths=["sum.c"], argv=["/artifact"],
                           seconds=300, memoryMiB=128, retries=2) for i in range(8)]
            recipe.write_bytes(runner.canonical(dict(version=1, cacheSeconds=0, build=build, suites=suites)))
            recipe.chmod(0o600)
            job = runner.Job("1"*32, root, "2"*40, recipe, full=True, fresh=True)
            spec, digest, _ = runner._recipe(job, root / "operator")
        steps = [dict(s, name=s.get("name", "build"), retries=s.get("retries", 0), tool="cc")
                 for s in [spec["build"], *spec["suites"]]]
        for step in steps[1:]:
            deadlines = []

            def failed(*, deadline):
                deadlines.append(deadline)
                return dict(state="failed", exit=1), b""

            runner._attempts(step, failed)
            self.assertEqual(len(deadlines), 3)
            self.assertEqual(len(set(deadlines)), 1)
        rows = {}
        tool._build(rows, dict(steps=steps, recipeSha256=digest))
        self.assertIn("2700 seconds", rows["Build"])
        maximum = sum(s["seconds"] for s in steps)
        self.assertEqual(maximum, 2700)
        # Even counting each retry in full leaves 600 s for launch and settlement.
        self.assertLessEqual(sum(s["seconds"] * (1 + s["retries"]) for s in steps) + 600, 8100)


@installed.installed_tools
class Companion(unittest.TestCase):
    @contextmanager
    def team(self, key=None, program=None):
        f = self.fixture = installed.InstalledTools()
        f.desktop_key = key
        try:
            if program is None:
                f.setUp()
            else:
                with tempfile.TemporaryDirectory() as work:
                    source = Path(work) / "provider.py"
                    source.write_bytes(program)
                    with patch.object(control, "BASE", source):
                        f.setUp()
            yield f
        finally:
            f.doCleanups()

    def request(self, operation, **values):
        f = self.fixture
        return dict(version=1, registry=str(f.registry), provider=f.name, generation=f.row["generation"],
                    digest=f.row["digest"], operation=operation, values=values, expect=None)

    def renew(self):
        """Use the desktop renewal path with a scripted response from the existing owner."""
        f, manager = self.fixture, installed.manager
        previous = f.row["session"]["expires"]
        deadline = previous + 43200

        def owner(machine, argv, data=None):
            self.assertEqual(machine, f.case.machine)
            if argv[2] == "--describe":
                return dict(sessionAuthority=dict(api="session.owner/1", renew=True))
            self.assertEqual(argv[2], "renew")
            request = json.loads(data)
            self.assertEqual(request["grant"], f.case.grant)
            self.assertEqual(request["approval"]["expires"], previous)
            self.assertEqual(request["approval"]["limit"], f.row["session"].get("operationLimit", 128))
            return dict(status="eligible" if request.get("check") else "renewed", grant=request["grant"],
                        request=request["request"], expires=deadline)

        with patch.object(time, "time", return_value=previous - 43200), \
                patch.object(manager.Host, "_call", side_effect=owner):
            limits = {k: str(f.row["session"][k]) for k in ("operationLimit",) if k in f.row["session"]}
            renewed, = f.dispatch("renew", id=f.name, generation=f.row["generation"], digest=f.row["digest"],
                                  previous=str(previous), expires=str(deadline), **limits)["providers"]
        self.assertEqual(renewed["generation"], f.row["generation"])
        self.assertEqual(renewed["session"]["expires"], deadline)
        f.row = renewed
        return deadline

    def test_named_team_keeps_the_reviewed_limit_after_renewal_and_runs_past_128(self):
        tasks = [test_new_team.task(f"Review document {n}", owner=2 + n % 2) for n in range(64)]
        plan = dict(test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"],
                    phases=[dict(name="Documents", barrier=True, tasks=tasks)])
        # 64 Work and Review pairs, plus three session acquisitions.
        with self.team("docs", configure.render(4, plan=plan, operations=131)) as f:
            self.assertEqual(f.row["session"]["operationLimit"], 131)
            f.click("approve")
            for _ in range(8):
                f.tick()

            def balance():
                with installed.manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                    self.assertEqual(host.control(limit=1)[0]["budget"], 131)
                    return host.db.execute("SELECT budget FROM installation").fetchone()[0]

            remaining = balance()
            self.assertTrue(0 < remaining < 131)
            self.renew()
            self.assertEqual(balance(), remaining)
            for _ in range(150):
                if f.tick()["idle"]:
                    break
            else:
                self.fail("The team did not finish its exact one-pass budget")
            self.assertEqual(balance(), 0)
            self.assertEqual(len(f.case.messages), 128)
            with installed.manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                with installed.console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                    team = configure.checkpoint_team(db, f.program.encode())
                    self.assertEqual((team["operation_limit"], team["effects"]), (131, 131))
                    rows = db.execute("SELECT data FROM task LIMIT 64")
                    self.assertEqual([json.loads(r[0])["state"] for r in rows], ["accepted"] * 64)

    def check(self, request, status):
        reply = invoke(request)
        self.assertEqual(reply["status"], status, reply)
        raw = json.dumps(reply)
        self.assertNotIn(str(self.fixture.registry), raw)
        self.assertNotIn("ticket", raw.lower())
        for secret in self.fixture.case.secrets:
            self.assertNotIn(secret, raw)
        if status == "review":
            fields = {"status", "scopeSha256", "review"}
            if request["operation"] == "recover-attach":
                self.assertIs(reply["lookupOnly"], True)
                fields.add("lookupOnly")
            elif "unapplied" in reply:
                self.assertIs(reply["unapplied"], True)
                self.assertIn(request["operation"], ("attach", "build", "command", "land"))
                fields.add("unapplied")
            self.assertEqual(set(reply), fields)
            self.assertRegex(reply["scopeSha256"], "^[a-f0-9]{64}$")
            self.assertLessEqual(len(reply["review"]), 24)
            self.assertLessEqual(len(json.dumps(reply["review"], ensure_ascii=False).encode()), 6000)
            for row in reply["review"]:
                self.assertEqual(set(row), {"label", "value"})
                for key, limit in (("label", 80), ("value", 2048)):
                    self.assertTrue(row[key].isprintable() and row[key].strip() == row[key])
                    self.assertTrue(0 < len(row[key]) <= limit)
        else:
            self.assertEqual(set(reply), {"status", "message"})
            self.assertTrue(0 < len(reply["message"]) <= 480 and reply["message"].isprintable())
        return reply

    def review(self, request, *, unapplied=None):
        result = self.check(request, "review")
        if unapplied is None:
            unapplied = request["operation"] in ("attach", "build", "command", "land")
        self.assertEqual("unapplied" in result, unapplied)
        return dict(request, expect=result["scopeSha256"]), {r["label"]: r["value"] for r in result["review"]}

    def build(self, *, recheck=False, base=""):
        f = self.fixture
        return self.request("build", repo=str(f.repo), head="", base=base, recipe=str(f.fixture.recipe), recheck=recheck)

    def attempt(self, action, stage, attempt="1"):
        return self.request(action, stage=stage, task="1", attempt=attempt)

    def ordinary_build(self, f):
        f.click("add", "Verify the committed change")
        f.click("open", "1")
        f.click("pipeline", "release")
        f.click("home")
        f.tool("attach", approve=True)
        f.click("approve")
        f.run_until("build")

    @unittest.skipUnless(sys.platform == "linux", "Affected suites on Linux")
    def test_select_affected_suites_for_one_build_and_record_the_scope(self):
        with self.team() as f:
            self.ordinary_build(f)
            job = f.fixture
            # The first suite would fail if run. Keep the original suite numbers.
            job.spec["suites"].reverse()
            job.spec["suites"][0]["stdoutSha256"] = "0"*64
            job.save()
            request = self.build(base=job.base)
            apply, rows = self.review(request)
            self.assertIn("Affected suites only", rows["Build"])
            self.assertEqual((rows["Base commit"], rows["Commit"]), (job.base, job.head))
            self.assertEqual((rows["Changed paths"], rows["Skipped suites"]), ("1", "smoke"))
            self.assertNotIn("Suite 1", rows)
            self.assertTrue(rows["Suite 2"].startswith("unit /"))
            terminal = installed.console.installed(["build", *f.inputs, "--repo", str(f.repo), "--head", job.head,
                                                     "--recipe", str(job.recipe), "--base", job.base])
            self.assertEqual(terminal["scope"]["actionSha256"], rows["Action SHA-256"])
            self.check(dict(apply, expect=terminal["scopeSha256"]), "refused")
            self.assertEqual(terminal["scope"]["selected"], ["unit"])
            self.assertTrue(terminal["scope"]["fresh"])
            self.check(dict(apply, values=self.build()["values"]), "refused")
            self.assertEqual(f.status("build")["status"], "missing")
            result = self.check(apply, "done")
            self.assertIn("affected suites only", result["message"])
            self.assertIn("pass", result["message"])
            self.check(apply, "refused")
            f.run_until(None)
            self.assertIn(job.base, self.check(self.attempt("status", "build"), "done")["message"])
            self.assertEqual(f.status("build")["scope"]["selected"], ["unit"])

    @unittest.skipUnless(sys.platform == "linux", "Affected suites on Linux")
    def test_bad_base_unmapped_change_and_recheck_spend_no_attempt(self):
        with self.team() as f:
            self.ordinary_build(f)
            job = f.fixture
            for commit in (job.base[:8], "HEAD", "0"*len(job.head)):
                self.assertIn("ancestor", self.check(self.build(base=commit), "refused")["message"])
            self.assertIn("nonempty", self.check(self.build(base=job.head), "refused")["message"])
            self.assertIn("Quarantine", self.check(self.build(base=job.base, recheck=True), "refused")["message"])
            job.spec["suites"][0]["paths"] = ["other.c"]
            job.save()
            self.assertIn("no suite", self.check(self.build(base=job.base), "refused")["message"])
            self.assertEqual(f.status("build")["status"], "missing")
            apply, rows = self.review(self.build())
            self.assertIn("Full, fresh", rows["Build"])
            self.assertIn("pass", self.check(apply, "done")["message"])

    def test_affected_build_never_replaces_publication_proof(self):
        with self.team() as f:
            f.publish()
            result = self.check(self.build(base=f.fixture.base), "refused")
            self.assertIn("full Build" if sys.platform == "linux" else "Linux Build", result["message"])
            self.assertEqual(f.status("build")["status"], "missing")

    @unittest.skipUnless(sys.platform == "linux", "Affected suites on Linux")
    def test_selected_tool_advice_is_withdrawn_when_head_moves(self):
        with self.team() as f:
            self.ordinary_build(f)
            job = f.fixture
            raw = json.dumps(self.build(base=job.base)).encode()
            binary = runner.sandbox._binary

            def missing(path):
                if path.name == "cc":
                    runner.git(f.repo, "checkout", "--detach", job.base)
                    raise FileNotFoundError
                return binary(path)

            with patch.object(runner.sandbox, "_binary", side_effect=missing):
                self.assertEqual(tool.response(raw), dict(status="refused", message=tool.MESSAGES["changed_head"]))
            self.assertEqual(f.status("build")["status"], "missing")

    @unittest.skipUnless(sys.platform == "linux", "Affected suites on Linux")
    def test_interrupted_selected_measurement_refuses_both_terminal_and_desktop_review(self):
        with self.team() as f:
            self.ordinary_build(f)
            job = f.fixture
            args = ["build", *f.inputs, "--repo", str(f.repo), "--head", job.head,
                    "--recipe", str(job.recipe), "--base", job.base]
            review = installed.console.installed(args)
            with patch.object(runner, "_measure", side_effect=TimeoutError), self.assertRaises(TimeoutError):
                installed.console.installed([*args, "--expect", review["scopeSha256"]])
            with self.assertRaisesRegex(control.Refused, "^already_reserved$"):
                installed.console.installed(args)
            self.assertIn("already", self.check(self.build(base=job.base), "refused")["message"])
            self.assertEqual(f.status("build")["status"], "unconfirmed")

    def test_review_has_no_writes_and_binds_the_exact_active_installation(self):
        with self.team() as f:
            def snapshot():
                return {p: control.digest(p.read_bytes()) for p in f.registry.rglob("*") if p.is_file()}

            attach = self.request("attach")
            before = snapshot()
            self.assertIn("initialize", self.check(attach, "refused")["message"])
            self.assertEqual(before, snapshot())
            f.tick()
            before = snapshot()
            apply, rows = self.review(attach)
            self.assertEqual(rows["Team"], f.name)
            self.assertEqual(rows["Program SHA-256"], f.row["digest"])
            for bad in (dict(generation=rows["Installation"]), dict(generation=None), dict(digest="0"*64),
                        dict(provider="whitewh.teams-other"), dict(values={"ignored": True})):
                for req in (attach, apply):
                    self.check(dict(req, **bad), "refused")
            self.check(dict(apply, expect="0"*64), "refused")
            self.assertEqual(before, snapshot())
            disabled, = f.dispatch("disable", id=f.name, generation=f.row["generation"])["providers"]
            self.check(attach, "refused")
            self.check(apply, "refused")
            f.dispatch("remove", id=f.name, generation=disabled["generation"])
            f.install()
            self.check(attach, "refused")
            self.check(apply, "refused")
            self.check(dict(apply, generation=f.row["generation"]), "refused")
            self.assertFalse(f.case.messages)

    def test_prior_default_and_named_plan_keep_the_same_journal_as_the_terminal(self):
        task = test_new_team.task("Measure release", pipeline="release")
        plan = dict(test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"],
                    phases=[dict(name="Publish", barrier=True, tasks=[task])])
        for revision, key in product(configure.PREVIOUS_DESKTOP_SHA256, (None, "release-1")):
            program = test_new_team.previous(configure.render(4, plan=plan), revision)
            expected = configure.desktop_variant(program, key) if key else program
            with self.subTest(key=key, revision=revision), self.team(key, program) as f:
                f.tick()
                attach, rows = self.review(self.request("attach"))
                self.assertEqual(rows["Team"], f.name)
                self.assertEqual(rows["Program SHA-256"], control.digest(expected))
                self.check(attach, "done")
                f.tool("attach", approve=True)
                f.click("approve")
                f.run_until("build")
                apply, rows = self.review(self.build())
                self.assertEqual(rows["Commit"], f.fixture.head)
                self.assertIn("pass", self.check(apply, "done")["message"])
                self.assertEqual(f.status("build")["status"], "applied")
                with installed.manager.local_tool(f.registry, f.name, control.digest(expected)) as host:
                    with host._lock():
                        self.assertEqual(host.db.execute("SELECT program FROM installation").fetchone()[0], expected)
                self.assertEqual(len(f.case.keys), 1)
                self.assertEqual(len(list(f.registry.glob("sessions-*"))), 1)

    def test_reviewed_build_survives_parallel_progress_and_cannot_approve_the_next_gate(self):
        task = test_new_team.task
        plan = dict(test_new_team.plan(), members=["Lead", "Writer", "Editor", "Reviewer"], phases=[
            dict(name="Client", barrier=True, tasks=[task("Package client", pipeline="release")]),
            dict(name="Manual", barrier=False, tasks=[
                task("Edit manual", owner=3),
                task("Package manual", owner=3, pipeline="release", deps=[2])])])
        with self.team("parallel", configure.render(4, plan=plan)) as f:
            f.tick()
            self.check(self.review(self.request("attach"))[0], "done")
            f.click("approve")
            f.run_until("build")
            request = self.build()
            apply, rows = self.review(request)
            self.assertEqual(rows["Action"], "Build for task #1, attempt 1")
            with installed.manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                with host._lock():
                    gate, revision = tool.console_gate._pending(host)
                f.click("phases")
                f.click("select", "2")
                f.click("approve")
                for _ in range(24):
                    idle = f.tick()["idle"]
                    with host._lock():
                        current, changed = tool.console_gate._pending(host)
                        self.assertEqual(current, gate)
                    if idle:
                        break
                else:
                    self.fail("The manual did not reach its own Build stage")
                self.assertGreater(changed, revision)
                checkpoint = host.state_dir / "checkpoint"
                with host._lock(), tool.console_gate.attention.snapshot(checkpoint) as db:
                    tasks = db.execute("SELECT data FROM task ORDER BY number LIMIT 4")
                    self.assertEqual([json.loads(data)["state"] for data, in tasks], ["gate", "accepted", "queued"])
                self.assertEqual(self.review(request), (apply, rows))
                self.assertIn("pass", self.check(apply, "done")["message"])
                f.run_until("build")
                # The same checkout, recipe and attempt now refer to another task.
                self.check(apply, "refused")
                following, rows = self.review(request)
                self.assertEqual(rows["Action"], "Build for task #3, attempt 1")
                self.assertNotEqual(following["expect"], apply["expect"])
                with host._lock(), tool.console_gate.attention.snapshot(checkpoint) as db:
                    next_gate = runner.source.checked_team(db, f.program.encode())["gate"]
                    self.assertNotEqual(next_gate["ticket"], gate["ticket"])
                    result = runner._read_result(host.db, gate["ticket"])
                    self.assertEqual(result["status"], "applied")
                    builds = db.execute("SELECT task,state,ticket,evidence FROM stage_run "
                                        "WHERE kind='build' ORDER BY task LIMIT 3")
                    self.assertEqual([tuple(row) for row in builds], [
                        (1, "passed", gate["ticket"], result["evidenceSha256"]),
                        (3, "gate", next_gate["ticket"], None)])
                    receipts = host.db.execute("SELECT ticket FROM whitewh_receipts LIMIT 2")
                    self.assertEqual([ticket for ticket, in receipts], [gate["ticket"]])

    def test_recover_attachment_only_looks_up_the_original_input_before_or_after_guest_commit(self):
        invoke_worker = installed.channel.Worker.invoke
        for committed in (False, True):
            with self.subTest(committed=committed), self.team("docs" if committed else None) as f:
                f.tick()
                attach = self.request("attach")
                lookup = self.request("recover-attach")
                self.check(lookup, "refused")
                apply, _ = self.review(attach)
                calls = []

                def interrupted(worker, host, method, event):
                    calls.append(method)
                    if committed:
                        self.assertEqual(invoke_worker(worker, host, method, event)["status"], "applied")
                    raise TimeoutError

                with patch.object(installed.channel.Worker, "invoke", interrupted):
                    self.assertEqual(tool.handle(apply)["status"], "unknown")
                self.assertEqual(calls, ["notify"])
                with self.assertRaisesRegex(ValueError, "unresolved input"):
                    f.tick()
                self.assertIn("Recover attachment", self.check(attach, "refused")["message"])
                self.check(apply, "refused")
                recover, rows = self.review(lookup)
                self.assertIn("without resending", rows["Effect"])
                self.assertEqual(rows["Attachment attempt"], "1")
                self.assertNotEqual(recover["expect"], apply["expect"])
                self.check(dict(recover, expect=apply["expect"]), "refused")

                def lost_lookup(worker, host, method, event):
                    calls.append(method)
                    result = invoke_worker(worker, host, method, event)
                    calls.append(result["status"])
                    raise TimeoutError

                with patch.object(installed.channel.Worker, "invoke", lost_lookup):
                    self.assertEqual(tool.handle(recover)["status"], "unknown")
                self.assertEqual(calls, ["notify", "outcome", "applied" if committed else "absent"])
                self.assertEqual(self.review(lookup)[0], recover)
                reply = self.check(recover, "done" if committed else "refused")
                self.check(recover, "refused")
                self.assertIn("idle", f.tick())
                with installed.manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                    with host._lock(), tool.console_gate.attention.snapshot(host.state_dir / "checkpoint") as db:
                        note, = host.db.execute("SELECT status,guest FROM notifications")
                        self.assertEqual(note["status"], "applied" if committed else "refused")
                        self.assertEqual(db.execute("SELECT count(*) FROM decision WHERE request=?",
                                                    (note["guest"],)).fetchone()[0], int(committed))
                        self.assertFalse(host.unsettled())
                if committed:
                    self.assertIn("attached", reply["message"])
                    self.check(attach, "refused")
                else:
                    self.assertIn("Review Attach tools separately", reply["message"])
                    fresh, rows = self.review(attach)
                    self.assertEqual(rows["Attachment attempt"], "2")
                    self.assertNotEqual(fresh["expect"], apply["expect"])
                    self.check(apply, "refused")
                    self.check(fresh, "done")
                self.assertIn("idle", f.tick())

    def test_attachment_lookup_cannot_admit_input_if_the_notification_is_lost_after_review(self):
        with self.team() as f:
            f.tick()
            attach, _ = self.review(self.request("attach"))
            with patch.object(installed.manager._ToolJournal, "_worker", side_effect=TimeoutError):
                self.assertEqual(tool.handle(attach)["status"], "unknown")
            recover, _ = self.review(self.request("recover-attach"))
            notify = installed.manager._ToolJournal.notify

            def lost_row(host, request, value, **options):
                with host._lock(), host.db:
                    host.db.execute("DELETE FROM notifications WHERE request=?", (request,))
                return notify(host, request, value, **options)

            with patch.object(installed.manager._ToolJournal, "notify", lost_row), \
                    patch.object(installed.channel.Worker, "invoke", side_effect=AssertionError) as invoked:
                self.assertEqual(tool.handle(recover)["status"], "unknown")
                invoked.assert_not_called()
            self.check(self.request("recover-attach"), "refused")
            self.check(self.request("attach"), "refused")
            self.check(attach, "refused")

    def test_renewal_preserves_an_interrupted_attachment_and_requires_fresh_lookup_consent(self):
        with self.team() as f:
            f.tick()
            attach, _ = self.review(self.request("attach"))
            with patch.object(installed.manager._ToolJournal, "_worker", side_effect=TimeoutError):
                self.assertEqual(tool.handle(attach)["status"], "unknown")
            lookup = self.request("recover-attach")
            old, _ = self.review(lookup)
            deadline = self.renew()
            self.check(old, "refused")
            fresh, rows = self.review(lookup)
            self.assertNotEqual(fresh["expect"], old["expect"])
            self.assertEqual(rows["Approval expires"], time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime(deadline)))
            self.assertIn("did not take effect", self.check(fresh, "refused")["message"])
            self.check(attach, "refused")
            next_attach, rows = self.review(self.request("attach"))
            self.assertEqual(rows["Attachment attempt"], "2")
            self.check(next_attach, "done")

    def test_renewal_keeps_named_build_evidence_and_fences_old_desktop_and_terminal_land_reviews(self):
        with self.team("release-1", test_new_team.previous(configure.BASE.read_bytes(), "e171a0aca")) as f:
            target, args = f.publish()
            apply, _ = self.review(self.build())
            with patch.object(installed.manager._ToolJournal, "notify", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            pending = f.status("build")["scope"]
            self.assertEqual(pending["outcome"], "unconfirmed")
            recover = self.attempt("recover", "build")
            old, _ = self.review(recover)
            deadline = self.renew()
            self.assertEqual(f.status("build")["scope"], dict(pending, expires=deadline))
            self.check(old, "refused")
            self.check(apply, "refused")
            fresh, rows = self.review(recover)
            self.assertEqual(rows["Evidence SHA-256"], pending["evidenceSha256"])
            self.check(fresh, "done")
            f.run_until("land")
            build = f.status("build")["scope"]
            self.assertEqual(build["evidenceSha256"], pending["evidenceSha256"])
            land = self.request("land", repo=str(f.repo), head="", branch=target, feature="", policy=None)
            old, _ = self.review(land)
            old_cli = f.tool("land", *args, "--branch", target)["scopeSha256"]
            deadline = self.renew()
            self.assertEqual(f.status("build")["scope"], dict(build, expires=deadline))
            self.check(old, "refused")
            with self.assertRaisesRegex(control.Refused, "changed_proposal"):
                installed.console.installed(["land", *f.inputs, *map(str, args), "--branch", target,
                                             "--expect", old_cli])
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.base)
            fresh, rows = self.review(land)
            self.assertNotEqual(fresh["expect"], old["expect"])
            self.assertEqual(rows["Build evidence SHA-256"], build["evidenceSha256"])
            self.assertIn("confirmed", self.check(fresh, "done")["message"])
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.head)
            self.check(fresh, "refused")
            f.run_until(None)
            self.assertEqual(len(f.case.keys), 1)

    @unittest.skipUnless(sys.platform == "linux", "Linux toolchain")
    def test_missing_build_tools_are_actionable_without_reserving_the_attempt(self):
        with self.team("release-1") as f:
            f.publish()
            request = self.build()
            raw = json.dumps(request).encode()
            before = {p: control.digest(p.read_bytes()) for p in f.registry.rglob("*") if p.is_file()}
            binary = runner.sandbox._binary

            def missing(path):
                if path.name == "cc":
                    raise FileNotFoundError("private diagnostic" * 1000)
                return binary(path)

            with patch.object(runner.sandbox, "_binary", side_effect=missing), \
                    patch.object(runner.sandbox, "execute", side_effect=AssertionError):
                reply = tool.response(raw)
                self.assertEqual(reply, dict(status="refused", message=(
                    "Build for task #1, attempt 1. Missing cc (build). "
                    "Ask for the approved system C or C++ compiler. Choose Review action again to recheck.")))
                apply = tool.response(json.dumps(dict(request, expect="a" * 64)).encode())
                self.assertEqual(apply["status"], "refused")
                self.assertNotIn("cc (build)", apply["message"])
            self.assertEqual(before, {p: control.digest(p.read_bytes()) for p in f.registry.rglob("*") if p.is_file()})
            self.assertEqual(f.status("build")["status"], "missing")
            apply, _ = self.review(request)
            self.assertIn("pass", self.check(apply, "done")["message"])

    @unittest.skipUnless(sys.platform == "linux", "Linux toolchain")
    def test_missing_build_tools_withdrawn_on_recipe_replacement_or_pause(self):
        with self.team() as f:
            f.publish()
            raw = json.dumps(self.build()).encode()

            def replace():
                f.fixture.recipe.rename(f.fixture.recipe.with_suffix(".old"))
                f.fixture.save()

            for change, code in ((replace, "changed_proposal"), (lambda: f.click("pause"), "inactive_gate")):
                def missing(path):
                    if path.name == "cc":
                        change()
                    raise FileNotFoundError

                with patch.object(runner.sandbox, "_binary", side_effect=missing):
                    reply = tool.response(raw)
                self.assertEqual(reply, dict(status="refused", message=tool.MESSAGES[code]))

    @unittest.skipUnless(sys.platform == "linux", "Linux toolchain")
    def test_missing_build_tools_withdrawn_if_another_review_spends_the_attempt(self):
        with self.team() as f:
            f.publish()
            request = self.build()
            apply, _ = self.review(request)
            binary = runner.sandbox._binary

            def missing(path):
                if path.name == "cc":
                    with patch.object(runner.sandbox, "_binary", binary), \
                            patch.object(runner, "_measure", side_effect=TimeoutError):
                        self.assertEqual(tool.handle(apply)["status"], "unknown")
                    raise FileNotFoundError
                return binary(path)

            with patch.object(runner.sandbox, "_binary", side_effect=missing):
                reply = tool.response(json.dumps(request).encode())
            self.assertEqual(reply, dict(status="refused", message=tool.MESSAGES["already_reserved"]))
            self.assertEqual(f.status("build")["status"], "unconfirmed")

    def test_failed_probe_proves_no_admission_and_needs_new_review(self):
        with self.team() as f:
            f.publish()
            request = self.build()
            apply, _ = self.review(request)
            with patch.object(runner.backend(), "execute", side_effect=runner.ReviewError("sandbox_unavailable")):
                reply = tool.handle(apply)
            self.assertEqual(reply["status"], "refused")
            self.assertIn("sandbox", reply["message"])
            self.assertEqual(f.status("build")["status"], "missing")
            fresh, _ = self.review(request)
            self.assertEqual(fresh, apply)
            self.assertIn("pass", self.check(fresh, "done")["message"])
            self.check(request, "refused")

    def test_interruption_after_build_reservation_cannot_prove_absence(self):
        with self.team() as f:
            f.publish()
            request = self.build()
            apply, _ = self.review(request)
            with patch.object(runner, "_measure", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.assertEqual(f.status("build")["status"], "unconfirmed")
            self.check(request, "refused")
            self.check(apply, "refused")
            self.check(self.attempt("recover", "build"), "refused")
            status = self.check(self.attempt("status", "build"), "done")
            self.assertIn("Do not repeat", status["message"])

    def test_fresh_build_and_exact_local_branch_update(self):
        with self.team() as f:
            target, _ = f.publish()
            request = self.build()
            apply, rows = self.review(request)
            self.assertEqual(rows["Commit"], f.fixture.head)
            self.assertEqual(rows["Git checkout"], str(f.repo))
            self.assertEqual(rows["Recipe SHA-256"], control.digest(f.fixture.recipe.read_bytes()))
            self.assertIn("25 seconds", rows["Build"])
            self.assertIn("unit", rows["Suite 1"])
            self.assertIn("smoke", rows["Suite 2"])
            self.assertEqual(f.status("build")["status"], "missing")
            # A different form, even with the same resolved commit, needs a new review.
            self.check(dict(apply, values=dict(apply["values"], head=f.fixture.head)), "refused")
            f.fixture.spec["build"]["seconds"] += 1
            f.fixture.save()
            self.check(apply, "refused")
            self.assertEqual(f.status("build")["status"], "missing")
            apply, _ = self.review(request)
            self.assertIn("pass", self.check(apply, "done")["message"])
            self.check(apply, "refused")
            f.run_until("land")
            land = self.request("land", repo=str(f.repo), head=f.fixture.head, branch=target, feature="", policy=None)
            apply, rows = self.review(land)
            self.assertEqual((rows["Local branch"], rows["Previous commit"]), (target, f.fixture.base))
            self.assertEqual(rows["Commit"], f.fixture.head)
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.base)
            self.assertIn("confirmed", self.check(apply, "done")["message"])
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.head)
            self.assertIn("confirmed", self.check(self.attempt("status", "land"), "done")["message"])
            f.run_until(None)

    def test_measured_merge_requires_the_reviewed_feature_commit(self):
        with self.team() as f:
            target, old, feature, head = f.publish_candidate()
            build, rows = self.review(self.build())
            self.assertEqual(rows["Commit"], head)
            self.assertIn("pass", self.check(build, "done")["message"])
            f.run_until("land")

            fields = dict(repo=str(f.repo), head=head, branch=target, policy=None)
            self.check(self.request("land", **fields), "refused")
            for wrong in ("", feature[:12], old):
                self.check(self.request("land", **fields, feature=wrong), "refused")
            land = self.request("land", **fields, feature=feature)
            apply, rows = self.review(land)
            tree = runner.git(f.repo, "rev-parse", "HEAD^{tree}").strip().decode()
            self.assertEqual((rows["Previous commit"], rows["Feature commit"]), (old, feature))
            self.assertEqual((rows["Merge base"], rows["Measured tree"]), (f.fixture.base, tree))
            self.check(dict(apply, values=dict(fields, feature=f.fixture.base)), "refused")
            self.assertEqual(f.status("land")["status"], "absent")
            self.assertEqual(integration.tracked(f.repo, target), old)

            self.assertIn("confirmed", self.check(apply, "done")["message"])
            self.check(apply, "refused")
            self.assertEqual(f.status("land")["status"], "confirmed")
            self.assertEqual(integration.tracked(f.repo, target), head)
            self.assertEqual(runner.git(f.repo, "reflog", "show", "-2", "--format=%H", target).decode().split(),
                             [head, old])
            f.run_until(None)

    def test_checked_merge_rejects_a_moved_tip_then_recovers_only_the_notification(self):
        with self.team() as f:
            (f.repo / "ready.py").write_text("print('checked')\n", encoding="utf-8")
            runner.git(f.repo, "add", "ready.py")
            runner.git(f.repo, "commit", "--amend", "--no-edit")
            f.fixture.head = runner.git(f.repo, "rev-parse", "HEAD").strip().decode()
            policy = f.case.root / "land.json"
            policy.write_bytes(runner.canonical(dict(installed.test_landing_check.policy(0), exits={"0": "accepted"})))
            policy.chmod(0o600)
            target, old, feature, head = f.publish_candidate()
            self.check(self.review(self.build())[0], "done")
            f.run_until("land")
            land = self.request("land", repo=str(f.repo), head=head, branch=target,
                                feature=feature, policy=str(policy))
            apply, rows = self.review(land)
            self.assertEqual(rows["Committed script"], "ready.py")
            self.assertEqual(rows["Feature commit"], feature)
            runner.git(f.repo, "update-ref", target, f.fixture.base, old)
            self.check(apply, "refused")
            self.assertEqual(f.status("land")["status"], "absent")
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.base)

            runner.git(f.repo, "update-ref", target, old, f.fixture.base)
            apply, _ = self.review(land)
            with patch.object(installed.manager._ToolJournal, "notify", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.assertEqual(integration.tracked(f.repo, target), head)
            self.assertIn("confirmed", self.check(self.attempt("status", "land"), "done")["message"])
            self.check(apply, "refused")
            recover, saved = self.review(self.attempt("recover", "land"))
            for name in ("Previous commit", "Feature commit", "Measured tree", "Merge base"):
                self.assertEqual(saved[name], rows[name])
            with patch.object(integration, "_publish", side_effect=AssertionError):
                self.assertEqual(tool.handle(recover)["status"], "done")
            f.run_until(None)

    def test_interrupted_merge_can_cancel_only_the_pending_update(self):
        with self.team() as f:
            target, old, feature, head = f.publish_candidate()
            self.check(self.review(self.build())[0], "done")
            f.run_until("land")
            land = self.request("land", repo=str(f.repo), head=head, branch=target, feature=feature, policy=None)
            apply, _ = self.review(land)
            with patch.object(integration, "advance", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.check(apply, "refused")
            cancel, rows = self.review(self.request("cancel", task="1", attempt="1"))
            self.assertEqual((rows["Recorded outcome"], rows["Feature commit"]), ("queued", feature))
            self.assertIn("cancelled", self.check(cancel, "done")["message"])
            self.check(cancel, "refused")
            self.assertEqual(integration.tracked(f.repo, target), old)

    def test_command_lost_reply_is_looked_up_on_the_named_installation(self):
        with self.team("docs") as f:
            _, repo, _, head, _, policy = f.command_inputs()
            ask = self.request("command", repo=str(repo), head=head, policy=str(policy))
            apply, rows = self.review(ask)
            self.assertEqual(rows["Policy SHA-256"], control.digest(policy.read_bytes()))
            self.assertEqual(rows["Committed script"], "ready.py")
            self.assertIn("7 accepted", rows["Exit decisions"])
            original = installed.channel.Worker.invoke

            def lost_reply(worker, host, method, event):
                result = original(worker, host, method, event)
                if method == "notify":
                    raise TimeoutError("private diagnostic")
                return result

            with patch.object(installed.channel.Worker, "invoke", lost_reply):
                reply = tool.handle(apply)
                self.assertEqual(reply["status"], "unknown")
                self.assertNotIn("private diagnostic", str(reply))
            self.check(apply, "refused")
            status = self.attempt("status", "command")
            self.assertIn("Recover result", self.check(status, "unknown")["message"])
            recover, rows = self.review(self.attempt("recover", "command"))
            self.assertIn("without resending", rows["Effect"])
            self.assertIn("accepted", self.check(recover, "done")["message"])
            self.assertIn("applied", self.check(status, "done")["message"])
            self.check(recover, "refused")
            f.run_until(None)

    def test_saved_build_receipt_and_cancelled_land_cannot_replay(self):
        with self.team() as f:
            target, _ = f.publish()
            apply, _ = self.review(self.build())
            with patch.object(installed.manager._ToolJournal, "notify", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.check(apply, "refused")
            saved = f.status("build")["scope"]
            self.assertEqual(saved["outcome"], "unconfirmed")
            recover, rows = self.review(self.attempt("recover", "build"))
            self.assertEqual(rows["Evidence SHA-256"], saved["evidenceSha256"])
            self.check(recover, "done")
            self.assertEqual(f.status("build")["scope"]["evidenceSha256"], saved["evidenceSha256"])
            f.run_until("land")
            land = self.request("land", repo=str(f.repo), head="", branch=target, feature="", policy=None)
            apply, _ = self.review(land)
            with patch.object(integration, "advance", side_effect=TimeoutError):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.check(apply, "refused")
            cancel, rows = self.review(self.request("cancel", task="1", attempt="1"))
            self.assertEqual(rows["Recorded outcome"], "queued")
            self.assertEqual(rows["Previous commit"], f.fixture.base)
            self.assertIn("cancelled", self.check(cancel, "done")["message"])
            self.check(cancel, "refused")
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.base)

    def test_disabling_the_team_between_suites_blocks_launch_and_credit(self):
        with self.team() as f:
            target, _ = f.publish()
            apply, _ = self.review(self.build())
            with installed.manager.local_tool(f.registry, f.name, f.row["digest"]) as host:
                root = host.root
                with host._lock():
                    ticket = tool.console_gate._pending(host)[0]["ticket"]
            original = runner.backend().execute
            launched = []

            def disable(*args, **kwargs):
                result = original(*args, **kwargs)
                if len(args) > 2:
                    launched.append(args[2].get("name", "build"))
                    if launched[-1] == "unit":
                        f.dispatch("disable", id=f.name, generation=f.row["generation"])
                return result

            with patch.object(runner.backend(), "execute", disable):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.assertEqual(launched, ["build", "unit"])
            saved = runner.status(root, ticket)
            self.assertEqual(saved["status"], "unconfirmed")
            self.assertNotIn("receipt", saved)
            self.check(apply, "refused")
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.base)

    def test_quarantine_recheck_needs_a_new_attempt_and_shares_the_step_deadline(self):
        with self.team() as f:
            f.publish()
            f.fixture.spec["suites"][0]["retries"] = 1
            f.fixture.save()
            self.check(self.build(recheck=True), "refused")
            apply, rows = self.review(self.build())
            self.assertIn("25 seconds", rows["Build"])
            self.assertIn("retries 1", rows["Suite 1"])
            execute = runner.backend().execute
            calls = []

            def flaky(*args, **kwargs):
                started = time.monotonic()
                result = execute(*args, **kwargs)
                if len(args) > 2 and args[2].get("name") == "unit":
                    calls.append(kwargs["deadline"] - started)
                    if len(calls) == 1:
                        return dict(result[0], state="failed", exit=1), b""
                return result

            with patch.object(runner.backend(), "execute", flaky):
                self.assertIn("fail", tool.handle(apply)["message"])
            self.assertEqual(len(calls), 2)
            # The next attempt has only the remaining execution budget.
            # Its wall deadline can move while waiting for the journal.
            self.assertTrue(0 < calls[1] < calls[0] <= f.fixture.spec["suites"][0]["seconds"])
            f.run_until("build")
            self.check(self.build(), "refused")
            apply, rows = self.review(self.build(recheck=True))
            self.assertEqual(rows["Release quarantine on pass"], "unit")
            self.assertIn("attempt 2", rows["Action"])
            self.assertIn("retries 0", rows["Suite 1"])
            self.assertIn("pass", self.check(apply, "done")["message"])
            self.assertIn("applied", self.check(self.attempt("status", "build", "2"), "done")["message"])

    def test_uncertain_git_write_after_a_reviewed_policy_is_never_replayed(self):
        with self.team() as f:
            # Create an eligible direct child of the target with one check.
            (f.repo / "ready.py").write_text("print('checked')\n", encoding="utf-8")
            runner.git(f.repo, "add", "ready.py")
            runner.git(f.repo, "commit", "--amend", "--no-edit")
            f.fixture.head = runner.git(f.repo, "rev-parse", "HEAD").strip().decode()
            policy = f.case.root / "land.json"
            policy.write_bytes(runner.canonical(dict(installed.test_landing_check.policy(0), exits={"0": "accepted"})))
            policy.chmod(0o600)
            target, _ = f.publish()
            self.check(self.review(self.build())[0], "done")
            f.run_until("land")
            land = self.request("land", repo=str(f.repo), head="", branch=target, feature="", policy=str(policy))
            apply, rows = self.review(land)
            self.assertEqual(rows["Committed script"], "ready.py")
            self.assertEqual(rows["Policy SHA-256"], control.digest(policy.read_bytes()))
            publish = integration._publish

            def lose_confirmation(*args):
                publish(*args)
                raise TimeoutError

            with patch.object(integration, "_publish", lose_confirmation):
                self.assertEqual(tool.handle(apply)["status"], "unknown")
            self.assertEqual(integration.tracked(f.repo, target), f.fixture.head)
            self.check(apply, "refused")
            self.check(self.attempt("recover", "land"), "refused")
            self.check(self.request("cancel", task="1", attempt="1"), "refused")
            self.assertIn("Do not repeat", self.check(self.attempt("status", "land"), "unknown")["message"])
