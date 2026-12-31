"""Roster variants exercised through public views, receipts and the operator's approval."""

import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import types
import unittest
from unittest.mock import patch
import uuid

import configure
import test_whitewh as base
from scripts.extensions.provider_lab import desktop, session_desktop, session_host, session_views


def provider(count):
    # Execute only a variant built by this checkout's generator from its trusted source.
    module = types.ModuleType("whitewh_roster")
    exec(compile(configure.render(count), "<generated WhiteWh>", "exec"), module.__dict__)
    return module


def destinations(root, count):
    machine = str(uuid.uuid4())
    info = root.stat()
    scope = dict(targets=[dict(agent="codex", computer="", folder=str(root),
                              device=str(info.st_dev), inode=str(info.st_ino), account=f"seat-{i}")
                         for i in range(1, count + 1)])
    return session_desktop._targets(scope, machine, count)


class Roster(unittest.TestCase):
    def install(self, count):
        self.module = provider(count)
        patcher = patch.object(base, "w", self.module)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.team = base.WhiteWh()
        self.team.setUp()
        self.addCleanup(self.team.doCleanups)
        self.owner = self.team.owner
        self.owner.targets = [base.token() for _ in range(count)]
        self.owner.handles = [base.token() for _ in range(count)]
        self.click, self.sql = self.team.click, self.team.sql
        self.offers, self.view = self.team.offers, self.team.view

    def task(self, number):
        return json.loads(self.sql(f"SELECT data FROM task WHERE number={number}")[0][0])

    def routing(self, number):
        self.click("open", str(number))
        self.click("settings")
        self.click("routing")

    def test_every_header_matches_approved_account_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            for count in range(3, 17):
                with self.subTest(count=count):
                    source = configure.render(count).decode()
                    package, name, _ = desktop._validate(source, session_desktop._manifest, session=True)
                    self.assertEqual((package, name), ("whitewh.teams", "WhiteWh Teams"))
                    self.assertEqual(desktop._header(source)["targets"], str(count))
                    module = provider(count)
                    self.assertEqual(len(module.ROLES), count)
                    self.assertEqual(list(module.WORKERS), list(range(2, count)))
                    targets = destinations(root, count)
                    self.assertEqual([t["slots"][0]["account"] for t in targets],
                                     [f"seat-{i}" for i in module.SLOTS])

    def test_three_seats_keep_checks_independent_with_one_worker(self):
        self.install(3)
        self.click("add", "Verify the index")
        self.team.use(1, "code")
        self.click("phases")
        self.assertNotIn("balance", self.offers())
        self.click("home")
        self.click("approve")
        self.assertEqual(self.team.state("done")["completed"], 1)
        self.assertEqual(self.sql("SELECT kind,slot FROM stage_run WHERE kind!='start' ORDER BY rowid"),
                         [("work", 2), ("review", 3), ("test", 3), ("lead", 1)])

    def test_sixteen_pending_fair_rotating_reads_and_restart_without_replay(self):
        self.install(16)
        self.click("designer")
        self.click("catalog")
        self.click("default", "none")
        self.click("home")
        for i in range(1, 17):
            self.click("add", f"Task {i}")
            self.click("open", str(i))
            self.click("assign", str(i))
            self.click("home")
            self.owner.hold.add(f"work-{i}-1")
        self.click("approve")
        self.team.until(lambda r: set(r["pending"]) == self.owner.hold)
        self.team.until(lambda _: self.sql("SELECT count(*) FROM stage_run WHERE state='delivered'") == [(16,)])
        revision = self.view()["revision"]
        keys = set()
        for _ in range(4):
            self.assertEqual(self.team.step()["revision"], revision)
            self.assertEqual(len(self.owner.calls), 4)
            keys.update(call["request"]["id"] for call in self.owner.calls)
        self.assertEqual(keys, self.owner.hold)
        self.assertEqual(self.sql("PRAGMA user_version"), [(101,)])
        for old, new in ((1, 2), (2, 1)):
            self.assertEqual(self.module.migrate(self.team.path, {"from": old, "to": new}), {"schema": new})
            self.assertEqual(self.sql("PRAGMA user_version"), [(100 + new,)])
        self.owner.replies["work-16-1"]["result"] = 1
        self.team.until(lambda r: r["completed"] == 1, limit=4)
        for key in self.owner.hold:
            self.owner.replies[key]["result"] = 1
        self.assertEqual(self.team.state("done")["effects"], 32)
        members = self.module.groups(self.team.path, {})["groups"][0]["members"]
        self.assertEqual([x["handle"] for x in members], self.owner.handles)
        self.assertEqual(sum(m["primary"] for m in members), 1)
        self.click("workflow")
        self.click("profile")
        rows = self.view()["rows"][3:]
        self.click("next")
        rows += self.view()["rows"][3:]
        self.assertEqual([row["label"] for row in rows], list(self.module.ROLES))

    def test_named_roles_and_custom_stage_routes_survive_template_copy(self):
        self.install(16)
        c = self.click
        c("designer")
        c("members")
        c("next")
        c("role", "15 Backend")
        c("pool", "writers 15,10")
        c("pool", "qa 15,16")
        c("default-role", "writers")
        c("home")
        c("add", "Write docs")
        c("add", "[1] Add appendix")
        self.assertEqual([self.task(i)["owner"] for i in (1, 2)], [15, 10])
        self.team.use(1, "code")
        self.routing(1)
        c("stage", "review qa")
        c("stage", "test 12")
        c("stage", "lead 1")
        c("next")
        self.assertIn("Backend", str(self.view()))
        c("home")
        c("designer")
        c("members")
        c("pool", "qa 3", status="refused")
        c("designer")
        c("templates")
        c("save", "Guide")
        c("apply", "Guide")
        self.assertEqual(self.task(4)["deps"], [3])
        self.assertEqual(self.task(3)["work_role"], "writers")
        self.assertEqual(self.task(3)["stage_roles"], ["qa", "", ""])
        self.assertNotIn("automatic_slot", self.task(3))
        c("approve")
        c("phases")
        c("select", "1")
        c("approve")
        self.assertEqual(self.team.state("done")["completed"], 4)
        for number in (1, 3):
            self.assertEqual(self.sql(f"SELECT slot FROM stage_run WHERE task={number} AND kind!='start' ORDER BY rowid"),
                             [(15,), (16,), (12,), (1,)])
        self.assertNotIn("start-2", self.owner.requests)
        self.assertNotIn("start-3", self.owner.requests)

    def test_malformed_choices_do_not_create_authority_or_self_review(self):
        self.install(12)
        c = self.click
        c("designer")
        c("members")
        for value in ("qa 0", "qa 13", "qa 1,1", "qa 01", "qa 2,,3", "QA 3", "qa -", "qa 2;3"):
            c("pool", value, status="refused")
        c("pool", "some 1,12")
        c("pool", "one 2")
        c("default-role", "some", status="refused")
        c("role", "12 Lead", status="refused")
        c("home")
        c("add", "Inspect glossary")
        self.routing(1)
        c("work-role", "some", status="refused")
        c("work-role", "one")
        for value in ("review one", "review 2", "review 13", "lead 5", "verify 3", "review hidden"):
            c("stage", value, status="refused")
        c("settings")
        c("routes", "13 0 0", status="refused")
        c("routes", "2 0 0")
        c("home")
        self.assertNotIn("approve", self.offers())
        self.routing(1)
        c("stage", "review some")
        c("home")
        c("approve")
        self.team.state("done")
        self.assertEqual(self.owner.requests["review-1-1"]["session"], self.owner.handles[0])

    def warm_pool(self, balance):
        self.install(6)
        c = self.click
        c("designer")
        c("members")
        c("pool", "editing 2,5")
        c("default-role", "editing")
        c("designer")
        c("catalog")
        c("default", "none")
        c("home")
        c("add", "Occupy editor A")
        c("add", "Warm up editor D")
        c("add", "Warm unrelated worker B")
        c("open", "3")
        c("assign", "3")
        c("home")
        c("add", "[2,3] Needs an editor")
        self.assertEqual(self.task(4)["owner"], 2)
        self.owner.hold.add("work-1-1")
        if balance:
            c("phases")
            c("balance")
            c("home")
        c("approve")
        self.team.until(lambda r: r["completed"] >= 2)

    def test_idle_compatible_worker_only_and_manual_rebalance_rechecks_occupancy(self):
        self.warm_pool(False)
        self.routing(4)
        stale = self.team.form("move", "5")
        self.owner.unknown = "work-1-1"
        self.team.step()
        self.assertNotIn("move", self.offers())
        self.assertEqual(self.module.command(self.team.path, stale), {"status": "stale"})
        self.owner.unknown = None
        self.team.step()
        self.click("move", "3", status="refused")
        self.click("move", "5")
        self.assertEqual(self.task(4)["work_role"], "editing")
        self.assertNotIn("move", self.offers())
        self.team.until(lambda r: r["completed"] == 3)
        self.assertNotIn("assign", self.offers())
        self.owner.replies["work-1-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual(self.sql("SELECT slot FROM attempt WHERE task=4"), [(5,)])

    def test_automatic_moves_are_limited_to_the_requested_role(self):
        self.warm_pool(True)
        self.team.until(lambda r: r["completed"] == 3)
        self.assertEqual(self.task(4)["moved_from"], 2)
        self.assertEqual(self.task(4)["moved_to"], 5)
        self.assertEqual(self.owner.requests["work-4-1"]["session"], self.owner.handles[4])

    def test_session_workflow_parallel_phase_and_high_member_tab(self):
        self.install(16)
        c = self.click
        c("add", "Waiting on the team")
        self.owner.hold.add("work-1-1")
        c("approve")
        c("phases")
        c("extend", "Independent")
        c("phases")
        c("barrier")
        c("home")
        c("designer")
        c("session")
        c("slot", "15")
        c("step", "Write separately")
        c("home")
        c("approve")
        self.team.until(lambda r: r["completed"] == 0 and "verify-2-1" in self.owner.requests)
        self.owner.replies["work-1-1"]["result"] = 1
        self.team.state("waiting")
        c("workflow")
        c("waiting")
        c("accept")
        self.team.state("done")
        c("home")
        c("phases")
        c("extend", "Follow-up")
        selection = base.token()
        location = dict(surface="tab", selection=selection, member=self.owner.handles[14])
        c("step-15." + selection, "Follow up", location)
        self.assertEqual(self.task(3)["owner"], 15)
        self.assertNotIn("automatic_slot", self.task(3))

    def test_count_mismatch_never_retargets_or_forgets_pending_receipts(self):
        self.install(5)
        self.owner.hold.add("work-1-1")
        self.click("add", "Keep me")
        self.click("approve")
        self.team.until(lambda r: "work-1-1" in r["pending"])
        old = provider(4)
        self.owner.reset()
        with self.assertRaisesRegex(ValueError, "roster"):
            old.native_step(self.team.path, self.owner)
        with self.assertRaisesRegex(ValueError, "roster"):
            old.migrate(self.team.path, {"from": 1, "to": 2})
        self.assertFalse(self.owner.calls)
        self.owner.replies["work-1-1"]["result"] = 1
        self.team.state("done")
        self.assertEqual(self.sql("SELECT task,ordinal,slot FROM attempt"), [(1, 1, 2)])

    def test_legacy_checkpoint_promotes_only_after_valid_role_opt_in(self):
        self.install(4)
        first = self.click("add", "Use legacy destinations")
        self.click("approve")
        self.team.state("done")
        self.module.migrate(self.team.path, {"from": 1, "to": 2})
        self.click("designer")
        self.click("members")
        self.click("pool", "invalid 5", status="refused")
        self.assertEqual(self.sql("PRAGMA user_version"), [(2,)])
        self.click("pool", "docs 2,3")
        self.assertEqual(self.sql("PRAGMA user_version"), [(102,)])
        self.module.migrate(self.team.path, {"from": 2, "to": 1})
        self.assertEqual(self.sql("PRAGMA user_version"), [(101,)])
        self.assertEqual(self.module.outcome(self.team.path, first), {"status": "applied"})
        self.assertEqual(self.sql("SELECT task,ordinal,slot FROM attempt"), [(1, 1, 2)])

    @unittest.skipUnless(sys.platform == "linux" and os.environ.get("ZERUS_TEST_BWRAP") == "1",
                         "isolated SessionViews and bubblewrap")
    def test_operator_uses_exact_reviewed_target_and_account_without_a_live_owner(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            program = root / "team.py"
            program.write_bytes(configure.render(16))
            targets = destinations(root, 16)
            grants = []

            def native(args, data):
                if args[-1] == "version":
                    return b"hgs"
                if args[-1] == "--describe":
                    return b'{"sessionAuthority":{"api":"session.owner/1","maxTargets":16}}'
                if args[-2] == "authorize":
                    approval = json.loads(data)
                    grants.extend(approval["slots"])
                    return json.dumps(dict(owner=approval["owner"], key=approval["key"],
                                           grant=str(uuid.uuid4()))).encode()
                self.fail("Unexpected native request")

            review = dict(package="whitewh.teams", project=str(uuid.uuid4()), expires=int(time.time()) + 600,
                          sha256=hashlib.sha256(program.read_bytes()).hexdigest(), limit=128, targets=targets)
            page = dict(base.PAGE, provider=review["package"])
            with patch.object(session_host.Host, "_run", side_effect=native):
                host = session_host.Host.install(root / "state", program, review, cli="/usr/bin/false")
                try:
                    request = session_views.SessionViews([host]).request
                    for action, value in (("add", "Private exercise"), ("open", "1"), ("assign", "15"),
                                          ("home", None), ("approve", None)):
                        offer = request(dict(page, op="view"))
                        command = dict(page, op="command", token=offer["token"], id=action)
                        if value is not None:
                            command["value"] = value
                        self.assertEqual(request(command), {"status": "applied"})
                    host.step()  # Reserve only. No live owner or delivery loop.
                    row, = host.db.execute("SELECT id,target,state FROM effects").fetchall()
                    self.assertEqual(tuple(row), ("start-15", grants[14]["target"], "reserved"))
                    self.assertEqual(grants[14]["account"], "seat-15")
                finally:
                    host.close()


if __name__ == "__main__":
    unittest.main()
