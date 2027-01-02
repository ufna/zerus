"""Disposable source operator, scripted owner and interrupted notification receipts."""

from contextlib import closing, contextmanager
import json
import sqlite3
import subprocess
import sys
import unittest
from unittest.mock import patch

import control
import models
import test_control
import test_whitewh
import whitewh


@unittest.skipUnless(sys.platform == "linux", "Linux source operator")
class Models(unittest.TestCase):
    def setUp(self):
        source = self.source = test_control.Control()
        self.addCleanup(source.doCleanups)
        source.setUp()
        for i, target in enumerate(source.scope["targets"], 1):
            slot, = target["slots"]
            if i != 4:
                del slot["existing"]
            slot["account"] = f"private-account-{i}"
            slot["model"] = "Example.1"
            if i in (2, 3):
                slot["effort"] = "high"
        source.config.write_text(json.dumps(source.scope))
        with patch.object(control.session_host.Host, "_run", self.owner):
            source.install()
        self.enterContext(patch.object(control.session_host.Host, "_run", side_effect=AssertionError))
        self.enterContext(patch.object(control.session_host.Host, "_worker", self.worker))
        self.team = test_whitewh.WhiteWh()
        self.addCleanup(self.team.doCleanups)
        self.team.setUp()
        self.root = source.operator
        self.db = self.root / "operator.db"
        self.path = self.team.path = self.root / "data/checkpoint"
        self.path.parent.mkdir(mode=0o700, exist_ok=True)
        self.team.click("add", "Private task description")
        self.calls = []
        self.lose = None

    def owner(self, argv, stdin):
        if argv[-1] == "version":
            return b"hgs"
        if argv[3] == "--describe":
            return control.encode(dict(sessionAuthority=dict(api="session.owner/1", observedModel=True,
                                                             observedEffort=True, existingSession=True)))
        self.assertEqual(argv[3], "authorize")
        return control.encode(dict(owner=self.source.machine, key=json.loads(stdin)["key"], grant=self.source.grant))

    @contextmanager
    def worker(self, *, read_only=False):
        yield self

    def invoke(self, host, action, event):
        self.calls.append((action, event))
        if action == "outcome":
            return whitewh.outcome(self.path, event)
        self.assertEqual(action, "notify")
        if self.lose == "before":
            raise EOFError
        # Exercise the actual decision ledger independently of the scheduler's
        # routing policy. The guest policy has separate end-to-end coverage.
        reply = whitewh.decide(self.path, event, lambda project, notice: "applied")
        if self.lose == "after":
            raise EOFError
        return reply

    def args(self, action="plan", scope=None, *, choices=("Example.1@high",), task=1, stage="work"):
        args = self.source.args(action)
        if action != "outcome":
            args.extend(["--task", str(task), "--stage", stage])
            for value in choices:
                args.extend(["--choice", value])
        if scope is not None:
            args.extend(["--scope", scope])
        return args

    def call(self, *args, **kwargs):
        return models.execute(models.parse(self.args(*args, **kwargs)))

    def test_isolated_review_exact_choices_no_names_or_authority(self):
        before = self.db.read_bytes(), self.path.read_bytes()
        args = self.args(choices=("Example.1@high", "Example.1"))
        raw = subprocess.check_output([sys.executable, "-IB", models.__file__, *args],
                                      cwd=self.source.root, timeout=10)
        for secret in [*self.source.secrets, self.source.machine, "Private task", "private-account", str(self.root.parent)]:
            self.assertNotIn(secret.encode(), raw)
        review = json.loads(raw)
        scope = review["scope"]
        self.assertEqual(review["scopeSha256"], control.digest(control.encode(scope)))
        self.assertEqual(scope["slots"], [1, 2, 3])
        self.assertEqual(scope["matches"], [dict(choice="Example.1@high", slots=[2, 3]),
                                            dict(choice="Example.1", slots=[1, 2, 3])])
        self.assertEqual((scope["currentSlot"], scope["revision"]), (2, self.team.view()["revision"]))
        self.assertEqual(self.call(stage="review")["scope"]["currentSlot"], 4)
        self.assertEqual(self.call(choices=("Example.1",))["scope"]["slots"], [1, 2, 3])
        self.assertEqual(before, (self.db.read_bytes(), self.path.read_bytes()))
        self.assertFalse(self.calls)

    def test_refuses_unpinned_defaults_bad_choices_missing_stages_and_released_tasks(self):
        with self.assertRaisesRegex(control.Refused, "no_matching_slots"):
            models._matches(["Example.1"], [["target", dict(slots=[dict(account="Example.1")])]])
        for choices in [("example.1",), ("private-account-4",), ("Example.1@low",)]:
            with self.assertRaisesRegex(control.Refused, "no_matching_slots"):
                self.call(choices=choices)
        choices = ("Example.1", *(str(i).zfill(120) for i in range(19)))
        self.assertFalse(self.call(choices=choices)["scope"]["replaceable"])
        for invalid in [(), ("a", "a"), ("a@HIGH",), ("a@",), ("bad/id",), ("a" * 121,),
                        choices + ("another",)]:
            with self.assertRaisesRegex(control.Refused, "^invalid_choices?$"):
                models._matches(invalid, [])
        with self.assertRaisesRegex(control.Refused, "missing_stage"):
            self.call(stage="test")
        self.team.click("approve")
        with self.assertRaisesRegex(control.Refused, "draft_required"):
            self.call()
        self.assertFalse(self.calls)

    def test_direct_server_ids_are_literal_and_only_use_approved_new_server_slots(self):
        server = dict(name="lab", root="http://127.0.0.1:8080")
        def direct(model):
            return dict(agent="codex", model=model, server=server)
        slots = [direct("org/edge:q4"), direct("writer@high"), direct("writer"),
                 dict(agent="codex", model="writer", effort="high"),
                 dict(direct("writer"), existing={}), dict(direct("writer"), effort="low")]
        pairs = [(str(i), dict(slots=[slot])) for i, slot in enumerate(slots)]
        for choice, expected in (("server=org/edge:q4", 1), ("server=writer@high", 2),
                                 ("server=writer", 3), ("writer@high", 4)):
            self.assertEqual(models._matches([choice], pairs), ([dict(choice=choice, slots=[expected])], [expected]))
        for raw in ("", "models/../a", "org//edge", "/a", "-a", "a?", "a" * 121):
            with self.assertRaisesRegex(control.Refused, "invalid_choice"):
                models._matches(["server=" + raw], pairs)
        for raw in ("org/Edge:q4", "writer@low", "org/edge"):
            with self.assertRaisesRegex(control.Refused, "no_matching_slots"):
                models._matches(["server=" + raw], pairs)

    def test_role_and_slot_preview_does_not_decide_the_guest_intersection(self):
        with whitewh.store(self.path) as db:
            p = whitewh.Project(db)
            p.meta["pools"] = dict(writers=[3, 2], checks=[4])
            task = p.tasks[1]
            p.staff(task, "writers")
            task["stage_roles"] = ["checks", "", ""]
            p.save()
        work, review = self.call()["scope"], self.call(stage="review")["scope"]
        self.assertEqual((work["currentRole"], work["currentSlot"], work["slots"]), ("writers", 3, [2, 3]))
        self.assertEqual((review["currentRole"], review["currentSlot"], review["slots"]), ("checks", 4, [2, 3]))

    def test_inactive_or_unrelated_operator_never_accepts_a_plan_or_an_apply(self):
        sha = self.call()["scopeSha256"]
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute("UPDATE installation SET state='closing'")
        with self.assertRaisesRegex(control.Refused, "inactive"):
            self.call()
        with self.assertRaisesRegex(control.Refused, "inactive"):
            self.call("apply", sha)
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute("DROP TABLE whitewh_control")
        with self.assertRaisesRegex(control.Refused, "unrecognized_operator"):
            self.call()
        self.assertFalse(self.calls)

    def test_exact_payload_and_outcome_even_after_guest_revision_advances(self):
        plan = self.call()
        sha = plan["scopeSha256"]
        self.assertEqual(self.call("outcome", sha), dict(status="absent"))
        self.assertEqual(self.call("apply", sha), dict(status="applied"))
        self.assertEqual(self.calls[0][1]["value"], f"models 1 work {plan['scope']['revision']} 2,3 {sha}")
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT request,status FROM notifications").fetchall(),
                             [(sha[:32], "applied")])
        self.team.click("add", "A later task")
        self.assertEqual(self.call("outcome", sha), dict(status="applied"))
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.call("apply", sha)
        self.assertEqual(len(self.calls), 1)

    def test_rechecks_draft_in_notification_transaction_and_target_order_under_binding(self):
        sha = self.call()["scopeSha256"]
        with self.assertRaisesRegex(control.Refused, "different_proposal"):
            self.call("apply", sha, choices=("Example.1",))
        notify = control.session_host.Host.notify

        def raced(host, request, value):
            self.team.click("add", "Changed during apply")
            return notify(host, request, value)

        with patch.object(control.session_host.Host, "notify", raced), self.assertRaisesRegex(
                control.Refused, "different_proposal"):
            self.call("apply", sha)
        self.assertEqual(self.call("outcome", sha), dict(status="absent"))
        with closing(sqlite3.connect(self.db)) as db, db:
            version, pairs = json.loads(db.execute("SELECT targets FROM installation").fetchone()[0])
            db.execute("UPDATE installation SET targets=?", (control.encode([version, pairs[::-1]]),))
        with self.assertRaisesRegex(control.Refused, "changed_installation"):
            self.call()
        self.assertFalse(self.calls)

    def test_lost_commit_recovered_only_by_guest_outcome(self):
        self.lose = "after"
        sha = self.call()["scopeSha256"]
        self.assertEqual(self.call("apply", sha), dict(status="unknown"))
        with self.assertRaises(control.Refused):
            self.call("apply", sha)
        self.assertEqual(self.call("outcome", sha), dict(status="applied"))
        self.assertEqual(self.call("outcome", sha), dict(status="applied"))
        self.assertEqual([op for op, _ in self.calls], ["notify", "outcome"])
        self.assertEqual(self.calls[0][1]["request"], self.calls[1][1]["request"])

    def test_lost_before_guest_invocation_cannot_trigger_replay(self):
        self.lose = "before"
        sha = self.call()["scopeSha256"]
        self.assertEqual(self.call("apply", sha), dict(status="unknown"))
        self.assertEqual(self.call("outcome", sha), dict(status="refused"))
        self.assertEqual([op for op, _ in self.calls], ["notify", "outcome"])

    def test_missing_original_admission_during_outcome_does_not_originate_an_input(self):
        self.lose = "after"
        sha = self.call()["scopeSha256"]
        self.assertEqual(self.call("apply", sha), dict(status="unknown"))
        notify = control.session_host.Host.notify

        def raced(host, request, value):
            with host.db:
                host.db.execute("DELETE FROM notifications")
            return notify(host, request, value)

        with patch.object(control.session_host.Host, "notify", raced), self.assertRaisesRegex(
                control.Refused, "different_notification"):
            self.call("outcome", sha)
        with self.assertRaisesRegex(control.Refused, "different_notification"):
            self.call("outcome", sha)
        self.assertEqual(len(self.calls), 1)

    def test_unknown_does_not_accept_a_replacement_checkpoint_or_a_conflicting_scope(self):
        self.lose = "after"
        previous = self.path.with_suffix(".before")
        previous.write_bytes(self.path.read_bytes())
        sha = self.call()["scopeSha256"]
        self.assertEqual(self.call("apply", sha), dict(status="unknown"))
        previous.replace(self.path)
        with self.assertRaisesRegex(control.Refused, "changed_checkpoint"):
            self.call("outcome", sha)
        with self.assertRaisesRegex(control.Refused, "different_notification"):
            self.call("outcome", sha[:32] + ("0" if sha[32] != "0" else "1") + sha[33:])
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT status FROM notifications").fetchall(), [("unknown",)])
        self.assertEqual(len(self.calls), 1)
