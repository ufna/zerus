"""Read-only, offline WhiteWh recipe preflight."""

from contextlib import redirect_stderr, redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import runner
import tools


@unittest.skipUnless(sys.platform == "linux", "Linux recipe")
class Tools(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.path = self.root / "private-recipe.json"
        self.save(["cc", "artifact", "node", "cc", "rustc"])
        self.binary = self.mock(runner.sandbox, "_binary", return_value="b" * 64)
        self.runtime = self.mock(runner.sandbox, "_trusted", return_value=self.root.stat())
        self.mock(Path, "is_dir", return_value=True)  # Include optional /usr/libexec.
        for module, name in ((subprocess, "Popen"), (runner.sandbox, "execute"), (runner, "git")):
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
        self.save(sorted(runner.sandbox.TOOLS))
        self.binary.side_effect = self.runtime.side_effect = ValueError("untrusted_system_path")
        result = self.report(1)
        self.assertEqual((result["stepCount"], len(result["issues"])), (9, 15))
        self.assertEqual(self.binary.call_count, 12)
        self.assertEqual(self.runtime.call_count, 3)

    def test_recipe_change_during_probe_even_with_identical_bytes(self):
        def swap(path):
            self.binary.side_effect = None
            self.path.rename(self.root / "old")
            self.write(self.raw)
            return "a" * 64

        self.binary.side_effect = swap
        self.assertEqual(self.report(2), {"error": "changed_recipe"})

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
