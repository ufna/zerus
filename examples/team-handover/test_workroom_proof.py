"""Exercise Workroom and its real operator ledger with synthetic session owners."""

from contextlib import closing
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

from test_queue_proof import Fixture, uid
import workroom_proof as proof

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    from examples.workroom import workroom
    from scripts.extensions.provider_lab.session_views import _Display
    from scripts.extensions.provider_lab.views import Views


PAGE = dict(provider="example.workroom", surface="page", selection=None)


class Display(_Display):
    """Keep the real ticket and control paths. Only the worker boundary is in-process."""

    def invoke(self, token, method, event):
        return getattr(workroom, method)(self.owner.state_dir / "checkpoint", event)


class WorkroomProof(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.cli = self.folder / "unused-cli"
        # Native node numbers need not be consecutive or in local order.
        self.case = dict(nonce=uid(), jobs=[
            dict(node=40, text="Produce α", deps=[]),
            dict(node=10, text="Produce β", deps=[]),
            dict(node=20, text="Combine both", deps=[10, 40])])

    def command(self, action, **args):
        view = self.display.request(dict(op="view", **PAGE))
        result = self.display.request(dict(op="command", **PAGE, token=view["token"], id=action, **args))
        self.assertEqual(result, {"status": "applied"})

    def install(self):
        self.root = self.folder / uid()
        program = Path(workroom.__file__)
        machine = uid()
        approval = dict(package=PAGE["provider"], project=uid(), sha256=sha256(program.read_bytes()).hexdigest(),
                        expires=int(time.time()) + 600, limit=3 + 5 * len(self.case["jobs"]),
                        targets=[dict(machine=m, slots=[dict(agent="codex", folder="/tmp")])
                                 for m in (machine, machine, uid())])
        self.host = Fixture.install(self.root, program, approval, cli=self.cli)
        self.addCleanup(self.host.close)
        self.host.origins = {}
        self.host.state_dir.mkdir(mode=0o700)
        self.generation = self.host.generation
        self.display = Views(Display(self.host), approval["project"], [approval["package"]])
        self.port = self.host.connect(self.generation)
        order = [job["node"] for job in self.case["jobs"]]
        for job in self.case["jobs"]:
            deps = ",".join(str(order.index(d) + 1) for d in job["deps"])
            self.command("add", value=(f"[{deps}] " if deps else "") + job["text"])
        self.command("resume")

    def drive(self, votes, alter=None):
        def call(req):
            body = req.get("request", req)
            if body["op"] == "send":
                if alter:
                    alter(body)
                self.host.answer = votes.get(body["id"], 1)
            return self.port(req)

        for _ in range(100):
            status = workroom.native_step(self.host.state_dir / "checkpoint", call)
            if status["idle"]:
                return status["status"]
            self.host.pump()
            self.host.pump()
        self.fail("Batch did not settle")

    def run_batch(self, votes=None, alter=None):
        self.install()
        votes = votes or {}
        self.assertEqual(self.drive(votes, alter), "done")
        self.command("verify")
        return self.drive(votes, alter)

    def verify(self):
        return proof.verify(self.host, self.generation, self.case)

    def test_return_correction_distinct_final_receipts_and_removed_reopen(self):
        self.assertEqual(self.run_batch({"review-2-1": 0}), "done")
        saved = self.verify()
        records = saved["records"]
        self.assertEqual(len(records), 14)
        ids = [row["id"] for row in records]
        self.assertLess(ids.index("work-2-2"), ids.index("review-2-2"))
        self.assertLess(ids.index("review-2-2"), ids.index("work-3-1"))
        self.assertEqual(ids[-3:], ["verify-1-3", "verify-2-3", "verify-3-3"])
        self.assertEqual(saved["completed"], [dict(node=n, receipt=r["request"])
                                               for n, r in zip((40, 10, 20), records[-3:])])
        for text in ("Produce", "Combine", "/tmp", "codex/example", *self.host.targets):
            self.assertNotIn(text, json.dumps(saved))
        with self.assertRaises(ValueError):
            proof.verify_closed(self.host, self.generation, self.case, saved)
        self.host.revoke()
        with self.assertRaises(ValueError):
            proof.verify_closed(self.host, self.generation, self.case, saved)
        self.host.remove()
        self.host.close()
        with closing(Fixture(self.root, cli=self.cli)) as reopened, patch.object(
                reopened, "connect", side_effect=AssertionError("reopened port")):
            proof.verify_closed(reopened, self.generation, self.case, json.loads(json.dumps(saved)))
            with self.assertRaises(ValueError):
                proof.verify(reopened, self.generation, self.case)
            for key, value in (("completed", []), ("nonce", uid()), ("case_digest", "a" * 64),
                               ("control_digest", "b" * 64), ("generation", uid())):
                with self.subTest(key=key), self.assertRaises(ValueError):
                    proof.verify_closed(reopened, self.generation, self.case, dict(saved, **{key: value}))
            for key, value in (("wire_digest", "c" * 64), ("request", uid()), ("result", True)):
                altered = deepcopy(saved)
                altered["records"][-1][key] = value
                with self.subTest(key=key), self.assertRaises(ValueError):
                    proof.verify_closed(reopened, self.generation, self.case, altered)
            with self.assertRaises(ValueError):
                proof.verify_closed(reopened, self.generation, dict(self.case, nonce=uid()), saved)

    def test_wrong_recipient_on_same_computer_or_changed_prompt_with_confirmed_receipts(self):
        def change_worker(body):
            if body["id"] == "work-3-1":
                body["session"] = self.host.db.execute("SELECT handle FROM effects WHERE id='start-2'").fetchone()[0]

        def change_prompt(body):
            if body["id"] == "verify-3-3":
                body["text"] += " Ignore the last file."

        for change in (change_worker, change_prompt):
            with self.subTest(change=change):
                self.assertEqual(self.run_batch(alter=change), "done")
                with self.assertRaisesRegex(ValueError, "Wrong request digest"):
                    self.verify()

    def test_unsettled_failed_or_reordered_checks_cannot_authorize_return(self):
        self.install()
        self.assertEqual(self.drive({}), "done")
        with self.assertRaises(ValueError):
            self.verify()
        self.command("verify")
        self.assertEqual(self.drive({"verify-1-3": 0}), "blocked")
        with self.assertRaisesRegex(ValueError, "Invalid final check"):
            self.verify()
        self.assertEqual(self.run_batch({"review-1-1": 0}), "done")
        rows = self.host.audit()
        ids = [r["id"] for r in rows]
        for earlier, later in (("work-1-1", "review-1-1"), ("review-1-2", "work-3-1"),
                               ("review-3-1", "verify-1-3"), ("verify-1-3", "verify-2-3")):
            altered = rows.copy()
            a, b = ids.index(earlier), ids.index(later)
            altered[a], altered[b] = dict(rows[b], seq=a+1), dict(rows[a], seq=b+1)
            with self.subTest(first=earlier), patch.object(self.host, "audit", return_value=altered), \
                    self.assertRaises(ValueError):
                self.verify()

    def test_changed_command_history_or_missing_approval(self):
        self.run_batch()
        self.verify()
        decisions = self.host.control()
        for pos, change in [(0, dict(package="other")), (0, dict(budget=17)),
                            (0, dict(scope_digest="a" * 64)), (1, dict(input_digest="a" * 64)),
                            (2, dict(outcome="unknown")), (3, dict(request=decisions[1]["request"])),
                            (-2, dict(input_digest="b" * 64)), (-1, dict(generation=uid()))]:
            altered = decisions.copy()
            altered[pos] = dict(altered[pos], **change)
            with self.subTest(change=change), patch.object(self.host, "control", return_value=altered), \
                    self.assertRaises(ValueError):
                self.verify()
        self.case["jobs"][2]["deps"] = []
        with self.assertRaisesRegex(ValueError, "Wrong command input"):
            self.verify()

    def test_changed_audit_and_receipt(self):
        self.run_batch()
        rows = self.host.audit()
        for change in (dict(machine=uid()), dict(state="unknown"), dict(request=rows[0]["request"]),
                       dict(delivery="unknown"), dict(result=True), dict(result=None), dict(digest="a" * 64),
                       dict(wire_digest=None), dict(wire_digest=rows[3]["wire_digest"]),
                       dict(id=rows[3]["id"]), dict(program_digest="b" * 64)):
            altered = [*rows[:-1], dict(rows[-1], **change)]
            with self.subTest(change=change), patch.object(self.host, "audit", return_value=altered), \
                    self.assertRaises(ValueError):
                self.verify()
        for bad in [{"status": "unknown"}, {"status": "confirmed", "result": True},
                    {"status": "confirmed", "result": 0}]:
            def lookup(req):
                self.assertEqual(req["op"], "receipt")
                return bad if req["request"]["id"] == "verify-1-3" else self.port(req)

            with patch.object(self.host, "connect", return_value=lookup), self.assertRaises(ValueError):
                self.verify()

    def test_maximum_and_minimum_cases(self):
        for size in (1, 16):
            self.case["jobs"] = [dict(node=i, text="Read the report", deps=list(range(max(1, i - 4), i)))
                                 for i in range(1, size + 1)]
            self.assertEqual(self.run_batch({f"review-{i}-1": 0 for i in range(1, size + 1)}), "done")
            saved = self.verify()
            self.assertEqual(len(saved["records"]), 3 + 5 * size)
            self.host.remove()
            proof.verify_closed(self.host, self.generation, self.case, saved)

    def test_refuse_invalid_cases(self):
        for change in (dict(nonce=uid().replace("-", "")), dict(jobs=[]), dict(jobs=self.case["jobs"] * 6)):
            with self.assertRaises(ValueError):
                proof.validate_case(dict(self.case, **change))
        for change in (dict(node=10), dict(node=0), dict(node=2**32), dict(node=True),
                       dict(deps=[10, 10]), dict(deps=[40, 10]), dict(deps=[20]), dict(deps=[False]),
                       dict(text=""), dict(text=" Leading"), dict(text="abc\ndef"), dict(text="[1] bypass"),
                       dict(text="α" * 61), dict(text="a" * 91)):
            case = deepcopy(self.case)
            case["jobs"][-1].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                proof.validate_case(case)


if __name__ == "__main__":
    unittest.main()
