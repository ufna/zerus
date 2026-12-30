"""Complete provider workflow on an isolated real CLI with scripted terminals.

ZERUS_TEST_BWRAP=1 HGS_TEST_BIN=/path/to/hgs python3 -B tests/test_provider_workflow.py
"""
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import time
import unittest
from unittest.mock import patch
import uuid

import test_pause
import test_tasks
import test_provider_session_host as terminals


# Match the documented arithmetic only in the scripted agent. The operator
# has no idea how to route jobs or what any of these values mean.
ANSWERS = r'''
    import re
    if agent == "codex":
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    if "How many pieces in 6 trays of 4" in item:
        value = 24
    elif m := re.search(r"Check (\d+) \+ (\d+) = (\d+)", item):
        value = int(int(m[1]) + int(m[2]) == int(m[3]))
    elif m := re.search(r"Calculate (?:only )?(\d+) \+ (\d+)( \+ 1)?", item):
        value = int(m[1]) + int(m[2]) + bool(m[3])
    elif m := re.search(r"Compute (\d+) ([+-]) (\d+)", item):
        value = int(m[1]) + (1 if m[2] == "+" else -1) * int(m[3])
    else:
        raise RuntimeError("unrecognized assignment")
'''
FINISHED = '''
    if agent == "codex":
        event("Stop", require_success=True, last_assistant_message="OK")
        prompt()
'''


def digest(path):
    with path.open("rb") as fp:
        return sha256_stream(fp)


def sha256_stream(stream):
    h = sha256()
    for data in iter(lambda: stream.read(1024 * 1024), b""):
        h.update(data)
    return h.hexdigest()


@unittest.skipUnless(sys.platform == "linux" and test_pause.TMUX and os.environ.get("ZERUS_TEST_BWRAP") == "1",
                     "opt-in Linux mounts and private tmux")
class Workflow(unittest.TestCase):
    def setUp(self):
        # The private terminal fixture clears the process environment.
        self.seed_cli = Path(os.environ.get("ZERUS_FIXTURE_TASKS_BIN") or test_pause.HGS).resolve()
        self.test = terminals.SessionHost()
        self.addCleanup(self.test.doCleanups)
        probe = terminals.PROBE.replace(terminals.ANSWER, ANSWERS)
        probe = probe.replace("    with (home / (", FINISHED + "    with (home / (")
        with patch.object(terminals, "PROBE", probe):
            self.test.setUp()
        self.root = self.test.fixture.root
        self.cli = test_pause.HGS
        self.kit = test_pause.REPO / "scripts/extensions/provider_lab"
        with patch.object(sys, "path", [str(test_pause.REPO), str(test_pause.REPO / "examples/provider-build"), *sys.path]):
            import provider_build
            import repository_authority
            self.authority = repository_authority
            self.build_error = provider_build.ReviewError
            from scripts.extensions.provider_lab import session_update, session_views
        self.updates = session_update
        self.views = session_views.SessionViews
        self.fixture = provider_build.fixture
        self.page = dict(provider="demo.foundry", surface="page", selection=None)

    def install(self, name, source, slots, limit):
        targets = [dict(machine=self.test.machine,
                        slots=[dict(agent=a, account="native-" + a, folder=str(self.test.fixture.project))
                               for a in group]) for group in slots]
        review = dict(package="demo."+name, project=self.test.project, sha256=digest(source),
                      limit=limit, expires=int(time.time()) + 600, targets=targets)
        host = self.test.Host.install(self.root / name, source, review, cli=self.cli)
        self.addCleanup(host.close)
        return host

    def snapshot(self, *, initial=False):
        state = self.root / "state"
        return {str(p.relative_to(state)): digest(p) for key in ("teams", "replica", "tasks")
                for p in (state / key).rglob("*") if p.is_file()}

    def drive(self, host, stop):
        deadline = time.monotonic() + 220
        while True:
            for log in self.root.glob("answers-*"):
                for line in log.read_text().splitlines(keepends=True):
                    if line.endswith("\n"):
                        self.assertEqual(json.loads(line)[0], 0, "scripted result submission refused")
            result = host.step()
            self.assertNotEqual(result.get("status"), "blocked", result.get("reason"))
            if stop(result):
                return result
            self.assertLess(time.monotonic(), deadline)
            host.pump()
            time.sleep(.025)

    def finish(self, host, size):
        rows = host.audit()
        self.assertEqual(len(rows), size)
        for row in rows:
            self.assertEqual(row["state"], "confirmed")
            if row["op"] == "send":
                self.assertIsNotNone(row["result"])
                self.assertEqual(row["delivery"], "submitted")
        host.remove()
        self.assertEqual(host._status(), "removed")
        self.assertEqual(host.audit(), rows)

    def member(self, host, start, label, primary=False):
        row, = (r for r in host.audit() if r["id"] == start)
        self.assertEqual((row["op"], row["state"]), ("start", "confirmed"))
        binding = self.test.fixture.binding(row["name"])
        return dict(label=label, primary=primary, machine=self.test.machine,
                    launch=row["request"], run=binding["run_id"], conversation=binding["conversation_id"])

    def crew_tabs(self, request, batch, group):
        report = request({"op": "groups", "provider": self.page["provider"]})
        tabs = {}
        for member in report["groups"][0]["members"]:
            selection = member.pop("selection")
            self.assertRegex(selection, r"^member\.[0-9a-f]{32}$")
            tabs[member["label"]] = selection
        self.assertEqual(len(set(tabs.values())), len(group["members"]))
        self.assertEqual(report, dict(generation=batch.generation, groups=[group]))
        return tabs

    def edit_job(self, request, tabs, label, number, value):
        tab = dict(self.page, surface="tab", selection=tabs[label])
        offer = request(dict(tab, op="view"))
        self.assertEqual(offer["view"]["title"], "Foundry / " + label)
        edit, = (a for a in offer["view"]["actions"] if a["label"] == f"Change job {number}")
        pin = dict(tab, token=offer["token"])
        change = dict(pin, op="command", id=edit["id"], value=value)
        self.assertEqual(request(dict(change, selection=tabs["Reviewer"])), {"status": "stale"})
        self.assertEqual(request(change), {"status": "applied"})
        self.assertEqual(request(change), {"status": "stale"})
        return dict(pin, op="outcome")

    def task_record(self):
        # The reduced host has no task commands. Its qualification supplies
        # a separate full CLI solely to populate and read the private fixture.
        env = self.test.fixture.env.copy()

        def call(*args, body=""):
            proc = subprocess.run([str(self.seed_cli), *args], input=body, text=True, capture_output=True,
                                  cwd=self.test.fixture.project, env=env, timeout=30)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            return proc.stdout
        catalog = dict(projects=[dict(id=self.test.project, name="orchard", color="#123456",
                                      folders=[], sessions=[])])
        call("swarm", "initialize", body=json.dumps(catalog))
        # Use the agent contract, including when a developer runs this test
        # under an agent. Never ask for a person-only change.
        env.update(HGS_SESSION="codex/fixture", HGS_RUN_ID="run-" + str(uuid.uuid4()))
        test_tasks.agent_record(self.root / "state", env, env["HGS_SESSION"], env["HGS_RUN_ID"])
        return self.seed_tasks(call, env)

    def seed_tasks(self, call, env):
        record = json.loads(call("task", "add", "--project", "orchard", "--json",
                                 body="Preserve this fixture task"))["task"]

        def read():
            return json.loads(call("task", "get", record["ref"]))["task"]
        self.assertEqual(read()["uuid"], record["uuid"])
        return read

    def stage_upgrade(self, batch, v2):
        self.assertEqual(self.updates.upgrade(batch, v2, digest(v2), schema=2), "pending")

    def restore(self, batch, path):
        self.assertEqual(self.updates.rollback(batch, digest(path)), "active")

    def run_batch(self, preview):
        read_task = self.task_record()
        original_task = read_task()
        for name in ("tasks", "teams", "replica"):
            canary = self.root / "state" / name / "example.record"
            canary.parent.mkdir(exist_ok=True, parents=True)
            canary.write_text(uuid.uuid4().hex)
        if preview:
            marker = self.root / "state/teams/preview"
            marker.parent.mkdir(exist_ok=True, parents=True)
            marker.write_text("on\n")
        before = self.snapshot(initial=True)
        fixed = [self.cli, *self.kit.glob("*.py"), test_pause.REPO / "examples/foundry/foundry.py",
                 test_pause.REPO / "examples/provider-build/provider_build.py",
                 test_pause.REPO / "examples/provider-build/repository_authority.py"]
        binaries = {p: digest(p) for p in fixed}
        path = test_pause.REPO / "examples/foundry/foundry.py"
        tide = self.install("tide", self.kit/"tide.py", [["codex"], ["codex"]], 4)
        self.drive(tide, lambda r: r["completed"] == 1)
        batch = self.install("foundry", path, [["codex", "codex"], ["codex", "claude", "codex"]], 69)
        request = self.views([batch, tide]).request
        self.assertEqual(request({"op":"list"})["providers"], ["demo.foundry", "demo.tide"])
        crew = dict(op="groups", provider="demo.foundry")
        probes = dict(op="groups", provider="demo.tide")
        self.assertEqual(request(crew), dict(generation=batch.generation, groups=[]))
        tide_group = dict(id="main", label="Tide probes", members=[self.member(tide, "start-1", "West")])
        self.assertEqual(request(probes), dict(generation=tide.generation, groups=[tide_group]))
        tab = dict(self.page, surface="tab", selection="a"*32)
        old = request(dict(tab, op="view"))
        def click(action, **args):
            ticket = request(dict(self.page, op="view"))
            return request(dict(self.page, op="command", token=ticket["token"], id=action, **args))["status"]
        self.assertEqual(click("edit", value="1 7"), "applied")
        self.assertEqual(request(dict(tab, op="command", id=old["view"]["actions"][0]["id"],
                                      token=old["token"])), {"status": "stale"})
        self.assertEqual(click("begin"), "applied")
        self.drive(batch, lambda r: r["pending"] == "seed")
        batch_group = dict(id="main", label="Foundry batch", members=[
            self.member(batch, "start-1", "Lead", primary=True),
            self.member(batch, "start-worker-a", "Worker A"),
            self.member(batch, "start-worker-b", "Worker B"),
            self.member(batch, "start-reviewer", "Reviewer"),
        ])
        tabs = self.crew_tabs(request, batch, batch_group)
        effects = batch.audit()
        check_edit = self.edit_job(request, tabs, "Worker A", 3, "8")
        self.assertEqual(batch.audit(), effects)
        self.assertEqual(request(probes), dict(generation=tide.generation, groups=[tide_group]))
        v2 = self.root / "upgrade.py"
        v2.write_bytes(path.read_bytes().replace(b'"title": "Foundry"', b'"title": "Foundry 2"'))
        self.assertNotEqual(digest(v2), digest(path))
        prior = batch.generation
        self.stage_upgrade(batch, v2)
        self.assertEqual(request(crew), {"status": "unavailable"})
        batch.close()
        batch = self.test.Host(self.root/"foundry", cli=self.cli)
        self.addCleanup(batch.close)
        self.test.fixture.wait(lambda: (batch.pump(), self.updates.resume(batch))[1] == "active")
        self.assertNotEqual(batch.generation, prior)
        self.assertEqual(request({"op": "list"})["providers"], ["demo.tide"])
        self.assertEqual(request(crew), {"status": "unavailable"})
        upgraded = self.views([batch]).request
        updated_tabs = self.crew_tabs(upgraded, batch, batch_group)
        self.assertTrue(set(updated_tabs.values()).isdisjoint(tabs.values()))
        self.assertEqual(upgraded(check_edit), {"status": "applied"})
        fresh = upgraded(dict(self.page, op="view"))
        self.assertEqual(fresh["view"]["title"], "Foundry 2")
        self.drive(batch, lambda r: r["status"] == "build")
        self.restore(batch, path)
        self.assertEqual(upgraded(crew), {"status": "unavailable"})
        restored = self.views([batch]).request
        prior_tabs = self.crew_tabs(restored, batch, batch_group)
        self.assertTrue(set(prior_tabs.values()).isdisjoint([*tabs.values(), *updated_tabs.values()]))
        pause = batch.step()
        self.assertEqual((pause["status"], pause["completed"]), ("build", 15))
        with closing(sqlite3.connect(batch.state_dir/"checkpoint")) as db:
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 1)
        with self.fixture() as build:
            receipt = build.build(pause["ticket"])
            self.assertEqual(build.verify(pause["ticket"], receipt), 9455)
            for ticket, evidence in ((uuid.uuid4().hex, receipt),
                                     (pause["ticket"], dict(receipt, artifactSha256="0"*64))):
                with self.assertRaises(self.build_error):
                    build.verify(ticket, evidence)
            # A build proves the artifact. Only the trusted companion can
            # approve a separate create-only ref in this disposable repository.
            scope = self.authority.proposal(batch, build, pause["ticket"], receipt)
            approval = self.authority.approve(batch, build, pause["ticket"], receipt, scope)
            publication = self.authority.publish(batch, approval, build, pause["ticket"], receipt)
            self.assertEqual(publication, dict(status="confirmed", head=receipt["head"],
                                               ref="refs/provider-results/" + receipt["lease"]))
            self.assertEqual(self.authority.publish(batch, approval, build, pause["ticket"], receipt),
                             publication)
            envelope = dict(generation=batch.generation, package=digest(path), receipt=receipt,
                            publication=publication)
            proof = sha256(json.dumps(envelope, sort_keys=True).encode()).hexdigest()
            with (self.root / "build-proof.json").open("x") as output:
                json.dump(envelope, output, sort_keys=True)
            value = pause["ticket"] + " " + proof
            nonce = uuid.uuid4().hex
            for _ in range(2):
                self.assertEqual(batch.notify(nonce, value), {"status": "applied"})
        self.drive(batch, lambda r: r["pending"] == "make-16-1")
        batch_group["members"][2] = self.member(batch, "start-worker-c", "Worker C")
        relief = self.crew_tabs(restored, batch, batch_group)
        self.assertNotIn(prior_tabs["Worker B"], relief.values())
        self.assertEqual(prior_tabs["Worker A"], relief["Worker A"])
        check_relief = self.edit_job(restored, relief, "Worker C", 18, "4")
        done = self.drive(batch, lambda r: r["status"] == "done")
        self.assertEqual((done["completed"], done["total"], done["returns"], done["evidence"]), (30, 171, 1, proof))
        self.assertEqual(restored(check_relief), {"status": "applied"})
        self.assertEqual(self.crew_tabs(restored, batch, batch_group), relief)
        history, other = batch.audit(), tide.audit()
        # The edits offset each other. Check the actual replies on both sides
        # of the handover so the final sum cannot hide a pair of lost edits.
        replies = {row["id"]: row["result"] for row in history}
        self.assertEqual((replies["make-3-1"], replies["make-17-1"], replies["make-18-1"]), (41, 116, 120))
        self.assertEqual(history[0]["id"], other[0]["id"])
        self.assertFalse({x["request"] for x in history} & {x["request"] for x in other})
        self.assertEqual(len({x["generation"] for x in history}), 3)
        self.assertEqual({x["program_digest"] for x in history}, {digest(path), digest(v2)})
        self.assertTrue(all(x["wire_digest"] for x in history if x["op"] == "send"))
        self.assertEqual(digest(self.root / "build-proof.json"), done["evidence"])
        self.finish(batch, 69)
        self.assertEqual(restored(crew), {"status": "unavailable"})
        self.assertEqual(self.drive(tide, lambda r: r["status"] == "done")["healthy"], 2)
        tide_group["members"].append(self.member(tide, "start-2", "East"))
        self.assertEqual(request(probes), dict(generation=tide.generation, groups=[tide_group]))
        self.finish(tide, 4)
        self.assertEqual(request(probes), {"status": "unavailable"})
        self.assertEqual(len(self.test.sends), 66)
        self.assertEqual(len({s[1] for s in self.test.sends}), 66)
        self.assertEqual(len({s[2] for s in self.test.sends}), 66)
        # Both packages and every generation used the owner protocol for
        # every effect, including sends on workers inherited during rotation.
        self.assertEqual(self.test.admissions, {
            row["request"]: (row["generation"], row["op"], row["digest"])
            for row in [*history, *tide.audit()]
        })
        self.assertEqual(before, self.snapshot())
        self.assertEqual(read_task(), original_task)
        self.assertEqual({p: digest(p) for p in fixed}, binaries)

    def test_preview_off(self):
        self.run_batch(False)

    def test_preview_on(self):
        self.run_batch(True)


if __name__ == "__main__":
    unittest.main()
