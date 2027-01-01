"""Offline New team briefs through the reviewed program and a synthetic session port."""
import hashlib
import json
from pathlib import Path
import secrets
import tempfile
import types
import unittest

import configure


PAGE = dict(surface="page", selection=None)
EXTRA = b',"maxTextBytes":"1024"'


def task(**fields):
    return dict(text="Check CSV", criteria="", owner=2, pipeline="code", minutes=30, deps=[]) | fields


def plan(*tasks):
    return dict(format="whitewh.team/1", name="Export", goal="Keep prices exact",
                members=["Lead", "Developer", "Tester", "Reviewer"],
                phases=[dict(name="Check", barrier=True, tasks=list(tasks))])


def brief():
    return task(text="Сверить цены в экспорте CSV и отчёте для проекта «Атлас», включая налог и скидки",
                criteria="大阪と東京の価格が一致し、行の順序は変わらない。 Keep € and ₽ exactly. EUR и USD совпадают. Use cents only.",
                details=('Use only fixtures/цены.csv. Compare UTF-8 output before and after the edit. '
                         'Сохранить пустые ячейки, кавычки и порядковые номера. '
                         'Réessayer avec une colonne intitulée "coût" puis avec un montant de 1,25 €. '
                         '同じデータを二度処理しても、重複する行はないこと。 '
                         'Preserve the original input. Record the row count in the final check. '
                         'Report any rejected rows separately. Include the exact source line number.'))


class Brief(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.source, self.checkpoint = root / "plan.json", root / "checkpoint"

    def prepare(self, data):
        self.source.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        self.source.chmod(0o600)
        review, program = configure.prepare_plan(self.source)
        self.assertEqual(review["plan"], data)
        self.assertEqual(review["sha256"], hashlib.sha256(program).hexdigest())
        self.assertTrue(configure.recognized(program))
        return program

    def provider(self, program):
        # Load only programs generated from the local kit and the synthetic data above.
        module = types.ModuleType("whitewh_brief")
        exec(compile(program, "<generated WhiteWh>", "exec"), module.__dict__)
        return module

    def test_numeric_work_product_stays_separate_from_the_result_ticket(self):
        case = task(text="Compute 8 × 8 and write the value to b.txt", criteria="One integer followed by LF")
        guest = self.provider(self.prepare(plan(case)))
        assignment = dict(case, n=2, ordinal=1, note="")
        for stage in ("work", "review", "test", "lead"):
            message = guest.prompt(assignment, stage, max_bytes=1024)
            self.assertIn("Keep computed answers out of the ticket.", message)
            self.assertIn("Report 1 pass, 0 fail, 2 blocked", message)
            minimum = message.split(" The Zerus ticket")[0] + " Status " + message.split(" Report ")[-1]
            cap = len(minimum.encode())
            self.assertEqual(guest.prompt(assignment, stage, max_bytes=cap), minimum)
            with self.assertRaises(ValueError):
                guest.prompt(assignment, stage, max_bytes=cap - 1)

    def test_only_a_brief_that_needs_more_room_changes_the_whole_manifest(self):
        for last, extended in [(task(text="é" * 54), False), (task(text="é" * 54, criteria="x"), True),
                               (task(details="x"), True), (task(text="é" * 96, criteria="語" * 64), True)]:
            with self.subTest(last=last):
                data = plan(task())
                data["phases"].append(dict(name="Later", barrier=True, tasks=[last]))
                program = self.prepare(data)
                header = program.split(b"\n", 1)[0]
                targets = b'"targets":"4"'
                self.assertIn(targets, header)
                self.assertEqual(header.count(b'"maxTextBytes"'), int(extended))
                if extended:
                    self.assertIn(targets + EXTRA, header)
                    altered = program.replace(EXTRA, b"", 1)
                else:
                    altered = program.replace(targets, targets + EXTRA, 1)
                self.assertFalse(configure.recognized(altered))

    def test_utf8_and_character_boundaries(self):
        # 288 + 480 and 384 + 384 both exactly fill the 768-byte brief.
        self.prepare(plan(task(text="界" * 96, details="é" * 240),
                          task(text="é" * 96, criteria="ü" * 96, details="界" * 128)))
        for fields in (dict(text="x" * 97), dict(criteria="x" * 97),
                       dict(text="é" * 96, criteria="ü" * 95 + "界"),
                       dict(details="é" * 240 + "x"),
                       dict(text="界" * 96, criteria="x", details="é" * 240)):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.prepare(plan(task(**fields)))

    def test_details_must_be_omitted_or_a_single_printable_unpadded_string(self):
        for value in (None, True, 1, {}, ["draft"], "", " ", " padded", "padded ", "a\nb", "a\tb", "a\u2028b"):
            with self.subTest(details=value), self.assertRaises(ValueError):
                self.prepare(plan(task(), task(details=value)))

    def test_review_and_checkpoint_are_bound_to_the_complete_brief(self):
        row = brief()
        initial = self.prepare(plan(row))
        changed = self.prepare(plan(dict(row, details=row["details"][:-1] + "!")))
        self.assertNotEqual(initial, changed)
        self.source.unlink()
        self.provider(initial).view(self.checkpoint, PAGE)
        with self.assertRaises(ValueError):
            self.provider(changed).view(self.checkpoint, PAGE)
        self.assertEqual(self.provider(initial).native_step(self.checkpoint, self.fail)["status"], "draft")

    def test_reusing_a_phase_preserves_all_details_in_the_new_draft(self):
        row = brief()
        provider = self.provider(self.prepare(plan(row)))
        for action, value in [("designer", None), ("templates", None), ("save", "Copy"),
                              ("apply", "Copy"), ("open", "2"), ("preview", None)]:
            page = provider.view(self.checkpoint, PAGE)
            event = dict(PAGE, revision=page["revision"], request=secrets.token_hex(16), id=action)
            if value is not None:
                event["value"] = value
            self.assertEqual(provider.command(self.checkpoint, event), {"status": "applied"})
        page = provider.view(self.checkpoint, PAGE)
        wire = "".join(r["value"] for r in page["rows"] if r["label"].startswith("Message"))
        self.assertIn("Work #2", wire)
        for field in ("text", "criteria", "details"):
            self.assertIn(row[field], wire)
        self.assertEqual(provider.native_step(self.checkpoint, self.fail)["effects"], 0)

    def test_full_brief_reaches_each_stage_after_approval_and_restart(self):
        first = brief()
        second = dict(first, owner=3, pipeline="solo", deps=[1], details=first["details"].replace("Use only", "Read the"))
        self.assertEqual(sum(len(first[key].encode()) for key in ("text", "criteria", "details")), 768)
        program = self.prepare(plan(first, second))
        self.source.unlink()
        for _ in range(2):
            provider = self.provider(program)
            report = provider.native_step(self.checkpoint, self.fail)
            self.assertEqual((report["status"], report["effects"], report["pending"]), ("draft", 0, []))
        view = provider.view(self.checkpoint, PAGE)
        self.assertIn("approve", {a["id"] for a in view["actions"]})
        event = dict(PAGE, revision=view["revision"], request=secrets.token_hex(16), id="approve")
        self.assertEqual(provider.command(self.checkpoint, event), {"status": "applied"})

        targets = [f"{i:032x}" for i in range(1, 5)]
        handles = [f"{i:032x}" for i in range(11, 15)]
        receipts, prompts = {}, []

        def port(q):
            if q["op"] == "targets":
                return {"targets": targets.copy()}
            if q["op"] == "receipt":
                request = q["request"]
                if request["id"] not in receipts:
                    return {"status": "absent"}
                original, result = receipts[request["id"]]
                self.assertEqual(request, original)
                return result.copy()
            self.assertNotIn(q["id"], receipts)
            if q["op"] == "start":
                reply = dict(status="confirmed", session=handles[targets.index(q["target"])])
            else:
                self.assertEqual(q["op"], "send")
                prompts.append((handles.index(q["session"]) + 1, q["text"]))
                reply = dict(status="confirmed", result=1)
            receipts[q["id"]] = (q.copy(), reply)
            return {"status": "unknown"}  # The next poll must use the exact saved request.

        for _ in range(24):
            report = provider.native_step(self.checkpoint, port)
            if report.get("gate") == "decide":
                break
            if len(prompts) == 1:
                provider = self.provider(program)
        self.assertEqual((report.get("gate"), report["completed"]), ("decide", 1))
        for action in ("workflow", "waiting"):
            page = provider.view(self.checkpoint, PAGE)
            event = dict(PAGE, revision=page["revision"], request=secrets.token_hex(16), id=action)
            self.assertEqual(provider.command(self.checkpoint, event), {"status": "applied"})
        page = provider.view(self.checkpoint, PAGE)
        self.assertLessEqual(len(page["rows"]), 12)
        details = "".join(r["value"] for r in page["rows"] if r["label"].startswith("Details"))
        self.assertEqual(details, second["details"])
        expected = [(2, "Work"), (4, "Review"), (3, "Test"), (1, "Lead"), (3, "Work"), (3, "Verify")]
        self.assertEqual([(slot, text.split()[0]) for slot, text in prompts], expected)
        for (_, text), row in zip(prompts, [first] * 4 + [second] * 2):
            self.assertTrue(text.isprintable())
            self.assertLessEqual(len(text.encode()), 1024)
            for key in ("text", "criteria", "details"):
                self.assertIn(row[key], text)


if __name__ == "__main__":
    unittest.main()
