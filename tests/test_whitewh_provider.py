"""WhiteWh on a real, private session owner. The terminals answer by script.

ZERUS_TEST_BWRAP=1 HGS_TEST_BIN=/path/to/hgs python3 -B tests/test_whitewh_provider.py -v
"""
from contextlib import chdir, closing
from hashlib import sha256
import json
import socket
import sqlite3
import sys
import time
import unittest
from unittest.mock import patch
import uuid

import test_provider_workflow as workflow


SOURCE = workflow.test_pause.REPO / "examples/whitewh/whitewh.py"
MEMBERS = (("Lead", "codex"), ("Worker A", "codex"), ("Worker B", "codex"), ("Reviewer", "claude"))
PACKAGE = "whitewh.teams"
GROUPS = dict(provider=PACKAGE, op="groups")


def expected_schedule():
    """Map each handout to its slot and the prior result receipts it needs."""
    schedule, accepted = {}, {}
    branches = {1: (), 2: (), 3: (1, 2), 17: (15,), 18: (16, 17)}
    for number in range(1, 31):
        previous = branches.get(number, (number - 1,))
        ready = {accepted[n]: 1 for n in previous}
        worker = 3 if number == 3 or number % 2 == 0 else 2
        work, review = f"work-{number}-1", f"review-{number}-1"
        schedule[work] = (worker, ready)
        schedule[review] = (4, {work: 1})
        accepted[number] = review
        if number == 1:
            schedule["work-1-2"] = (worker, {review: 4})
            schedule["review-1-2"] = (4, {"work-1-2": 1})
            accepted[number] = "review-1-2"
        elif number == 5:
            schedule["test-5-1"] = (3, {review: 1})
            schedule["lead-5-1"] = (1, {"test-5-1": 1})
            accepted[number] = "lead-5-1"
        elif number == 15:
            schedule["lead-15-1"] = (1, {review: 1})
            accepted[number] = "lead-15-1"
    return schedule


# Record what each terminal actually received independently of the operator's
# journal. Keep prompts, result tickets and control credentials out of the log.
ANSWERS = r'''
    import re
    if agent == "codex":
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    if m := re.match(r"(Work|Review|Test|Lead|Verify) #(\d+) A(\d+)\. ", item):
        key = f"{m[1].lower()}-{m[2]}-{m[3]}"
        value = 4 if key == "review-1-1" else 1
    elif m := re.match(r"Tide synthetic gauge (\d+)\.", item):
        key = "probe-" + m[1]
        value = {"1": 271, "2": 0}[m[1]]
    else:
        raise RuntimeError("unrecognized assignment")
    with (home / "received").open("a") as log:
        log.write(json.dumps([sid, key]) + "\n")
    if key == "work-1-1" and (home / "hold").exists():
        (home / "held").touch()
        deadline = time.monotonic() + 60
        while (home / "hold").exists():
            if time.monotonic() >= deadline:
                raise TimeoutError("fixture never released the first worker")
            time.sleep(.025)
'''


class WhiteWh(workflow.Workflow):
    """Run the inherited preview-off and preview-on cases in separate homes."""

    def setUp(self):
        with patch.object(workflow, "ANSWERS", ANSWERS):
            super().setUp()
        # This fixture is the private operator. It checks the build and
        # supplies trusted input itself. The desktop case uses dispatch.
        with patch.object(sys, "path", [str(workflow.test_pause.REPO), str(SOURCE.parent), *sys.path]):
            from control import SourceViews
        self.views = SourceViews
        self.owner = self.test.fixture
        self.page = dict(provider=PACKAGE, surface="page", selection=None)
        self.chosen = {}
        self.schedule = expected_schedule()

    def origin(self, name):
        return json.loads(self.owner.hgs("extension", "provider", "origin", name, "--json"))

    def install_team(self, existing):
        targets = []
        for index, (_, agent) in enumerate(MEMBERS, start=1):
            slot = dict(agent=agent, account="native-" + agent, folder=str(self.owner.project))
            if index in existing:
                name = self.owner.launch(agent, f"chosen-{index}")
                slot["existing"] = self.chosen[index] = self.origin(name)
            targets.append(dict(machine=self.test.machine, slots=[slot]))
        review = dict(package=PACKAGE, project=self.test.project, sha256=workflow.digest(SOURCE),
                      limit=80, expires=int(time.time()) + 600, targets=targets)
        host = self.test.Host.install(self.root / "team", SOURCE, review, cli=self.cli)
        self.addCleanup(host.close)
        return host

    def click(self, action, value=None):
        offer = self.request(dict(self.page, op="view"))
        self.assertIn(action, [a["id"] for a in offer["view"]["actions"]], offer["view"])
        pin = dict(self.page, token=offer["token"])
        command = dict(pin, op="command", id=action)
        if value is not None:
            command["value"] = value
        self.assertEqual(self.request(command), {"status": "applied"}, command["id"])
        return dict(pin, op="outcome")

    def plan(self, first):
        for number in range(first, first + 15):
            if number < first + 2:
                deps = "" if first == 1 else "[15] "
            elif number == 3:
                deps = "[1,2] "
            elif number == 18:
                deps = ""  # The worker will edit this draft through its own tab.
            else:
                deps = f"[{number - 1}] "
            self.click("add", f"{deps}Prepare example {number}")
        if first == 1:
            for number, pipeline in ((5, "code"), (15, "release")):
                self.click("open", str(number))
                self.click("pipeline", pipeline)
                self.click("home")

    def tabs(self, team, members):
        expected = []
        starts = {row["id"]: row for row in team.audit() if row["op"] == "start"}
        for index in members:
            label, agent = MEMBERS[index - 1]
            row = starts[f"start-{index}"]
            origin = self.origin(row["name"])
            self.assertEqual(self.owner.binding(row["name"])["agent"], agent)
            if index in self.chosen:
                self.assertEqual(origin, self.chosen[index])
                self.assertNotEqual(row["request"], origin["launch_id"])
            else:
                self.assertEqual(row["request"], origin["launch_id"])
            expected.append(dict(label=label, primary=index == 1, machine=self.test.machine,
                                 launch=origin["launch_id"], run=origin["run_id"],
                                 conversation=origin["conversation_id"]))
        group = dict(id="team", label="WhiteWh Teams", members=expected)
        return self.crew_tabs(self.request, team, group)

    def edit_dependency(self, tabs):
        tab = dict(self.page, surface="tab", selection=tabs["Worker B"])
        offer = self.request(dict(tab, op="view"))
        edit, = (a for a in offer["view"]["actions"] if a["id"].startswith("links-18."))
        command = dict(tab, op="command", id=edit["id"], value="16,17", token=offer["token"])
        self.assertEqual(self.request(dict(command, selection=tabs["Reviewer"])), {"status": "stale"})
        self.assertEqual(self.request(command), {"status": "applied"})
        self.assertEqual(self.request(command), {"status": "stale"})
        self.click("open", "18")
        card = self.request(dict(self.page, op="view"))["view"]
        self.assertIn(dict(label="Depends on", value="#16, #17"), card["rows"])
        self.assertEqual({n["id"]: n["after"] for n in card["graph"]}["t18"], ["t16", "t17"])
        self.click("home")

    def checkpoint(self, team):
        uri = (team.state_dir / "checkpoint").as_uri() + "?mode=ro"
        return closing(sqlite3.connect(uri, uri=True))

    def check_schema(self, team, version):
        with self.checkpoint(team) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], version)

    def rotate(self, team):
        # A compatible second program and schema. Stop the operator while a
        # real input is outstanding, then drain that exact reservation.
        candidate = self.root / "second.py"
        candidate.write_bytes(SOURCE.read_bytes() + b"\n# Compatible second release\n")
        generation = team.generation
        previous = team.audit()
        waiting, = (row for row in previous if row["id"] == "work-1-1")
        self.assertIsNone(waiting["result"])
        lookup = self.test.lookups[waiting["request"]]
        self.assertEqual(self.owner.cli("receipt", lookup), {"active": True, "status": "waiting"})
        self.stage_upgrade(team, candidate)
        self.assertEqual(self.request(GROUPS), {"status": "unavailable"})
        team.close()
        (self.root / "hold").unlink()
        self.owner.wait(lambda: self.owner.cli("receipt", lookup).get("value") == 1)
        team = self.test.Host(self.root / "team", cli=self.cli)
        self.addCleanup(team.close)
        self.assertEqual(team.audit(), previous)
        self.owner.wait(lambda: (team.pump(), self.updates.resume(team))[1] == "active")
        self.assertNotEqual(team.generation, generation)
        self.assertEqual(self.request(GROUPS), {"status": "unavailable"})
        self.check_schema(team, 2)
        self.request = self.views([team]).request
        return team, workflow.digest(candidate)

    def build(self, team, ticket):
        with self.fixture() as build:
            receipt = build.build(ticket)
            for token, data in ((uuid.uuid4().hex, receipt), (ticket, dict(receipt, artifactSha256="0" * 64))):
                with self.assertRaises(self.build_error):
                    build.verify(token, data)
            self.assertEqual(build.verify(ticket, receipt), 9455)
            proof = dict(program=workflow.digest(SOURCE), generation=team.generation, receipt=receipt)
            evidence = sha256(json.dumps(proof, sort_keys=True).encode()).hexdigest()
            stale = f"{uuid.uuid4().hex} pass {evidence}"
            self.assertEqual(team.notify(uuid.uuid4().hex, stale), {"status": "stale"})
            self.assertEqual(team.step()["ticket"], ticket)
            request = uuid.uuid4().hex
            value = f"{ticket} pass {evidence}"
            for _ in range(2):
                self.assertEqual(team.notify(request, value), {"status": "applied"})
            with self.assertRaisesRegex(ValueError, "conflicting notification"):
                team.notify(request, f"{ticket} fail {evidence}")
            self.assertEqual(team.notify(uuid.uuid4().hex, value), {"status": "stale"})
            return evidence

    def check_archive(self, team, rows, evidence):
        with self.checkpoint(team) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM task").fetchone()[0], 30)
            self.assertEqual(dict(db.execute("SELECT state,count(*) FROM attempt GROUP BY state")),
                             {"returned": 1, "accepted": 30})
            self.assertEqual(list(db.execute("SELECT ordinal,state FROM attempt WHERE task=1 ORDER BY ordinal")),
                             [(1, "returned"), (2, "accepted")])
            self.assertEqual(db.execute("SELECT evidence FROM stage_run WHERE id='review-1-1'").fetchone(),
                             ("failing tests",))
            stages = dict(db.execute("SELECT id,state FROM stage_run LIMIT 71"))
            expected = {r["id"]: "confirmed" if r["op"] == "start" else "passed" for r in rows}
            expected.update({"review-1-1": "failed", "build-15-1": "passed"})
            self.assertEqual(stages, expected)
            self.assertEqual(db.execute("SELECT evidence FROM stage_run WHERE id='build-15-1'").fetchone(),
                             (evidence,))

    def drive_plan(self, team, stop):
        # Inspect the operator immediately after each guest step, before
        # pump can deliver a new job or collect another worker's result.
        def verify(report):
            results = {}
            for row in team.audit():
                key = row["id"]
                if row["op"] == "send":
                    _, prerequisites = self.schedule[key]
                    for prior, verdict in prerequisites.items():
                        self.assertEqual(results.get(prior), verdict, f"{key} reserved before {prior} settled")
                results[key] = row["result"]
            return stop(report)
        return self.drive(team, verify)

    def check_history(self, rows):
        history = {row["id"]: row for row in rows}
        expected = [*self.schedule, *(f"start-{i}" for i in range(1, 5))]
        self.assertCountEqual([row["id"] for row in rows], expected)
        for key, (index, _) in self.schedule.items():
            self.assertEqual(history[key]["name"], history[f"start-{index}"]["name"], key)
            self.assertEqual(history[key]["result"], 4 if key == "review-1-1" else 1, key)
        correction, = (r for r in self.test.calls if r["op"] == "send" and r["id"] == "work-1-2")
        self.assertIn("failing tests", correction["text"])

    def check_effects(self, rows):
        # The owner observer rejects a second admission of any native UUID.
        self.assertEqual(len(self.test.admissions), len(rows))
        self.assertEqual(self.test.admissions, {
            row["request"]: (row["generation"], row["op"], row["digest"]) for row in rows
        })
        sends = [row for row in rows if row["op"] == "send"]
        self.assertCountEqual(self.test.sends, [(r["name"], r["request"], r["wire_digest"]) for r in sends])
        received = (self.root / "received").read_text().splitlines()
        self.assertCountEqual([json.loads(line) for line in received],
                              [[self.owner.binding(r["name"])["conversation_id"], r["id"]] for r in sends])
        launches = (self.root / "argv.jsonl").read_text().splitlines()
        self.assertCountEqual([json.loads(line)["hgs_session_id"] for line in launches],
                              [self.owner.binding(r["name"])["session_id"] for r in rows if r["op"] == "start"])

    def run_batch(self, preview):
        read_task = self.task_record()
        original = read_task()
        for name in ("tasks", "teams", "replica"):
            directory = self.root / "state" / name
            directory.mkdir(parents=True, exist_ok=True)
            (directory / "example.record").write_text(uuid.uuid4().hex)
        if preview:
            (self.root / "state/teams/preview").write_text("on\n")
        before = self.snapshot()
        operator = [p for p in self.kit.glob("*.py") if not p.name.startswith("test_")]
        fixed = {path: workflow.digest(path) for path in (SOURCE, self.cli, *operator)}
        tide = self.install("tide", self.kit / "tide.py", [["codex"], ["codex"]], 4)
        self.drive(tide, lambda r: r["completed"] == 1)
        team = self.install_team(existing={2, 4} if preview else {1, 2, 3, 4})
        self.request = self.views([team, tide]).request
        self.assertEqual(self.request({"op": "list"}), {"providers": [PACKAGE, "demo.tide"]})
        self.plan(1)
        self.assertEqual(team.step()["status"], "draft")
        self.assertFalse(team.audit())
        (self.root / "hold").touch()
        self.click("approve")
        self.drive_plan(team, lambda r: (self.root / "held").exists() and r["completed"] == 1)
        self.click("pause")
        self.assertEqual(team.step()["status"], "paused")
        prior = team.audit()
        self.assertNotIn("work-3-1", [row["id"] for row in prior])
        self.click("open", "3")
        change = self.click("assign", "3")
        self.click("home")
        self.assertEqual(team.audit(), prior)
        # A session only appears in this provider's group after its first result.
        early = self.tabs(team, (3, 4))
        self.click("resume")
        team, second = self.rotate(team)
        self.assertEqual(self.request(change), {"status": "applied"})
        self.assertTrue(set(early.values()).isdisjoint(self.tabs(team, (3, 4)).values()))
        gate = self.drive_plan(team, lambda r: r["status"] == "build")
        self.assertEqual((gate["build_task"], gate["build_attempt"], gate["completed"]), (15, 1, 14))
        members = self.tabs(team, (1, 2, 3, 4))
        prior = team.audit()
        self.assertNotIn("lead-15-1", [row["id"] for row in prior])
        self.restore(team, SOURCE)
        self.assertEqual(self.request(GROUPS), {"status": "unavailable"})
        self.request = self.views([team]).request
        self.check_schema(team, 1)
        tabs = self.tabs(team, (1, 2, 3, 4))
        self.assertTrue(set(members.values()).isdisjoint(tabs.values()))
        self.assertEqual(team.step()["ticket"], gate["ticket"])
        self.assertEqual(team.audit(), prior)
        evidence = self.build(team, gate["ticket"])
        self.drive_plan(team, lambda r: r["status"] == "done")
        prior = team.audit()
        self.click("phases")
        self.click("extend", "Examples")
        self.plan(16)
        self.edit_dependency(tabs)
        self.assertEqual(team.step()["status"], "draft")
        self.assertEqual(team.audit(), prior)
        self.click("approve")
        done = self.drive_plan(team, lambda r: r["status"] == "done")
        self.assertEqual((done["completed"], done["total"], done["returns"]), (30, 30, 1))
        history = team.audit()
        self.check_history(history)
        self.assertEqual(len({r["generation"] for r in history}), 3)
        self.assertEqual({r["program_digest"] for r in history}, {fixed[SOURCE], second})
        self.assertEqual(self.tabs(team, (1, 2, 3, 4)), tabs)
        self.finish(team, 69)
        self.check_archive(team, history, evidence)
        self.assertEqual(self.request(GROUPS), {"status": "unavailable"})
        self.assertEqual(self.drive(tide, lambda r: r["status"] == "done")["healthy"], 2)
        self.finish(tide, 4)
        self.check_effects([*history, *tide.audit()])
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(read_task(), original)
        self.assertEqual({p: workflow.digest(p) for p in fixed}, fixed)

    def test_revoke_with_a_result_outstanding(self):
        team = self.install_team(existing={2})
        self.request = self.views([team]).request
        port = team.connect(team.generation)
        (self.root / "hold").touch()
        self.click("add", "Hold the first report")
        self.click("approve")
        self.drive(team, lambda r: (self.root / "held").exists())
        _, request, _ = self.test.sends[0]
        lookup = self.test.lookups[request]
        self.assertEqual(self.owner.cli("receipt", lookup), dict(active=True, status="waiting"))
        team.revoke()
        history = team.audit()
        (self.root / "hold").unlink()
        self.owner.wait(lambda: self.owner.cli("receipt", lookup).get("late") == 1)
        self.assertEqual(self.owner.cli("receipt", lookup), dict(active=False, status="closed", late=1))
        self.assertEqual(port(dict(op="targets")), dict(status="refused", reason="inactive"))
        with self.assertRaisesRegex(ValueError, "inactive"):
            team.pump()
        team.remove()
        with closing(self.test.Host(team.root, cli=self.cli)) as reopened:
            with self.assertRaisesRegex(ValueError, "inactive"):
                reopened.step()
            self.assertEqual(reopened.audit(), history)
        self.assertEqual([r["id"] for r in history], ["start-2", "work-1-1"])
        self.assertIsNone(history[-1]["result"])
        self.assertEqual(self.origin(self.chosen[2]["name"]), self.chosen[2])
        self.check_effects(history)

    def test_desktop_imports_the_reviewed_plan_before_session_access(self):
        self.reviewed_import(findings=False)

    def test_desktop_requires_exact_notice_for_a_team_with_findings(self):
        self.reviewed_import(findings=True)

    def test_separate_desktop_teams_do_not_share_grants_or_approvals(self):
        with patch.object(sys, "path", [str(workflow.test_pause.REPO), str(SOURCE.parent), *sys.path]):
            from scripts.extensions.provider_lab import session_desktop
            import configure

        def dispatch(op, **args):
            return session_desktop.dispatch(self.root / "providers", dict(op=op, **args), cli=self.cli)

        def page(package):
            return dispatch("display", request=dict(self.page, provider=package, op="view"))

        def notices(package):
            return dispatch("display", request=dict(op="groups", provider=package, notices="1"))

        folder = self.owner.project
        self.enterContext(chdir(folder))
        info = folder.stat()
        targets = [dict(computer="", agent="codex", folder=str(folder), device=str(info.st_dev),
                        inode=str(info.st_ino)) for _ in range(3)]
        pins = {}
        for key in ("docs", "ops"):
            package = PACKAGE + "-" + key
            plan = dict(format="whitewh.team/1", name="Same plan", goal="Check the draft",
                        members=["Lead", "Writer", "Reviewer"], phases=[
                            dict(name="Check", barrier=True, tasks=[
                                dict(text="Read one file", criteria="Explain", minutes=6, owner=2,
                                     pipeline="docs", deps=[])])])
            code = configure.desktop_variant(configure.render(3, plan=plan), key)
            items = dispatch("add", source=code.decode())["providers"]
            ready, = [v for v in items if v["id"] == package]
            self.assertEqual(ready["name"], "WhiteWh Teams / " + key)
            with self.assertRaises(session_desktop.Failure):
                dispatch("add", source=code.decode())
            active = dispatch("enable", id=package, generation=ready["generation"], digest=ready["digest"],
                              scope=dict(targets=targets))["providers"]
            enabled, = [v for v in active if v["id"] == package]
            pins[package] = dict(id=package, generation=enabled["generation"])
            self.assertNotIn("notices", dispatch("display", request=dict(GROUPS, provider=package)))
            self.assertIn("draft", notices(package)["notices"][0])
            self.assertTrue(dispatch("tick", **pins[package])["idle"])
            self.assertEqual(page(package)["view"]["title"], "Same plan / Plan")
        self.assertEqual(len(self.owner.cli("access", {})["entries"]), 2)
        first, second = pins
        offer = page(first)
        first_read, second_read = notices(first), notices(second)
        self.assertNotEqual(first_read["generation"], second_read["generation"])
        self.assertEqual(first_read["notices"], second_read["notices"])
        self.assertIn("draft", first_read["notices"][0])
        self.assertFalse(first_read["groups"])
        wrong = dict(self.page, provider=second, op="command", token=offer["token"], id="approve")
        self.assertEqual(dispatch("display", request=wrong), {"status": "stale"})
        self.assertEqual(dispatch("display", request=dict(wrong, provider=first)), {"status": "applied"})
        self.assertEqual(notices(first)["notices"], [])
        self.assertEqual(notices(second), second_read)
        self.assertFalse(self.test.admissions)
        self.assertNotIn("approve", {a["id"] for a in page(first)["view"]["actions"]})
        with self.assertRaises(session_desktop.Failure):
            dispatch("disable", id=second, generation=pins[first]["generation"])
        for package in pins:
            ended = dispatch("disable", **pins[package])["providers"]
            with self.assertRaises(session_desktop.Failure):
                notices(package)
            entry, = [v for v in ended if v["id"] == package]
            remaining = dispatch("remove", id=package, generation=entry["generation"])["providers"]
            if package == first:
                self.assertEqual([x["id"] for x in remaining], [second])
                self.assertEqual(notices(second), second_read)
                self.assertTrue(dispatch("tick", **pins[second])["idle"])
                self.assertIn("approve", {a["id"] for a in page(second)["view"]["actions"]})
        self.assertFalse(remaining)
        self.assertFalse(self.test.admissions)

    def reviewed_import(self, *, findings):
        with patch.object(sys, "path", [str(workflow.test_pause.REPO), str(SOURCE.parent), *sys.path]):
            from scripts.extensions.provider_lab import session_desktop
            import configure

        def dispatch(op, **args):
            return session_desktop.dispatch(self.root / "providers", dict(op=op, **args), cli=self.cli)

        folder = self.owner.project
        self.enterContext(chdir(folder))
        plan = dict(format="whitewh.team/1", name="Manual", goal="Review the changes",
                    members=["Lead", "Writer", "Reviewer"], phases=[
                        dict(name="Check", barrier=True, tasks=[
                            dict(text="Read the first chapter", criteria="Explain the result",
                                 details="Проверьте все условия. " + "abc" * 130,
                                 minutes=6, owner=2, pipeline="docs", deps=[])])])
        code = configure.render(3, plan=plan, findings=findings)
        ready, = dispatch("add", source=code.decode())["providers"]
        self.assertEqual(ready["digest"], sha256(code).hexdigest())
        self.assertEqual(self.owner.cli("access", {})["entries"], [])
        info = folder.stat()
        targets = [dict(computer="", agent="codex", folder=str(folder), device=str(info.st_dev),
                        inode=str(info.st_ino)) for _ in plan["members"]]
        approval = dict(id=PACKAGE, generation=ready["generation"], digest=ready["digest"],
                        scope=dict(targets=targets))
        if findings:
            self.assertEqual(ready["session"]["resultTextBytes"], 384)
            with self.assertRaises(session_desktop.Failure):
                dispatch("enable", **approval)
            self.assertEqual(self.owner.cli("access", {})["entries"], [])
            approval["resultTextBytes"] = "384"
        else:
            self.assertNotIn("resultTextBytes", ready["session"])
        enabled, = dispatch("enable", **approval)["providers"]
        self.assertEqual(enabled["session"].get("resultTextBytes"), 384 if findings else None)
        pin = dict(id=PACKAGE, generation=enabled["generation"])
        for _ in range(2):
            self.assertTrue(dispatch("tick", **pin)["idle"])
            page = dispatch("display", request=dict(self.page, op="view"))["view"]
            self.assertEqual(page["title"], "Manual / Plan")
            self.assertEqual([x["id"] for x in page["graph"]], ["t1"])
            self.assertIn("approve", {a["id"] for a in page["actions"]})
        self.assertFalse(self.test.admissions)
        ended, = dispatch("disable", **pin)["providers"]
        self.assertEqual(dispatch("remove", id=PACKAGE, generation=ended["generation"]), {"providers": []})

    def test_desktop_manager_with_selected_members(self):
        self.selected_members(self.owner.launch)

    def test_desktop_tab_routes_to_an_attached_kimi_alongside_claude(self):
        self.selected_members(self.owner.launch, worker="kimi")
        self.assertTrue(self.chosen[2]["conversation_id"].startswith("session_"))

    def model_servers(self):
        # Reserve a loopback port without listening. Claude's optional model
        # picker can get no catalog. Neither scripted terminal needs inference.
        sock = self.enterContext(socket.socket())
        sock.bind(("127.0.0.1", 0))
        endpoint = f"http://127.0.0.1:{sock.getsockname()[1]}"
        path = self.root / "cfg/model-servers.json"
        path.touch(mode=0o600)
        kinds = {"codex": "openai", "claude": "anthropic"}
        servers = {agent: dict(name="lab-" + agent, root=endpoint + "/" + agent) for agent in kinds}
        path.write_text(json.dumps(dict(version=1, servers=[
            dict(name=server["name"], kind=kinds[agent], base_url=server["root"])
            for agent, server in servers.items()])))
        return servers

    def test_desktop_manager_with_model_server_sessions(self):
        servers = self.model_servers()

        def preview(agent, tag):
            server = servers[agent]
            with patch.dict(self.owner.env, HGS_MODEL_SERVERS_PREVIEW="1"):
                name = self.owner.start(agent, tag, "--new", "--launch-id", str(uuid.uuid4()),
                                        "--model-server", server["name"], "--model", "small")
            record = self.owner.binding(name)
            self.assertFalse(record.get("backend"))
            self.assertEqual(record["startup_kind"], "new")
            self.assertEqual(record["model_server"], dict(server=server["name"], model="small", root=server["root"]))
            return name

        self.selected_members(preview)

    def server_slots(self):
        self.owner.env["HGS_MODEL_SERVERS_PREVIEW"] = "1"
        api = json.loads(self.owner.hgs("extension", "provider", "--describe"))["sessionAuthority"]
        self.assertIs(api["modelServer"], True)
        return {agent: dict(agent=agent, folder=str(self.owner.project), server=server,
                            model=f"fixture/{agent}:7b") for agent, server in self.model_servers().items()}

    def check_server_jobs(self, rows, slots):
        self.check_effects(rows)
        starts = [row for row in rows if row["op"] == "start"]
        self.assertEqual({row["name"] for row in starts}, {row["name"] for row in rows if row["op"] == "send"})
        for row, slot in zip(starts, slots, strict=True):
            record = self.owner.binding(row["name"])
            self.assertEqual(record["launch_id"], row["request"])
            self.assertEqual(record["startup_kind"], "new")
            self.assertFalse(record.get("backend"))
            self.assertEqual(record["agent"], slot["agent"])
            self.assertEqual(record["model_server"], dict(server=slot["server"]["name"],
                                                          root=slot["server"]["root"], model=slot["model"]))
            terminal = record.get("terminal_name") or row["name"]
            self.assertNotIn("HGS_EXPECT_MODEL_SERVER_ROOT_V1", self.owner.t("show-environment", "-t", "=" + terminal))
            self.assertNotIn("HGS_EXPECT_MODEL_SERVER_ROOT_V1", json.dumps(record))
            observed = json.loads(self.owner.hgs("inspect", row["name"], "--summary"))
            self.assertEqual(observed["model"], slot["model"])
        for row in rows:
            self.assertEqual(row["state"], "confirmed")
            if row["op"] == "send":
                self.assertEqual(row["delivery"], "submitted")
                lookup = self.test.lookups[row["request"]]
                self.assertEqual(self.owner.cli("receipt", lookup),
                                 dict(active=True, status="confirmed", value=row["result"]))

    def desktop_team(self):
        with patch.object(sys, "path", [str(workflow.test_pause.REPO), *sys.path]):
            from scripts.extensions.provider_lab import session_desktop
        self.enterContext(chdir(self.owner.project))

        def dispatch(op, **args):
            return session_desktop.dispatch(self.root / "providers", dict(op=op, **args), cli=self.cli)

        self.request = lambda message: dispatch("display", request=message)
        ready, = dispatch("add", source=SOURCE.read_text())["providers"]
        self.assertEqual((ready["id"], ready["digest"]), (PACKAGE, workflow.digest(SOURCE)))
        return session_desktop, dispatch, ready

    def run_phase(self, dispatch, pin):
        self.click("approve")
        deadline = time.monotonic() + 60
        while not dispatch("tick", **pin)["idle"]:
            self.assertLess(time.monotonic(), deadline)
            time.sleep(.05)

    def test_desktop_manager_launches_model_server_sessions(self):
        desktop, dispatch, ready = self.desktop_team()
        slots = self.server_slots()
        info = self.owner.project.stat()
        targets = [dict(slots[agent], computer="", device=str(info.st_dev), inode=str(info.st_ino))
                   for _, agent in MEMBERS]
        enabled, = dispatch("enable", id=PACKAGE, generation=ready["generation"], digest=ready["digest"],
                            scope=dict(targets=targets))["providers"]
        pin = dict(id=PACKAGE, generation=enabled["generation"])
        self.click("add", "Prepare a short example")
        self.assertTrue(dispatch("tick", **pin)["idle"])
        self.assertFalse(self.test.admissions)
        self.assertFalse((self.root / "argv.jsonl").exists())
        self.run_phase(dispatch, pin)
        self.assertEqual(self.request(dict(self.page, op="view"))["view"]["rows"][0]["label"], "Done")
        with desktop.local_tool(self.root / "providers", PACKAGE, ready["digest"], generation=pin["generation"]) as host:
            rows = host.audit()
        self.assertEqual([(r["id"], r["result"]) for r in rows], [
            ("start-2", None), ("work-1-1", 1), ("start-4", None), ("review-1-1", 4),
            ("work-1-2", 1), ("review-1-2", 1)])
        self.check_server_jobs(rows, [slots["codex"], slots["claude"]])
        ended, = dispatch("disable", **pin)["providers"]
        self.assertEqual(ended["session"]["phase"], "ended")

    def install_server_tide(self, slots):
        source = self.kit / "tide.py"
        review = dict(package="demo.tide", project=self.test.project, sha256=workflow.digest(source),
                      limit=4, expires=int(time.time()) + 600,
                      targets=[dict(machine=self.test.machine, slots=[slot]) for slot in slots])
        host = self.test.Host.install(self.root / "tide", source, review, cli=self.cli)
        self.addCleanup(host.close)
        return host

    def test_tide_launches_model_server_sessions(self):
        servers = self.server_slots()
        slots = [servers["claude"], servers["codex"]]
        tide = self.install_server_tide(slots)
        self.assertEqual(self.drive(tide, lambda r: r["status"] == "done")["healthy"], 2)
        rows = tide.audit()
        self.assertEqual([(r["id"], r["result"]) for r in rows], [
            ("start-1", None), ("probe-1", 271), ("start-2", None), ("probe-2", 0)])
        self.check_server_jobs(rows, slots)
        self.finish(tide, 4)

    def test_server_launch_waits_for_the_owner_preview_to_return(self):
        servers = self.server_slots()
        slots = [servers["codex"], servers["claude"]]
        tide = self.install_server_tide(slots)
        self.assertEqual(tide.step()["reason"], "unknown")
        pending, = tide.audit()
        self.assertEqual((pending["id"], pending["state"]), ("start-1", "reserved"))
        with patch.dict(self.owner.env):
            del self.owner.env["HGS_MODEL_SERVERS_PREVIEW"]
            tide.pump()
            self.assertEqual(list(self.test.deferred_starts), [pending["request"]])
            self.assertEqual(tide.audit(), [dict(pending, problem="owner_busy")])
            lookup = dict(tide._owner(self.test.machine), request=pending["request"], input_sha256=pending["digest"])
            self.assertEqual(self.owner.cli("action", lookup), {"status": "absent"})
            self.assertFalse(self.test.admissions or self.test.sends)
            self.assertFalse((self.root / "argv.jsonl").exists())
        self.assertEqual(self.drive(tide, lambda r: r["status"] == "done")["healthy"], 2)
        rows = tide.audit()
        self.assertEqual(rows[0]["request"], pending["request"])
        self.check_server_jobs(rows, slots)
        self.finish(tide, 4)

    def test_owner_refuses_a_server_changed_after_approval(self):
        slots = self.server_slots()
        tide = self.install_server_tide([slots["codex"], slots["claude"]])
        self.assertEqual(tide.step()["reason"], "unknown")
        pending, = tide.audit()
        self.assertEqual((pending["id"], pending["state"]), ("start-1", "reserved"))
        path = self.root / "cfg/model-servers.json"
        original = path.read_text()
        changed = json.loads(original)
        changed["servers"][0]["base_url"] += "/replaced"
        path.write_text(json.dumps(changed))
        tide.pump()
        self.assertEqual(tide.step()["status"], "blocked")
        refused, = tide.audit()
        self.assertEqual((refused["request"], refused["state"]), (pending["request"], "refused"))
        lookup = dict(tide._owner(self.test.machine), request=refused["request"], input_sha256=refused["digest"])
        self.assertEqual(self.owner.cli("action", lookup), {"status": "refused"})
        # Restoring the configuration cannot revive an earlier refusal.
        path.write_text(original)
        action = dict(lookup, target=next(iter(tide.targets)), slot=0, expected_model=slots["codex"]["model"])
        self.assertEqual(self.owner.cli("start", action), {"status": "refused"})
        tide.pump()
        self.assertEqual(tide.step()["status"], "blocked")
        self.assertEqual(tide.audit(), [refused])
        self.assertFalse(self.test.sends or self.test.lookups)
        self.assertFalse((self.root / "argv.jsonl").exists())

    def test_native_launch_rechecks_the_expected_server_root(self):
        # Simulate the config changing between owner admission and the
        # child CLI reading its own launch settings.
        for agent, slot in self.server_slots().items():
            with self.subTest(agent=agent):
                server = slot["server"]
                args = [str(self.cli), "--expect-machine", self.test.machine, agent, slot["folder"],
                        "--new", "-n", "stale", "-d", "--launch-id", str(uuid.uuid4()),
                        "--model-server", server["name"], "--model", slot["model"]]
                env = dict(self.owner.env, HGS_EXPECT_MODEL_SERVER_ROOT_V1=server["root"] + "/old")
                result = self.owner.custody.run(args, cwd=self.owner.project, env=env, input="",
                                                text=True, capture_output=True, timeout=20)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("The selected model server has changed", result.stderr)
                self.assertFalse((self.root / "argv.jsonl").exists())
                listed = json.loads(self.owner.hgs("model-server", "sessions", server["name"], "--json"))
                self.assertEqual(listed["sessions"], [])

    def selected_members(self, launch, *, worker="codex"):
        # Enter just below the native picker. The desktop manager must resolve
        # the reviewed IDs itself before it can request an owner grant.
        session_desktop, dispatch, ready = self.desktop_team()
        folder = self.owner.project
        info = folder.stat()
        slots = [dict(computer="", agent=agent, folder=str(folder), device=str(info.st_dev),
                      inode=str(info.st_ino)) for _, agent in MEMBERS]
        slots[1]["agent"] = worker
        for i in (2, 4):
            slot = slots[i - 1]
            name = launch(slot["agent"], f"selected-{i}")
            origin = self.origin(name)
            self.chosen[i] = origin
            slot["selected"] = {k: origin[k] for k in ("name", "launch_id", "session_id", "run_id", "conversation_id")}
        approval = dict(id=PACKAGE, generation=ready["generation"], digest=ready["digest"])
        stale = dict(slots[1], selected=dict(slots[1]["selected"], run_id=str(uuid.uuid4())))
        with self.assertRaisesRegex(session_desktop.Failure, "destination"):
            dispatch("enable", **approval, scope=dict(targets=[slots[0], stale, *slots[2:]]))
        self.assertEqual(self.owner.cli("access", {})["entries"], [])
        enabled, = dispatch("enable", **approval, scope=dict(targets=slots))["providers"]
        pin = dict(id=PACKAGE, generation=enabled["generation"])
        self.assertEqual(self.request(GROUPS)["groups"], [])
        # A document can fill a fresh installation without granting permission
        # to dispatch or replacing the reviewed targets. Exercise a command
        # large enough to exceed the ordinary worker and display frame.
        self.click("designer")
        view = self.request(dict(self.page, op="view"))
        upload = next(a for a in view["view"]["actions"] if a["id"] == "import-plan")
        self.assertEqual(upload["document"]["maxBytes"], 65536)
        task = dict(text="Prepare a small example", criteria="", owner=2,
                    pipeline="docs", minutes=5, deps=[])
        data = dict(format="whitewh.team/1", name="Field guide", goal="Document the release",
                    members=[m[0] for m in MEMBERS],
                    phases=[dict(name="Example", barrier=True, tasks=[task])])
        request = dict(self.page, op="command", id=upload["id"], token=view["token"],
                       document=json.dumps(data).ljust(65536, "\t"))
        self.assertEqual(self.request(request), {"status": "applied"})
        self.assertEqual(self.request(request), {"status": "stale"})
        self.assertEqual(self.request(dict(self.page, op="outcome", token=view["token"])),
                         {"status": "applied"})
        self.assertTrue(dispatch("tick", **pin)["idle"])
        self.assertFalse(self.test.admissions)

        # Without an attached tool the team must offer a way to connect one
        # or choose manual review. Correct the draft without a restart.
        self.click("open", "1")
        self.click("pipeline", "release")
        self.click("home")
        blocked = self.request(dict(self.page, op="view"))["view"]
        self.assertNotIn("approve", {a["id"] for a in blocked["actions"]})
        guidance = "\n".join(row["value"] for row in blocked["rows"])
        self.assertIn("console.py installed attach", guidance)
        self.assertIn("manual review", guidance)
        self.assertTrue(dispatch("tick", **pin)["idle"])
        self.assertFalse(self.test.admissions)
        self.click("open", "1")
        self.click("pipeline", "docs")
        self.click("home")

        self.run_phase(dispatch, pin)
        group, = self.request(GROUPS)["groups"]
        self.assertEqual([m["launch"] for m in group["members"]], [self.chosen[i]["launch_id"] for i in (2, 4)])
        self.assertEqual([m["conversation"] for m in group["members"]],
                         [self.chosen[i]["conversation_id"] for i in (2, 4)])
        self.assertEqual(len(self.test.admissions), 6)
        self.assertEqual([s[0] for s in self.test.sends], [self.chosen[i]["name"] for i in (2, 4, 2, 4)])

        # A step drafted from the existing member's tab must stay with that
        # session for work and self-check. The person decides on the result.
        self.click("phases")
        self.click("extend", "Follow-up")
        tab = dict(self.page, surface="tab", selection=group["members"][0]["selection"])
        offer = self.request(dict(tab, op="view"))
        step, = (a for a in offer["view"]["actions"] if a["id"].startswith("step-2."))
        add = dict(tab, op="command", token=offer["token"], id=step["id"], value="Check the example")
        self.assertEqual(self.request(add), {"status": "applied"})
        self.assertTrue(dispatch("tick", **pin)["idle"])
        self.assertEqual(len(self.test.admissions), 6)
        self.run_phase(dispatch, pin)
        self.assertEqual([s[0] for s in self.test.sends[4:]], [self.chosen[2]["name"]] * 2)
        self.assertEqual([r["id"] for r in self.test.calls if r["op"] == "send"][-2:],
                         ["work-2-1", "verify-2-1"])
        self.click("workflow")
        self.click("waiting")
        self.click("accept")
        self.assertTrue(dispatch("tick", **pin)["idle"])
        self.assertEqual(self.request(dict(self.page, op="view"))["view"]["rows"][0]["label"], "Done")
        self.assertEqual(len(self.test.admissions), 8)
        ended, = dispatch("disable", **pin)["providers"]
        self.assertEqual(ended["session"]["phase"], "ended")
        with self.assertRaisesRegex(session_desktop.Failure, "stale"):
            dispatch("tick", **pin)
        self.assertEqual(dispatch("remove", id=PACKAGE, generation=ended["generation"]), {"providers": []})
        self.assertEqual(len((self.root / "argv.jsonl").read_text().splitlines()), 2)
        for origin in self.chosen.values():
            self.assertEqual(self.origin(origin["name"]), origin)


if __name__ == "__main__":
    unittest.main()
