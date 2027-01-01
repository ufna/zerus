"""A Build on the owner queue can offer fixed advice without granting any action."""

from contextlib import redirect_stderr, redirect_stdout
from hashlib import sha256
from io import StringIO
import json
import subprocess
import sys
import unittest
from unittest.mock import patch

import attention
import test_attention
import tools


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class QueueTools(unittest.TestCase):
    def setUp(self):
        case = self.case = test_attention.Queue()
        self.addCleanup(case.doCleanups)
        case.setUp()
        case.click("add", test_attention.PRIVATE)
        case.team.use(1, "release")
        case.click("approve")
        self.ticket = case.team.state("build")["ticket"]
        self.recipe = case.root.parent / "private-build-input.json"
        step = dict(argv=["/usr/bin/python3", "private.py"], seconds=2, memoryMiB=64)
        self.recipe.write_text(json.dumps(dict(version=1, cacheSeconds=0, build=dict(step, output="private-output"),
                                               suites=[dict(step, name="private-suite", paths=["private-src/"])])))
        self.recipe.chmod(0o600)
        self.digest = sha256(self.recipe.read_bytes()).hexdigest()
        self.args = ["--operator", "alpha=" + str(case.root), "--tools", "alpha", str(self.recipe), self.digest]
        self.before = attention.report(case.inputs)

    def run_cli(self, args, expected):
        out, err = StringIO(), StringIO()
        with redirect_stdout(out), redirect_stderr(err), patch.object(subprocess, "Popen", side_effect=AssertionError):
            self.assertEqual(attention.main(args), expected, err.getvalue())
        text = out.getvalue() + err.getvalue()
        for secret in (self.ticket, test_attention.PRIVATE, "private-", "private.py",
                       str(self.case.root.parent), *self.case.source.secrets):
            self.assertNotIn(secret, text)
        self.assertEqual(attention.report(self.case.inputs), self.before)
        return text

    def test_check_bound_to_the_actual_build_and_fixed_advice(self):
        with patch.object(tools.sandbox, "_binary", side_effect=FileNotFoundError):
            result = json.loads(self.run_cli([*self.args, "--json"], 1))
            check = result.pop("toolCheck")
            self.assertEqual(result, self.before)
            self.assertEqual((check["team"], check["task"], check["attempt"]), ("alpha", 1, 1))
            self.assertEqual(check["status"], "blocked")
            self.assertEqual([r["name"] for r in check["issues"]], ["bwrap", "python3"])
            self.assertEqual(check["issues"][1]["steps"], [0, 1])
            self.assertIn("Ask for the approved Bubblewrap runtime.", self.run_cli(self.args, 1))
        with patch.object(tools.sandbox, "_binary", return_value="a" * 64):
            checked = json.loads(self.run_cli([*self.args, "--json"], 0))["toolCheck"]
            self.assertEqual((checked["status"], checked["issues"]), ("checked", []))

    def test_no_probe_for_wrong_team_and_no_advice_for_stale_inputs(self):
        with patch.object(tools, "current_gate", side_effect=AssertionError):
            self.assertIn("build_not_on_page", self.run_cli([*self.args[:3], "beta", *self.args[4:]], 2))
        self.assertIn("check_build_and_recipe", self.run_cli([*self.args[:-1], "0" * 64], 2))
        self.case.team.click("workflow")
        with self.assertRaisesRegex(attention.Invalid, "check_build_and_recipe"):
            attention.check_tools(self.before, self.case.inputs, "alpha", self.recipe, self.digest)
