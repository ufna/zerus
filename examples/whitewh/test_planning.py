"""Check the offline Lead prompt against the actual plan reader and message budget."""

import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import configure
import test_new_team
import whitewh


def compact(data):
    return json.dumps(data, ensure_ascii=False, separators=(",", ":"))


@unittest.skipUnless(shutil.which("node"), "Prompt generation requires Node")
class Planning(unittest.TestCase):
    def generate(self, plan, feedback="", revision=False, lang="en"):
        # Send all user data through stdin, separately from the trusted helper.
        source = Path(__file__).with_name("new_planning.js").read_text()
        script = source + """
const args = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
const before = JSON.stringify(args);
try {
  const prompt = leadBrief(...args);
  if (before !== JSON.stringify(args)) throw new Error("mutated data");
  console.log(JSON.stringify({prompt}));
} catch (error) {
  console.log(JSON.stringify({error:error.message}));
}
"""
        data = compact([plan, feedback, revision, lang]).encode()
        return json.loads(subprocess.check_output(["node", "-e", script], input=data, timeout=10))

    def verify_plan(self, raw):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "proposal.json"
            path.write_bytes(raw.encode())
            review, program = configure.prepare_plan(path)
            self.assertFalse(review["overBudget"])
            self.assertTrue(configure.recognized(program))
            return review

    def test_initial_request_excludes_all_draft_work_and_quotes_optional_notes(self):
        plan = test_new_team.plan()
        plan.update(name='Пример "A"', goal="Try </script> and $&", members=["Lead", "A", "B", "Reviewer"])
        task = plan["phases"][0]["tasks"][0]
        task.update(text="private task", criteria="private criterion", details="private note")
        plan["phases"][0]["name"] = "private phase"
        notes = 'One task per chapter.\n{"name":"new input?"}'
        for lang in ("en", "ru"):
            prompt = self.generate(plan, notes, lang=lang)["prompt"]
            self.assertNotIn("private", prompt)
            self.assertIn(compact({k: plan[k] for k in ("name", "goal", "members")}), prompt.splitlines())
            self.assertIn(compact(notes), prompt.splitlines())
            self.assertIn("2–3", prompt)
            self.assertNotIn("whitewh.team/2", prompt)
            self.assertIn("Только планируйте" if lang == "ru" else "Plan only", prompt)
            self.assertIn("файлы предыдущих этапов" if lang == "ru" else "earlier outputs", prompt)

    def test_lead_brief_carries_the_free_draft_mode_but_no_assignments(self):
        fixed = test_new_team.plan()
        for lang in ("en", "ru"):
            initial = self.generate(dict(fixed, intake="free"), "", lang=lang)["prompt"]
            self.assertIn('"intake":"free"', initial)
            self.assertNotIn("Explain café settings", initial)
            self.assertNotIn('"intake":"free"', self.generate(fixed, "", lang=lang)["prompt"])

    def test_complete_revisions_preserve_the_supplied_json_and_require_feedback(self):
        plan = test_new_team.plan()
        plan["phases"][0]["tasks"][1]["details"] = "Ж" * 240
        raw = compact(plan)
        self.assertEqual(self.verify_plan(raw)["plan"], plan)
        for lang in ("en", "ru"):
            for blank in ("", " \n\t "):
                self.assertEqual(self.generate(plan, blank, True, lang), {"error": "feedback"})
            notes = 'Use a separate phase for "Example 2"'
            prompt = self.generate(plan, notes, True, lang)["prompt"]
            self.assertEqual(prompt.splitlines().count(raw), 1)
            self.assertIn(compact(notes), prompt.splitlines())
            self.assertIn("Сохраните все остальные поля" if lang == "ru" else "Preserve every unaffected field", prompt)
            self.assertIn("65536", prompt)
            self.assertIn("только полный объект JSON" if lang == "ru" else "only the complete JSON object", prompt)

    def test_examples_are_installable_drafts_and_all_pipeline_counts_match_the_guest(self):
        for lang in ("en", "ru"):
            prompt = self.generate(test_new_team.plan(), lang=lang)["prompt"]
            example, = [line for line in prompt.splitlines() if line.startswith('{"format":')]
            review = self.verify_plan(example)
            self.assertEqual(review["onePass"]["operations"], 7)
            counts = {name: int(n) for name, n in re.findall(r"^([a-z]+) \(([0-9]+)\)", prompt, re.M)}
            self.assertEqual(counts.keys(), whitewh.CATALOG.keys())
            for pipeline, n in counts.items():
                sample = test_new_team.plan()
                sample["phases"] = [dict(name="One", barrier=True,
                                        tasks=[test_new_team.task("Plan", pipeline=pipeline)])]
                self.assertEqual(whitewh.validate_plan(sample)["sends"], n)
            for limit in ("128", "384", "480", "768", "1440", "65536"):
                self.assertIn(limit, prompt)


if __name__ == "__main__":
    unittest.main()
