"""Migrate an old task across process restarts and reassign it across writers."""
import copy
import hashlib
import json
import subprocess
import unittest

from tests import test_swarm, test_tasks


class TaskWriterOwnership(unittest.TestCase):
    def test_only_the_composition_root_links_the_teams_implementation(self):
        for path in (test_tasks.REPO / "extensions/tasks/cli").rglob("*.rs"):
            with self.subTest(path=path):
                self.assertNotRegex(
                    path.read_text(),
                    r"agent-teams/|\bzerus_team_plan\b|crate::(?:desktop::)?teams\b|\b(?:native_team|team_deliver)::",
                )

    def test_session_evidence_has_no_scheduling_or_task_dependencies(self):
        root = test_tasks.REPO
        for path in ("src/state/live_checkout.rs", "src/state/session_ops.rs", "src/desktop/session_observation.rs"):
            with self.subTest(path=path):
                self.assertNotRegex(
                    (root / path).read_text(),
                    r"agent-teams/|\b(?:zerus_team_plan|zerus_replica|team_extension|task_integrations|teams|tasks)\b",
                )
        for path in ("availability.rs", "fleet.rs", "launch/edits.rs", "launch/effects.rs", "launch/member.rs"):
            with self.subTest(path=path):
                policy = (root / "extensions/agent-teams/actor" / path).read_text()
                production = policy.split("#[cfg(test)]\nmod ", 1)[0]
                self.assertNotRegex(production, r"desktop_catalog_|state\.sqlite3|\brusqlite\b|std::(?:fs|process)::")

    def test_assignment_paths_do_not_save_task_documents_directly(self):
        root = test_tasks.REPO
        writers = [
            root / "src/teams/tasks.rs",
            root / "src/teams/tasks/intake.rs",
            root / "src/desktop/teams/person_actions/intake.rs",
            root / "src/desktop/teams/actor/maintenance.rs",
        ]
        for path in (root / "extensions/agent-teams/tasks").rglob("*.rs"):
            if path.name != "tests.rs" and "tests" not in path.relative_to(root).parts:
                writers.append(path)
        for path in writers:
            with self.subTest(path=path):
                self.assertNotRegex(path.read_text(), r"\.\s*save\s*\(")


class TaskCutoverBoundary(unittest.TestCase):
    def setUp(self):
        swarm = self.swarm = test_swarm.Swarm(methodName="runTest")
        self.addCleanup(swarm.doCleanups)
        swarm.setUp()
        swarm.env.update(HOME=str(swarm.root), HGS_SSH=str(swarm.root / "bin/ssh"))
        (swarm.root / "b/config").write_text('HGS_SELF="b"\nHGS_PEERS="a"\n')
        before = swarm.call("a", "get")
        desired = copy.deepcopy(before["organization"])
        desired["projects"].append(test_swarm.project("project-1", "orchard", "a", "/orchard"))
        swarm.patch("a", before, desired)
        swarm.join("a", "b")
        swarm.join("b", "a")
        self.env = {}
        for node in "ab":
            home = swarm.root / node
            env = self.env[node] = dict(swarm.env, HGS_CONFIG_DIR=str(home), HGS_STATE_DIR=str(home / "state"),
                                        HGS_SESSION="codex/worker-" + node, HGS_RUN_ID="run-agent-" + node)
            test_tasks.agent_record(home / "state", env, env["HGS_SESSION"], env["HGS_RUN_ID"])
            test_tasks.join(env, "project-1", env["HGS_SESSION"])
        for node in "aba":
            swarm.call(node, "sync")
        self.hello = {node: swarm.call(node, "hello") for node in "ab"}

    def task(self, node, *args, text=None, ok=True):
        # Each CLI process belongs to this fixture's pinned caller on that node.
        result = subprocess.run([str(test_swarm.HGS), "task", *args, "--project", "project-1", "--json"],
                                env=self.env[node], input=text, capture_output=True, text=True, timeout=40)
        self.assertEqual(result.returncode == 0, ok, result.stderr or result.stdout)
        return json.loads(result.stdout) if ok else result.stderr

    def cutover(self, node, uuid, **action):
        hello = self.hello[node]
        request = dict(swarm_id=hello["swarm_id"], project="project-1", task=uuid, version={}, updates=[],
                       store=hello["replica"]["store"], remaining_ms=5000, cutover=action)
        return self.swarm.call(node, "replica-task", data=request)["cutover"]

    def assert_history_only(self, report):
        self.assertEqual((report["outcome"], report["history_saved"], report["stale"]),
                         ("not_applied", True, "other_attempt"))
        self.assertFalse(report["moved_to_done"] or report["moved_to_review"])

    def test_restart_reuses_the_original_prepare_and_late_report_cannot_move_the_new_executor(self):
        swarm = self.swarm
        vectors = test_tasks.REPO / "crates/replica/tests/vectors"
        uuid = json.loads((vectors / "task-schema1-loro1.16-merged.json").read_text())["uuid"]
        original = (vectors / "task-schema1-loro1.16.loro").read_bytes()
        project = hashlib.sha256(b"project-1").hexdigest()
        files = {n: swarm.root / n / "state/replica" / project / "tasks" / (uuid + ".loro") for n in "ab"}
        for snapshot in files.values():
            snapshot.parent.mkdir(parents=True, exist_ok=True)
            snapshot.write_bytes(original)

        # Simulate the older writer's advertised capabilities on a real inventory.
        old = swarm.root / "spoil-b"
        old.write_text(json.dumps(dict(command="hello", field="replica",
                                       value=dict(self.hello["b"]["replica"], task_schema=7, fence=1))))
        swarm.call("a", "sync")
        assign = ("target", uuid, "codex/worker-a")
        self.assertIn("pending (task_schema)", self.task("a", *assign, ok=False))
        for snapshot in files.values():
            self.assertEqual(snapshot.read_bytes(), original)
            self.assertFalse(snapshot.with_suffix(".cutover").exists())

        # The upgraded peer exits with an outstanding Prepare. A new process
        # must recover its exact store, token and version before any assignment.
        old.unlink()
        prepared = self.cutover("b", uuid, action="prepare")
        self.assertEqual(prepared["kind"], "prepared")
        self.assertIsNone(prepared["admitted_seal"])
        capture = prepared["capture"]
        self.assertEqual(json.loads(files["b"].with_suffix(".prepare").read_text())["capture"], capture)
        self.assertEqual(self.cutover("b", uuid, action="prepare")["capture"], capture)
        swarm.call("a", "sync")
        assigned = self.task("a", *assign)["task"]
        self.assertEqual((assigned["stage"], assigned["target"]["session"]), ("todo", "codex/worker-a"))
        self.assertFalse(assigned.get("execution"))
        pins = {n: files[n].with_suffix(".cutover").read_bytes() for n in "ab"}
        seal = json.loads(pins["a"])["seal"]
        self.assertEqual(seal["captures"][self.hello["b"]["node_id"]], capture)
        identity = self.cutover("a", uuid, action="export", seal="")["seal"]
        for n in "ab":
            self.assertEqual(json.loads(pins[n])["store"], self.hello[n]["replica"]["store"])
            self.assertEqual(json.loads(pins[n])["seal"], seal)
            self.assertFalse(files[n].with_suffix(".prepare").exists())

        started = self.task("a", "start", uuid)
        self.assertEqual(started["reporting"], "attempt")
        first = started["report_attempt"]
        report = ("report-attempt", started["task"]["ref"], "--attempt", first)
        self.assertEqual(started["report_command"], "hgs task " + " ".join(report))
        ready = self.task("a", *report, text="First pass")
        self.assertEqual((ready["outcome"], ready["moved_to_done"]), ("applied", True))
        self.task("a", "stage", uuid, "todo")
        swarm.call("b", "sync")
        self.task("b", "target", uuid, "codex/worker-b")
        successor = self.task("b", "start", uuid)
        execution = successor["task"]["execution"]
        self.assertNotEqual(first, successor["report_attempt"])
        self.assertEqual(execution["current"]["executor"]["session"], "codex/worker-b")
        self.assert_history_only(self.task("b", "report", uuid, text="Unpinned report"))
        swarm.call("a", "sync")
        self.assertEqual(self.task("a", "get", uuid)["task"]["execution"]["current"]["id"],
                         successor["report_attempt"])
        self.assert_history_only(self.task("a", *report, text="Late first pass"))
        swarm.call("b", "sync")
        current = self.task("b", "get", uuid)["task"]
        self.assertEqual((current["stage"], current["execution"]), ("active", execution))
        late = [entry for entry in current["log"] if entry.get("text") == "Late first pass"]
        self.assertEqual(len(late), 1)
        self.assertEqual((late[0]["reported_attempt"], late[0]["report_applied"]), (first, False))
        for n in "ab":
            self.assertEqual(files[n].with_suffix(".cutover").read_bytes(), pins[n])
            self.assertEqual(self.cutover(n, uuid, action="export", seal=identity)["kind"], "admitted")

        # The protocol is task-local. A fresh direct start still has no execution floor.
        direct = self.task("a", "add", "--start", text="Unrelated legacy work")
        self.assertEqual(direct["reporting"], "legacy")
        self.assertNotIn("report_attempt", direct)
        self.assertTrue(self.task("a", "report", direct["task"]["uuid"], text="Legacy result")["moved_to_done"])


if __name__ == "__main__":
    unittest.main()
