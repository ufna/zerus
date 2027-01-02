"""Read-only, offline WhiteWh recipe preflight."""

from contextlib import closing, redirect_stderr, redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import runner
import tools


@unittest.skipUnless(sys.platform == "linux", "Linux recipe")
class _Recipe(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.path = self.root / "private-recipe.json"
        self.save(["cc", "artifact", "node", "cc", "rustc"])
        for module, name in ((runner.sandbox, "execute"), (runner, "git")):
            self.mock(module, name, side_effect=AssertionError(name))

    def mock(self, module, name, **options):
        manager = patch.object(module, name, **options)
        self.addCleanup(manager.stop)
        return manager.start()

    def save(self, names):
        steps = []
        for i, name in enumerate(names):
            command = "/artifact" if name == "artifact" else "/usr/bin/" + name
            attrs = dict(name=f"private-{i}", paths=["private-src/"]) if i else dict(output="private-output")
            steps.append(dict(argv=[command, "private-argument"], seconds=1, memoryMiB=64, **attrs))
        self.steps = steps
        self.raw = json.dumps(dict(version=1, cacheSeconds=0, build=steps[0], suites=steps[1:])).encode()
        self.write(self.raw)

    def write(self, raw):
        self.path.write_bytes(raw)
        self.path.chmod(0o600)
        self.digest = hashlib.sha256(raw).hexdigest()

    def report(self, expected, *extra, path=None, digest=None):
        output, error = StringIO(), StringIO()
        with redirect_stdout(output), redirect_stderr(error):
            code = tools.main(["--recipe", str(path or self.path), "--recipe-sha256", digest or self.digest, *extra])
        self.assertEqual(code, expected)
        self.assertEqual((output if expected == 2 else error).getvalue(), "")
        result = error.getvalue() or output.getvalue()
        self.assertNotIn("private-", result)
        self.assertNotIn(str(self.root), result)
        self.assertLessEqual(len(result.encode()), 4096)
        return json.loads(result)


class Tools(_Recipe):
    def setUp(self):
        super().setUp()
        self.binary = self.mock(runner.sandbox, "_binary", return_value="b" * 64)
        self.runtime = self.mock(runner.sandbox, "_trusted", return_value=self.root.stat())
        self.mock(Path, "is_dir", return_value=True)  # Include optional /usr/libexec.
        self.mock(subprocess, "Popen", side_effect=AssertionError("Popen"))

    def test_exact_pins_and_implicit_runtime_only_for_noncompilers(self):
        self.save(["node", "artifact", "python3"])
        result = self.report(0)
        job = runner.Job("", self.root, "", self.path)
        _, digest, identity = runner._recipe(job, self.root / "operator")
        self.assertEqual(result, dict(status="checked", issues=[], stepCount=3,
                                      recipeSha256=digest, recipeFile=identity))
        self.assertEqual([call.args[0] for call in self.binary.call_args_list],
                         [Path("/usr/bin") / n for n in ("bwrap", "node", "python3")])
        self.runtime.assert_called_once_with(Path("/usr/lib"), directory=True)

    def test_all_failures_scoped_to_affected_steps_preserving_runner_refusal(self):
        def binary(path):
            failures = {"cc": FileNotFoundError(), "as": FileNotFoundError(),
                        "node": ValueError("untrusted_tool"), "rustc": ValueError("changed_tool"),
                        "python3": PermissionError("private-path"), "bwrap": ValueError("private-data")}
            if path.name in failures:
                raise failures[path.name]
            return "a" * 64

        self.binary.side_effect = binary
        self.runtime.side_effect = [ValueError("untrusted_system_path"), FileNotFoundError(), self.root.stat()]
        result = self.report(1)
        self.assertEqual(result["status"], "blocked")
        failures = {s["name"]: (s["status"], s.get("reason"), s["steps"]) for s in result["issues"]}
        self.assertEqual(failures, {
            "as": ("missing", None, [0, 3, 4]), "cc": ("missing", None, [0, 3]),
            "node": ("rejected", "untrusted_tool", [2]), "rustc": ("rejected", "changed_tool", [4]),
            "python3": ("rejected", "unreadable", list(range(5))),
            "bwrap": ("rejected", "unreadable", list(range(5))),
            "include": ("missing", None, [0, 3, 4]),
            "lib": ("rejected", "untrusted_system_path", list(range(5))),
        })
        self.assertTrue(all(s["offer"] for s in result["issues"]))
        with self.assertRaisesRegex(ValueError, "private-data"):
            runner.sandbox.toolchain(self.steps)

    def test_ordinary_runner_still_pins_exact_tools_and_raises_bad_runtime(self):
        def missing(path):
            if path.name in {"as", "node", "cc"}:
                raise FileNotFoundError()
            return "a" * 64

        self.binary.side_effect = missing
        platform = runner.sandbox.toolchain(self.steps)
        self.assertEqual(platform["missing"], ["as", "cc", "node"])
        self.assertEqual(list(platform["tools"]), ["bwrap", "ld", "python3", "rustc"])
        self.assertEqual(list(platform["runtime"]), ["/usr/lib", "/usr/include", "/usr/libexec"])
        self.runtime.side_effect = FileNotFoundError
        with self.assertRaises(FileNotFoundError):
            runner.sandbox.toolchain(self.steps)

    def test_maximum_report(self):
        self.save(["cc", *sorted(runner.sandbox.TOOLS - {"cc"})])
        spec = json.loads(self.raw)
        spec["build"].update(argv=["/usr/bin/cc"], sha256="d" * 64, units=dict(
            sources=["one.c", "two.c"], headers=[], cacheSeconds=60, backend="ccache"))
        self.write(json.dumps(spec).encode())
        self.binary.side_effect = self.runtime.side_effect = ValueError("untrusted_system_path")
        result = self.report(1)
        self.assertEqual((result["stepCount"], len(result["issues"])), (9, 16))
        self.assertEqual(self.binary.call_count, 13)
        self.assertEqual(self.runtime.call_count, 3)
        advice = tools.missing_advice(spec, [i["name"] for i in result["issues"] if i["kind"] == "tool"])
        self.assertIn("ccache (build)", advice)
        self.assertLessEqual(len(advice), 380)
        self.assertNotIn("private", advice)
        self.assertNotIn("/", advice)

    def test_installed_advice_uses_only_required_executables_and_recipe_positions(self):
        spec = json.loads(self.raw)
        self.assertEqual(tools.missing_advice(spec, ["node", "as", "cc", "bwrap"]),
                         "Missing as (build, suites 3, 4), bwrap (all steps), cc (build, suite 3), "
                         "node (suite 2). Ask your administrator for these system tools.")
        for invalid in (["private-argument"], ["cc", "cc"], ["clang"], ["cc", "lib"], [], ["x" * 10000]):
            with self.assertRaisesRegex(runner.ReviewError, "^invalid_prerequisites$"):
                tools.missing_advice(spec, invalid)

    def test_selected_tools_keep_recipe_numbers_and_omit_skipped_steps(self):
        spec = json.loads(self.raw)
        self.assertEqual(tools.missing_advice(spec, ["cc", "as"], selected=("private-3", "private-4")),
                         "Missing as (all steps), cc (build, suite 3). Ask your administrator for these system tools.")
        for selected in (("private-1",), ("private-2", "unknown"), ("private-3", "private-2")):
            with self.assertRaisesRegex(runner.ReviewError, "^invalid_prerequisites$"):
                tools.missing_advice(spec, ["node"], selected=selected)

    def test_recipe_change_during_probe_even_with_identical_bytes(self):
        def swap(path):
            self.binary.side_effect = None
            self.path.rename(self.root / "old")
            self.write(self.raw)
            return "a" * 64

        self.binary.side_effect = swap
        self.assertEqual(self.report(2), {"error": "changed_recipe"})

    def test_prepare_recheck_pins_recipe_before_capturing_only_system_selectors(self):
        root = self.root / "operator"
        report = tools.check(self.path, self.digest, root=root)
        self.binary.reset_mock()
        check = tools.prepare_recheck(self.path, report, root=root)
        self.binary.assert_not_called()
        self.path.rename(self.root / "old")
        self.write(self.raw)
        with self.assertRaisesRegex(runner.ReviewError, "changed_recipe"):
            tools.prepare_recheck(self.path, report, root=root)
        self.binary.assert_not_called()
        with patch.object(tools, "_recipe", side_effect=AssertionError), \
                patch.object(runner.sandbox, "_requirements", wraps=runner.sandbox._requirements) as lookup:
            self.binary.side_effect = FileNotFoundError
            result = check()
        self.assertEqual(lookup.call_args.args[0], [{"argv": [s["argv"][0]]} for s in self.steps])
        self.assertEqual(result["status"], "blocked")
        self.assertNotIn("private-", str(result))
        self.assertNotIn(self.digest, str(result))

    def test_invalid_cli_and_unreviewed_or_unsafe_recipes_never_probe(self):
        self.report(2, "--private-command")
        self.report(2, "--recipe", "/private-path")
        self.report(2, digest="private-secret")
        self.report(2, digest="0" * 64)
        self.report(2, path=Path("relative"))
        self.path.chmod(0o644)
        self.report(2)
        self.path.chmod(0o600)
        self.root.chmod(0o755)
        self.report(2)
        self.root.chmod(0o700)
        link = self.root / "symlink"
        link.symlink_to(self.path)
        self.report(2, path=link)
        marker = self.root / ".git"
        marker.mkdir()
        self.report(2)
        marker.rmdir()
        for bad in (b'{', b'{"a":1,"a":2}', b' ' * 32769, self.raw.replace(b"/usr/bin/cc", b"/private-cc"),
                    self.raw.replace(b"/usr/bin/cc", b"/usr/bin/sh")):
            self.write(bad)
            self.report(2)
        self.binary.assert_not_called()
        self.runtime.assert_not_called()


class GateTools(_Recipe):
    def setUp(self):
        super().setUp()
        import test_whitewh

        self.operator = self.root / "private-operator"
        program = runner.source.PROGRAM
        machine = str(uuid.uuid4())
        targets = [dict(machine=machine, slots=[dict(agent="codex", folder="/private-folder")]) for _ in range(4)]
        review = dict(package="whitewh.teams", project=str(uuid.uuid4()), targets=targets,
                      sha256=runner._sha(program.read_bytes()), expires=int(time.time()) + 600, limit=64)
        host = runner.source.session_host.Host
        self.host = host.prepare(self.operator, program, review, cli="/usr/bin/false")
        self.addCleanup(self.host.close)
        with self.host.db:
            self.host.db.execute("UPDATE installation SET state='active'")
        self.host.state_dir.mkdir(mode=0o700)
        app = self.app = test_whitewh.WhiteWh()
        self.addCleanup(app.doCleanups)
        app.setUp()
        app.path = self.host.state_dir / "checkpoint"
        app.owner.targets = list(self.host.targets)
        app.click("add", "private-task")
        app.use(1, "release")
        app.click("approve")
        report = app.state("build")
        self.ticket, self.revision = report["ticket"], report["revision"]
        self.args = ["--operator", str(self.operator), "--ticket", self.ticket]
        for name in ("__init__", "_run", "step", "notify", "pump"):
            self.mock(host, name, side_effect=AssertionError(name))

    def snapshot(self):
        return {p.relative_to(self.operator): (p.stat().st_mtime_ns, p.read_bytes())
                for p in self.operator.rglob("*") if p.is_file()}

    def current(self, task=1, attempt=1, **pins):
        return tools.current_gate(self.operator, task, attempt, self.path, self.digest, **pins)

    def test_missing_tool_is_linked_to_exact_steps_without_copying_recipe_or_contacting_owner(self):
        self.save(["node", "python3", "node", "artifact"])
        before = self.snapshot()
        self.mock(subprocess, "Popen", side_effect=AssertionError("Popen"))
        resolve = Path.resolve

        def absent(path, *args, **kwargs):
            if path == Path("/usr/bin/node"):
                raise FileNotFoundError("private-target")
            return resolve(path, *args, **kwargs)

        with patch.object(Path, "resolve", absent):
            result = self.report(1, *self.args)
            self.assertEqual(self.current(generation=self.host.generation, revision=self.revision), result)
        self.assertEqual((result["task"], result["attempt"], result["stepCount"]), (1, 1, 4))
        missing = next(issue for issue in result["issues"] if issue["name"] == "node")
        self.assertEqual((missing["status"], missing["kind"], missing["steps"]), ("missing", "tool", [0, 2]))
        for value in (self.ticket, self.host.generation, "/usr/bin", "private-"):
            self.assertNotIn(value, str(result))
        self.assertEqual(self.snapshot(), before)

    def test_available_tools_and_real_cli_match_whole_recipe_check(self):
        self.save(["python3", "artifact"])
        before = self.snapshot()
        with patch.object(runner.sandbox, "_binary", return_value="b" * 64):
            self.assertEqual(self.report(0, *self.args), dict(tools.check(self.path, self.digest), task=1, attempt=1))
        expected = tools.check(self.path, self.digest)
        result = subprocess.run([sys.executable, "-IB", tools.__file__, "--recipe", str(self.path),
                                 "--recipe-sha256", self.digest, *self.args],
                                capture_output=True, timeout=15, cwd=self.root)
        self.assertEqual((result.returncode, result.stderr), (int(bool(expected["issues"])), b""))
        self.assertEqual(json.loads(result.stdout), dict(expected, task=1, attempt=1))
        self.assertEqual(self.snapshot(), before)

    def test_wrong_ticket_or_queue_item_and_incomplete_cli_never_probe(self):
        probe = self.mock(runner.sandbox, "_binary", side_effect=AssertionError("unexpected tool"))
        prior = self.snapshot()
        for extra in (self.args[:2], self.args[2:], self.args * 2,
                      [*self.args[:3], "private-ticket"], [*self.args[:3], uuid.uuid4().hex]):
            self.report(2, *extra)
        for pins in (dict(task=2), dict(attempt=2), dict(task=True), dict(generation=str(uuid.uuid4())),
                     dict(revision=self.revision + 1), dict(revision=True)):
            with self.subTest(pins=pins), self.assertRaises(runner.ReviewError):
                self.current(**pins)
        inside = self.operator / "private-recipe.json"
        inside.write_bytes(self.raw)
        inside.chmod(0o600)
        self.assertEqual(self.report(2, *self.args, path=inside), {"error": "external_recipe_required"})
        inside.unlink()
        self.assertEqual(self.snapshot(), prior)
        probe.assert_not_called()

    def test_build_row_must_match_the_active_task_and_stage(self):
        self.mock(runner.sandbox, "_binary", side_effect=AssertionError("unexpected tool"))
        with closing(sqlite3.connect(self.app.path)) as db:
            item = json.loads(db.execute("SELECT data FROM task WHERE number=1").fetchone()[0])
            for fields in (dict(n=2), dict(index=0), dict(pipeline="docs")):
                with db:
                    db.execute("UPDATE task SET data=? WHERE number=1", (json.dumps(dict(item, **fields)),))
                self.assertEqual(self.report(2, *self.args), {"error": "changed_gate"})

    def test_busy_or_unrecovered_operator_is_left_alone(self):
        self.mock(runner.sandbox, "_binary", side_effect=AssertionError("unexpected tool"))
        with self.host._lock(seconds=1):
            self.report(2, *self.args)
        self.app.path.with_name("checkpoint-journal").write_bytes(b"private-incomplete")
        before = self.snapshot()
        self.report(2, *self.args)
        self.assertEqual(self.snapshot(), before)

    def test_expired_unknown_or_already_reserved_gate_is_never_repaired(self):
        self.mock(runner.sandbox, "_binary", side_effect=AssertionError("unexpected tool"))
        with self.host.db as db:
            db.execute("CREATE TABLE whitewh_runs(ticket TEXT PRIMARY KEY)")
            db.execute("INSERT INTO whitewh_runs VALUES(?)", (self.ticket,))
        before = self.snapshot()
        self.assertEqual(self.report(2, *self.args), {"error": "already_reserved"})
        self.assertEqual(self.snapshot(), before)
        with self.host.db as db:
            db.execute("DELETE FROM whitewh_runs")
            db.execute("CREATE TABLE notifications(activation TEXT, status TEXT)")
            db.execute("INSERT INTO notifications VALUES(?, 'unknown')", (self.host.generation,))
        self.assertEqual(self.report(2, *self.args), {"error": "inactive_operator"})
        with self.host.db as db:
            db.execute("DELETE FROM notifications")
            db.execute("UPDATE installation SET expires=1")
        before = self.snapshot()
        self.assertEqual(self.report(2, *self.args), {"error": "inactive_operator"})
        self.assertEqual(self.snapshot(), before)

    def test_lost_gate_during_lookup_invalidates_the_result(self):
        def changed(path):
            self.binary.side_effect = None
            with closing(sqlite3.connect(self.app.path)) as db, db:
                db.execute("UPDATE stage_run SET state='passed' WHERE ticket=?", (self.ticket,))
            return "a" * 64

        self.binary = self.mock(runner.sandbox, "_binary", side_effect=changed, return_value="a" * 64)
        self.assertEqual(self.report(2, *self.args), {"error": "changed_gate"})
