"""The offline New team download and the CLI must yield the same reviewed program."""
import base64
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import unittest

import configure
import test_new_team
import whitewh


class Download(unittest.TestCase):
    def test_wizard_embeds_the_shared_guide_without_other_runtime_files(self):
        root = Path(__file__).parent
        if (root / "export_kit.py").is_file():
            import export_kit
            assets = {name: (root / Path(name).name).read_bytes() for name in export_kit.FILES
                      if name.startswith("examples/whitewh/") and Path(name).name.startswith(
                          ("new_", "guidebook.", "whitewh.py"))}
            html = export_kit.wizard(assets)
        else:
            # The extracted kit ships the assembled page and omits the exporter.
            html = (root.parents[1] / "new-team.html").read_bytes()
        for suffix in ("html", "css", "js"):
            self.assertEqual(html.count((root / f"guidebook.{suffix}").read_bytes()), 1)
        self.assertIn(b'data-chapter="new-team"', html)
        self.assertIn(b'aria-keyshortcuts="?"', html)
        self.assertIn(b"default-src 'none'", html)
        for token in (b"/*GUIDEBOOK", b"<!--GUIDEBOOK", b"/*NEW_TEAM", b"__WHITEWH_SOURCE__",
                      b"<script src=", b"<link ", b"innerHTML"):
            self.assertNotIn(token, html)

    @unittest.skipUnless(shutil.which("node"), "JavaScript interoperability requires Node")
    def test_program_bytes_and_budget_match_across_all_roster_sizes(self):
        plans, expected = [], []
        for count in range(3, 17):
            members = ["Leader"] + [f"Worker {i}" for i in range(2, count)] + ["Reviewer"]
            plan = dict(test_new_team.plan(), name="План 😺", members=members, phases=[dict(
                name="Первая фаза", barrier=True,
                tasks=[test_new_team.task("Literal $& and $' and </script> and " + chr(96) + " and 漢字",
                                         owner=count-1, pipeline=key, criteria=r'Check \n and "\u007f"')
                       for key in whitewh.CATALOG])])
            if count % 3 == 1:
                plan["phases"][0]["tasks"][-1]["details"] = 'Read "$&" / ' + "Ж" * 223
            elif count % 3 == 2:
                plan["phases"][0]["tasks"][0]["text"] = "界" * 96
            if count % 2:
                plan["intake"] = "free"
            plans.append(plan)
            default = configure.render(count, plan=plan)
            notes = configure.render(count, plan=plan, findings=True)
            estimate = whitewh.validate_plan(plan)
            self.assertNotEqual(default, notes)
            named = configure.desktop_variant(notes, "docs-2")
            large = configure.render(count, plan=plan, operations=129)
            maximum = configure.desktop_variant(configure.render(count, plan=plan, findings=True, operations=1024),
                                                "docs-2")
            expected.append([hashlib.sha256(default).hexdigest(), hashlib.sha256(notes).hexdigest(),
                             hashlib.sha256(named).hexdigest(), hashlib.sha256(large).hexdigest(),
                             hashlib.sha256(maximum).hexdigest(),
                             {k: estimate[k] for k in ("starts", "sends", "operations")}])
        # Only the trusted generator runs. The fixtures are JSON data.
        script = Path(__file__).with_name("new_program.js").read_text()
        template = base64.b64encode(configure.BASE.read_bytes()).decode()
        script = script.replace("__WHITEWH_SOURCE__", template)
        script += r"""
const hash = require("node:crypto").createHash;
const plans = JSON.parse(process.argv[2]);
const digest = bytes => hash("sha256").update(bytes).digest("hex");
const assert = require("node:assert/strict");
assert.throws(() => makeTeamProgram(plans[0], "false"));
for (const key of ["-lead", "docs-", "docs.", "ABC", "docs\n", 1, null, "а", "a".repeat(25)]) {
  assert.throws(() => makeTeamProgram(plans[0], false, key));
}
for (const value of ["384", true, null, 127, 1025, 384.5]) {
  assert.throws(() => makeTeamProgram(plans[0], true, "docs-2", value));
}
const big = structuredClone(plans[1]);
const phase = big.phases[0];
phase.tasks = Array.from({length:64}, () => phase.tasks.find(task => task.pipeline === "code"));
assert.equal(onePass(big).operations, 260);
assert.throws(() => makeTeamProgram(big));
assert.throws(() => makeTeamProgram(big, false, "docs-2", 259));
assert.doesNotThrow(() => makeTeamProgram(big, false, "docs-2", 260));
console.log(JSON.stringify(plans.map(p => {
  const before = JSON.stringify(p);
  const ordinary = digest(makeTeamProgram(p));
  const notes = digest(makeTeamProgram(p, true));
  assert.equal(JSON.stringify(p), before);
  assert.equal(digest(makeTeamProgram(p, false)), ordinary);
  assert.equal(digest(makeTeamProgram(p, false, "", 128)), ordinary);
  assert.equal(digest(makeTeamProgram(p)), ordinary);
  return [ordinary, notes, digest(makeTeamProgram(p, true, "docs-2")),
    digest(makeTeamProgram(p, false, "", 129)), digest(makeTeamProgram(p, true, "docs-2", 1024)), onePass(p)];
})));
"""
        answer = subprocess.check_output(["node", "-", json.dumps(plans)], input=script.encode(), timeout=12)
        self.assertEqual(json.loads(answer), expected)


if __name__ == "__main__":
    unittest.main()
