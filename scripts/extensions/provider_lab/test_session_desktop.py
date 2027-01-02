"""Installed session operator. The fake owner cannot start a real agent."""
from contextlib import closing, ExitStack
from pathlib import Path
import json
import os
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

if sys.platform in ("linux", "darwin"):
    if __package__:
        from . import session_desktop as manager
    else:
        import session_desktop as manager


WORKROOM = Path(__file__).resolve().parents[3] / "examples/workroom/workroom.py"

SOURCE = '''# zerus-provider: {"id":"test.large","name":"Large","api":"provider.session/1","targets":"16"}
import json
API = {"view": 1}
def view(path, event):
    count = len(json.loads(path.read_bytes())) if path.exists() else 0
    return {"title": "Targets", "revision": 1, "rows": [{"label": "Count", "value": str(count)}], "actions": []}
def native_step(path, call):
    path.write_text(json.dumps(call({"op": "targets"})["targets"]))
    return {"idle": True}
#'''


ISOLATED = ((sys.platform == "linux" and os.environ.get("ZERUS_LAB_BWRAP") == "1")
            or (sys.platform == "darwin" and os.environ.get("ZERUS_LAB_MAC") == "1"))


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "desktop session coordinator")
class Installed(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        home = Path(directory.name).resolve()
        self.root = home / "registry"
        self.scope = dict(folder=str(home), device=str(home.stat().st_dev), inode=str(home.stat().st_ino))
        self.machine = str(uuid.uuid4())
        self.local = dict(self.scope, agent="claude", computer="", account="local-claude")
        self.peer = dict(machine=str(uuid.uuid4()), agent="codex", computer="mac", folder="/peer/work")
        self.plan = [dict(self.peer, agent="claude", account="peer.account"), self.local, self.peer]
        mocks = ExitStack()
        self.addCleanup(mocks.close)
        mocks.enter_context(patch.object(manager, "_local", return_value=self.machine))
        self.calls, self.routes, self.grants, self.failures = [], [], {}, set()
        mocks.enter_context(patch.object(manager.Host, "_run", autospec=True, side_effect=self.cli))

    def cli(self, host, argv, stdin):
        if argv[-1] == "version":
            return b"hgs"
        if argv[-2] == "caller":
            return b'{"status":"verified"}'
        if argv[-1].endswith("--describe"):
            return manager._bytes(dict(sessionAuthority=dict(api="session.owner/1", existingSession=True,
                existingAgents=["codex", "claude", "kimi"], maxTargets=16, observedModel=True, observedEffort=True,
                modelServer=True)))
        if argv[0] == "/usr/bin/ssh":
            self.assertIn("-oStrictHostKeyChecking=yes", argv)
            route, op = argv[-2], argv[-1].split()[-2]
        else:
            self.assertEqual(argv[0], "/unused")
            route, op = "", argv[-2]
        body = json.loads(stdin)
        self.assertNotIn(body["key"], " ".join(argv))
        self.calls.append(op)
        self.routes.append((route, op))
        if op == "authorize":
            self.assertEqual(body["owner"], self.peer["machine"] if route else self.machine)
            if route:
                self.assertIn(body["owner"], argv[-1])
            self.assertEqual(body["limit"], getattr(self, "expected_limit", 128))
            self.assertEqual(body["per_hour"], body["limit"])
            self.grants[host.generation, route] = body
        elif op in ("revoke", "close"):
            self.assertEqual(host.cli_timeout, 15)
            self.assertEqual(body["key"], self.grants[host.generation, route]["key"])
        if (route, op) in self.failures:
            raise TimeoutError("link down")
        if op == "authorize":
            return manager._bytes(dict(owner=body["owner"], key=body["key"], grant=str(uuid.uuid4())))
        if op in ("revoke", "close"):
            return b'{"status":"revoked"}'
        self.fail(f"unexpected operation {op}")

    def request(self, op, **args):
        return manager.dispatch(self.root, dict(op=op, **args), cli="/unused")

    def path(self, name):
        # The registry is locked by the simulated owner call. Open read-only.
        with closing(manager.sqlite3.connect((self.root / "registry.db").as_uri() + "?mode=ro", uri=True)) as db:
            key, = db.execute("SELECT installation FROM session_packages WHERE id=?", (name,)).fetchone()
        return self.root / ("sessions-" + key)

    def add(self, name="example.workroom"):
        source = WORKROOM.read_text().replace("example.workroom", name)
        return self.request("add", source=source)["providers"][-1]

    def change(self, row, op):
        fields = dict(scope=self.scope, digest=row["digest"]) if op == "enable" else {}
        return self.request(op, id=row["id"], generation=row["generation"], **fields)["providers"]

    def configure(self, row, targets, **review):
        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            return self.request("enable", id=row["id"], generation=row["generation"],
                                digest=row["digest"], scope=dict(targets=targets), **review)["providers"][0]

    def selected(self, target):
        chosen = dict(name=target["agent"] + "/fixture/old $tag", launch_id=str(uuid.uuid4()),
                      session_id=str(uuid.uuid4()), run_id=str(uuid.uuid4()), conversation_id=str(uuid.uuid4()))
        origin = dict(chosen, machine_id=target.get("machine", self.machine), fingerprint="d"*64)
        return dict(target, selected=chosen), origin

    def test_trusted_local_tool_cannot_drive_or_rebind_an_installation(self):
        row = self.add()
        def attach(digest=row["digest"]):
            return manager.local_tool(self.root, row["id"], digest)
        with self.assertRaises(manager.Failure), attach():
            self.fail()
        active = self.configure(row, self.plan)
        before = self.calls.copy()
        for pin in (row["generation"], "", "a" * 32):
            with self.assertRaisesRegex(manager.Failure, "stale"), manager.local_tool(
                    self.root, row["id"], row["digest"], generation=pin):
                self.fail()
        with manager.local_tool(self.root, row["id"], row["digest"], generation=active["generation"]) as companion:
            self.assertEqual(companion.record["id"], row["id"])
        with self.assertRaises(manager.Failure), attach("c"*64):
            self.fail()
        with attach() as tool:
            with tool._lock():
                self.assertEqual(tool.active(tool.generation), {"digest": row["digest"]})
            for fn in (tool.pump, tool.step, tool.revoke, tool.remove, tool.enroll, tool.connect):
                with self.assertRaises(manager.Failure):
                    fn()
            self.assertEqual(self.calls, before)
            self.change(active, "disable")
            with self.assertRaises(manager.Failure), tool._lock():
                self.fail()
            with self.assertRaises(manager.Failure):
                tool.notify("e"*32, "example")
        with self.assertRaises(manager.Failure), attach():
            self.fail()

    def test_local_tool_reads_compatible_schemas_without_registry_writes(self):
        active = self.configure(self.add(), self.plan)
        registry = self.root / "registry.db"

        def attach():
            return manager.local_tool(self.root, active["id"], active["digest"], generation=active["generation"])

        def check_read_only():
            before = registry.read_bytes()
            with manager.desktop._store(self.root, False, read_only=True) as db:
                self.assertEqual(db.execute("PRAGMA query_only").fetchone()[0], 1)
                with self.assertRaises(manager.sqlite3.OperationalError):
                    db.execute("DELETE FROM session_packages WHERE 0")
            with patch.object(manager, "_upgrade_registry", side_effect=AssertionError("kit migration")), \
                    attach() as host, host._lock():
                self.assertEqual(host.record["digest"], active["digest"])
            self.assertEqual(registry.read_bytes(), before)

        check_read_only()
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("BEGIN IMMEDIATE")
            db.execute("ALTER TABLE session_packages RENAME TO fresh")
            db.execute(manager._table(65536, 4))
            db.execute("INSERT INTO session_packages SELECT * FROM fresh")
            db.execute("DROP TABLE fresh")
        check_read_only()
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("ALTER TABLE session_packages ADD COLUMN future TEXT")
        before = registry.read_bytes()
        with self.assertRaisesRegex(manager.Failure, "unsupported"), attach():
            self.fail()
        self.assertEqual(registry.read_bytes(), before)

    def test_local_tool_refuses_an_unknown_registry_version(self):
        active = self.configure(self.add(), self.plan)
        registry = self.root / "registry.db"
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("PRAGMA user_version=2")
        before = registry.read_bytes()
        with self.assertRaisesRegex(manager.Failure, "unsupported"), \
                manager.local_tool(self.root, active["id"], active["digest"]):
            self.fail()
        self.assertEqual(registry.read_bytes(), before)

    def test_local_tool_never_repairs_or_upgrades_the_operator_journal(self):
        active = self.configure(self.add(), self.plan)
        path = self.path(active["id"])
        journal = path / "operator.db"

        def refused():
            before = journal.read_bytes()
            with self.assertRaisesRegex(manager.Failure, "unsupported"), \
                    manager.local_tool(self.root, active["id"], active["digest"]):
                self.fail()
            self.assertEqual(journal.read_bytes(), before)

        with closing(manager.Host(path, cli="/unused")) as host, host.db:
            host.db.execute("ALTER TABLE owners DROP COLUMN pinned")
            host.db.execute("ALTER TABLE effects DROP COLUMN result_text")
        refused()
        # A normal desktop open still upgrades the earlier journal.
        with closing(manager.Host(path, cli="/unused")) as host, host.db:
            host.db.execute("SELECT pinned FROM owners")
            host.db.execute("SELECT result_text FROM effects")
            host.db.execute("DROP TABLE control")
        refused()
        with closing(manager.Host(path, cli="/unused")) as host, host.db:
            host.db.execute("ALTER TABLE effects ADD COLUMN future TEXT")
        refused()

    def test_local_tool_waits_only_for_admission_under_one_review_budget(self):
        active = self.configure(self.add(), self.plan)
        before = self.calls.copy()
        now = 0

        def sleep(seconds):
            nonlocal now
            now += seconds
            if now >= release:
                locks.close()

        # Hold real directory locks but advance a test clock for each wait.
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as owner, ExitStack() as locks, \
                patch.object(manager.time, "monotonic", lambda: now), patch.object(manager.time, "sleep", sleep):
            release = 12
            locks.enter_context(manager.desktop._store(self.root, False))
            with manager.local_tool(self.root, active["id"], active["digest"]) as host:
                self.assertGreaterEqual(now, 12)
                release = 30
                locks.enter_context(owner._lock())
                with host._lock(seconds=1):
                    self.assertGreaterEqual(now, 30)
                    now += 60  # Computing a plan under the lease costs no wait budget.
                release = 170
                locks.enter_context(owner._lock())
                with self.assertRaisesRegex(manager.Failure, "busy"), host._lock():
                    self.fail()
                self.assertAlmostEqual(now, 95, delta=.06)
                host.settle_timeout = 100
                actions = []
                with self.assertRaisesRegex(manager.Failure, "busy"), host._lock():
                    actions.append(now)
                    raise manager.Failure("busy")
                self.assertEqual(actions, [now])
                self.assertAlmostEqual(now, 170, delta=.06)
        self.assertEqual(self.calls, before)

    def test_explicit_remove_forgets_exact_tool_and_action_before_id_reuse(self):
        active = self.configure(self.add(), self.plan)
        key = manager.sha256(active["id"].encode()).hexdigest()
        receipt = self.root / f"local-action-{key}.json"
        binding = self.root / f"local-tool-{active['generation']}.json"
        other = self.root / ("local-action-" + "0"*64 + ".json")
        source = self.root.parent / "SHA256SUMS"
        for path in (receipt, binding, other, source):
            path.write_text("keep")
            path.chmod(0o600)
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.change(active, "remove")
        stopped, = self.change(active, "disable")
        self.assertTrue(receipt.is_file() and binding.is_file())
        with receipt.open("rb") as running:
            manager.fcntl.flock(running, manager.fcntl.LOCK_EX | manager.fcntl.LOCK_NB)
            with self.assertRaisesRegex(manager.Failure, "busy"):
                self.change(stopped, "remove")
            with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
                self.assertEqual(host._status(), "revoked")
            self.assertTrue(receipt.is_file() and binding.is_file())
        # A child which opened the receipt but has not locked it yet must
        # find that its reservation is no longer current after removal.
        remove = manager.Host.remove
        with receipt.open("rb") as delayed:
            def while_removing(host):
                with self.assertRaises(BlockingIOError):
                    manager.fcntl.flock(delayed, manager.fcntl.LOCK_EX | manager.fcntl.LOCK_NB)
                remove(host)

            with patch.object(manager.Host, "remove", while_removing):
                self.assertEqual(self.change(stopped, "remove"), [])
            manager.fcntl.flock(delayed, manager.fcntl.LOCK_EX | manager.fcntl.LOCK_NB)
            self.assertEqual(os.fstat(delayed.fileno()).st_nlink, 0)
        self.assertFalse(receipt.exists())
        self.assertFalse(binding.exists())
        self.assertEqual((other.read_text(), source.read_text()), ("keep", "keep"))
        successor = self.configure(self.add(), self.plan)
        successor_binding = self.root / f"local-tool-{successor['generation']}.json"
        self.assertNotEqual(binding, successor_binding)
        successor_binding.write_text("new")
        receipt.write_text("new")
        self.change(successor, "disable")
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.change(stopped, "remove")
        self.assertEqual((successor_binding.read_text(), receipt.read_text()), ("new", "new"))

    def test_remove_preserves_an_unsafe_tool_receipt_for_review(self):
        active = self.configure(self.add(), self.plan)
        stopped, = self.change(active, "disable")
        key = manager.sha256(active["id"].encode()).hexdigest()
        receipt = self.root / f"local-action-{key}.json"
        other = self.root.parent / "other"
        other.write_text("keep")
        receipt.symlink_to(other)
        with self.assertRaisesRegex(manager.Failure, "store"):
            self.change(stopped, "remove")
        self.assertTrue(receipt.is_symlink())
        receipt.unlink()
        receipt.write_text("keep")
        receipt.chmod(0o644)
        with self.assertRaisesRegex(manager.Failure, "store"):
            self.change(stopped, "remove")
        self.assertEqual((other.read_text(), receipt.read_text()), ("keep", "keep"))

    def _foundry_with_pending_build(self):
        example = WORKROOM.parents[1] / "foundry"
        with patch.object(sys, "path", [str(example), *sys.path]):
            from test_foundry import Operator

        # Install the exported example. Only its workers are scripted.
        kit = self.root.parent / "kit"
        subprocess.run(["/usr/bin/python3", "-ISB", example / "export_kit.py", kit],
                       check=True, capture_output=True, timeout=10, cwd="/usr/bin", env={})
        self.assertFalse({"lab.py", "lifecycle.py", "gateway.py", "display_socket.py"}
                         & {path.name for path in (kit / "provider_lab").iterdir()})
        sums = "".join(f"{manager.sha256(path.read_bytes()).hexdigest()}  {path.relative_to(kit).as_posix()}\n"
                       for path in sorted(kit.rglob("*")) if path.is_file() and path.name != "SHA256SUMS")
        self.assertEqual((kit / "SHA256SUMS").read_bytes(), sums.encode())
        source = (kit / "foundry.py").read_text()
        ready, = self.request("add", source=source)["providers"]
        active, = self.change(ready, "enable")
        name, digest = active["id"], active["digest"]
        page = dict(provider=name, surface="page", selection=None)

        def view():
            return self.request("display", request=dict(page, op="view"))

        def companion(operation="status", values=None, **changes):
            body = dict(version=1, registry=str(self.root), provider=name, generation=active["generation"],
                        digest=digest, operation=operation, values=values or {}, expect=None)
            env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", LC_ALL="en_US.UTF-8", TMPDIR=str(kit))
            result = subprocess.run(["/usr/bin/python3", "-ISB", kit / "tool.py"], cwd="/usr/bin", env=env,
                                    input=manager._bytes(dict(body, **changes)), capture_output=True,
                                    check=True, timeout=15)
            self.assertEqual(result.stderr, b"")
            self.assertLessEqual(len(result.stdout), 8192)
            return json.loads(result.stdout)

        for action in (dict(id="edit", value="1 7"), dict(id="begin")):
            command = dict(page, op="command", token=view()["token"], **action)
            self.assertEqual(self.request("display", request=command), {"status": "applied"})
        with closing(manager.Host(self.path(name), cli="/unused")) as host:
            host.desktop_limits = True
            targets = list(host.targets)
            self.assertEqual(len(targets), 5)
            operator = Operator(targets)
            with host._lock(), host._worker() as worker, patch.object(host, "connect", return_value=operator):
                for _ in range(80):
                    gate = worker.step(host, [], native=True)
                    if gate["status"] == "build":
                        break
                self.assertEqual((gate["status"], gate["completed"]), ("build", 15))
                self.assertEqual(operator.started, targets[:4])
        return ready, active, kit, gate, operator, view, companion

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_local_tool_verifies_a_foundry_build_without_contacting_owners(self):
        ready, active, kit, gate, operator, view, companion = self._foundry_with_pending_build()
        name, digest, targets = active["id"], active["digest"], operator.targets
        document = self.root.parent / "build.txt"
        document.write_bytes(b"verified synthetic build")
        evidence = manager.sha256(document.read_bytes()).hexdigest()
        value = gate["ticket"] + " " + evidence
        fields = {"evidence": str(document)}
        self.assertIn("Accepted 15 of 30 jobs", companion()["message"])
        self.assertEqual(companion(generation=ready["generation"])["status"], "refused")
        self.assertEqual(companion(provider="example.workroom")["status"], "refused")
        alias = document.with_suffix(".link")
        alias.symlink_to(document)
        self.assertEqual(companion("attest", {"evidence": str(alias)})["status"], "refused")
        journal = self.path(name) / "operator.db"
        before = journal.read_bytes()
        proposed = companion("attest", fields)
        self.assertEqual(journal.read_bytes(), before)
        self.assertEqual(proposed["status"], "review")
        self.assertIs(proposed["unapplied"], True)
        self.assertNotIn("lookupOnly", proposed)
        self.assertIn(dict(label="Evidence SHA-256", value=evidence), proposed["review"])
        self.assertNotIn(gate["ticket"], json.dumps(proposed))
        pin = proposed["scopeSha256"]
        document.write_bytes(b"changed")
        self.assertEqual(companion("attest", fields, expect=pin)["status"], "refused")
        document.write_bytes(b"verified synthetic build")
        self.assertEqual(companion("attest", fields, expect="0"*64)["status"], "refused")
        # An admission timeout can be treated as a refusal only if the
        # exact request left no evidence. Exercise a separate proposal.
        previous = document.with_name("previous.txt")
        previous.write_bytes(document.read_bytes())
        prior = dict(evidence=str(previous))
        old = companion("attest", prior)["scopeSha256"]
        with patch.dict(sys.modules):
            exported = runpy.run_path(str(kit / "tool.py"))
        sdk = exported["session_desktop"]
        application = dict(version=1, registry=str(self.root), provider=name, generation=active["generation"],
                           digest=digest, operation="attest", values=prior, expect=old)

        def busy(response):
            with patch.object(sdk._ToolJournal, "notify", side_effect=response) as send:
                reply = exported["handle"](application)
            send.assert_called_once()
            return reply["status"]

        self.assertEqual(busy(sdk.Failure("busy")), "refused")
        with self.assertRaisesRegex(manager.Failure, "stale"), manager.local_tool(self.root, name, "0"*64):
            self.fail()
        with patch.object(manager._ToolJournal, "_run", side_effect=AssertionError("owner call")) as owner, \
                manager.local_tool(self.root, name, digest) as tool:
            def admitted(request, _):
                tool.notify(request, uuid.uuid4().hex + " " + evidence)
                raise sdk.Failure("busy")

            self.assertEqual(busy(admitted), "unknown")
            self.assertNotIn("unapplied", companion("attest", prior))
            with tool.db:
                previous_request, = tool.db.execute("SELECT request FROM notifications").fetchone()
                tool.db.execute("DELETE FROM notifications WHERE request=?", (previous_request,))
            self.assertNotIn("unapplied", companion("attest", prior))
            with patch.object(sdk._ToolJournal, "notify") as duplicate:
                self.assertEqual(exported["handle"](application)["status"], "unknown")
            duplicate.assert_not_called()
            self.assertIs(companion("attest", fields)["unapplied"], True)
            self.assertEqual(view()["view"]["rows"][0]["value"], "build  15/30")
            self.assertEqual(companion("attest", fields, expect=pin)["status"], "done")
            self.assertEqual(companion("attest", fields, expect=pin)["status"], "refused")
            self.assertIn(evidence, companion()["message"])
            request, = tool.db.execute("SELECT request FROM notifications WHERE digest=?",
                                        (manager.sha256(value.encode()).hexdigest(),)).fetchone()
            self.assertEqual(tool.notify(request, value), {"status": "applied"})
            self.assertEqual(view()["view"]["rows"][0]["value"], "active  15/30")
            with closing(manager.Host(self.path(name), cli="/unused")) as host:
                host.desktop_limits = True
                with host._lock(), host._worker() as worker, patch.object(host, "connect", return_value=operator):
                    self.assertEqual(worker.step(host, [], native=True)["pending"], "start-worker-c")
                    self.assertEqual(operator.started, targets)
            self.assertEqual(self.calls, ["authorize"])
            self.change(active, "disable")
            self.assertEqual(companion()["status"], "refused")
            with self.assertRaises(manager.Failure):
                tool.notify(request, value)
            owner.assert_not_called()
        with self.assertRaises(manager.Failure), manager.local_tool(self.root, name, digest):
            self.fail()
        self.assertEqual(self.calls, ["authorize", "revoke"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_foundry_recovers_only_the_original_interrupted_confirmation(self):
        _, active, kit, gate, operator, _, companion = self._foundry_with_pending_build()
        document = self.root.parent / "evidence"
        evidence = b"reviewed build fixture"
        digest = manager.sha256(evidence).hexdigest()
        fields = {"evidence": str(document)}
        calls = []

        def execute(operation, pin, commit=False, lose_lookup=False):
            # Interrupt the notification before or after a real guest
            # commit. Also simulate losing the first outcome lookup.
            with patch.dict(sys.modules):
                tool = runpy.run_path(str(kit / "tool.py"))
                worker = tool["channel"].Worker
                invoke = worker.invoke

                def interrupt(instance, host, method, event):
                    calls.append((method, event["request"]))
                    if operation == "attest":
                        if commit:
                            invoke(instance, host, method, event)
                        raise TimeoutError("lost confirmation")
                    reply = invoke(instance, host, method, event)
                    if lose_lookup:
                        raise TimeoutError("lost outcome")
                    return reply

                body = dict(version=1, registry=str(self.root), provider=active["id"],
                            generation=active["generation"], digest=active["digest"], operation=operation,
                            values=fields if operation == "attest" else {}, expect=pin)
                with patch.object(worker, "invoke", interrupt):
                    return tool["handle"](body)

        self.assertEqual(companion("recover")["status"], "refused")
        previous = None
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            host.desktop_limits = True
            for commit in (False, True):
                document.write_bytes(evidence)
                approval = companion("attest", fields)
                self.assertIs(approval["unapplied"], True)
                self.assertNotIn("lookupOnly", approval)
                pin = approval["scopeSha256"]
                if previous:
                    self.assertNotEqual(pin, previous)
                    self.assertEqual(companion("attest", fields, expect=previous)["status"], "refused")
                previous = pin
                self.assertEqual(execute("attest", pin, commit)["status"], "unknown")
                document.unlink()  # Recovery only needs the original saved evidence.
                note, = host.db.execute("SELECT * FROM notifications WHERE status='unknown'")
                guest = note["guest"]
                saved, = host.db.execute("""SELECT request FROM foundry_confirmations
                    WHERE activation=? AND ticket=? AND evidence=? AND attempt=?""",
                    (host.generation, gate["ticket"], digest, 1 + int(commit))).fetchone()
                self.assertEqual(note["request"], saved)
                self.assertEqual(calls, [("notify", guest)])
                with self.assertRaisesRegex(ValueError, "unresolved input"):
                    host.step()
                proposal = companion("recover")
                self.assertEqual(proposal["status"], "review")
                self.assertNotIn("unapplied", proposal)
                self.assertIs(proposal["lookupOnly"], True)
                self.assertIn(dict(label="Evidence SHA-256", value=digest), proposal["review"])
                for hidden in (gate["ticket"], note["request"], guest):
                    self.assertNotIn(hidden, json.dumps(proposal))
                scope = proposal["scopeSha256"]
                with host.db:
                    host.db.execute("UPDATE notifications SET guest=? WHERE request=?",
                                    (uuid.uuid4().hex, note["request"]))
                self.assertEqual(companion("recover", expect=scope)["status"], "refused")
                with host.db:
                    host.db.execute("UPDATE notifications SET guest=? WHERE request=?", (guest, note["request"]))
                    host.db.execute("UPDATE foundry_confirmations SET evidence=? WHERE request=?",
                                    ("0"*64, note["request"]))
                self.assertEqual(companion("recover")["status"], "refused")
                with host.db:
                    host.db.execute("UPDATE foundry_confirmations SET evidence=? WHERE request=?",
                                    (digest, note["request"]))
                self.assertEqual(execute("recover", scope, lose_lookup=True)["status"], "unknown")
                self.assertTrue(host.unsettled())
                self.assertEqual(calls, [("notify", guest), ("outcome", guest)])
                repeated = companion("recover")
                self.assertEqual(repeated, proposal)
                self.assertEqual(execute("recover", repeated["scopeSha256"])["status"], "done")
                self.assertEqual(calls, [("notify", guest), ("outcome", guest), ("outcome", guest)])
                calls.clear()
                self.assertFalse(host.unsettled())
                self.assertEqual(companion("recover", expect=scope)["status"], "refused")
                with patch.object(host, "connect", return_value=operator):
                    report = host.step()
                if not commit:
                    self.assertEqual(report["status"], "build")
                    self.assertNotIn("evidence", report)
                else:
                    self.assertEqual((report["pending"], report["evidence"]), ("start-worker-c", digest))
            outcomes = host.db.execute("SELECT status FROM notifications ORDER BY rowid").fetchall()
            self.assertEqual([r[0] for r in outcomes], ["refused", "applied"])
        self.assertEqual(self.calls, ["authorize"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_foundry_confirmation_stops_after_four_proven_refusals(self):
        _, active, kit, _, _, _, companion = self._foundry_with_pending_build()
        document = self.root.parent / "evidence"
        document.write_bytes(b"reviewed build fixture")
        fields = {"evidence": str(document)}
        pins = set()
        with patch.dict(sys.modules):
            tool = runpy.run_path(str(kit / "tool.py"))
            sdk = tool["session_desktop"]
            for attempt in range(1, 5):
                review = companion("attest", fields)
                self.assertIn(dict(label="Confirmation attempt", value=f"{attempt} of 4"), review["review"])
                pin = review["scopeSha256"]
                self.assertNotIn(pin, pins)
                pins.add(pin)
                body = dict(version=1, registry=str(self.root), provider=active["id"],
                            generation=active["generation"], digest=active["digest"], operation="attest",
                            values=fields, expect=pin)
                with patch.object(sdk._ToolJournal, "_worker", side_effect=TimeoutError):
                    self.assertEqual(tool["handle"](body)["status"], "unknown")
                self.assertEqual(companion("attest", fields)["status"], "refused")
                recovery = companion("recover")
                settled = companion("recover", expect=recovery["scopeSha256"])
                self.assertEqual(settled["status"], "done")
        exhausted = companion("attest", fields)
        self.assertEqual(exhausted["status"], "refused")
        self.assertIn("4 attempts", exhausted["message"])
        self.assertEqual(settled["message"], exhausted["message"])

    def test_existing_kimi_keeps_the_native_conversation_on_remote_approval(self):
        ready = self.add()
        remote, origin = self.selected(dict(self.peer, agent="kimi"))
        with self.assertRaises(manager.Failure):
            self.configure(ready, [self.local, remote, self.peer])
        with self.assertRaises(manager.Failure):
            self.configure(ready, [self.local, dict(self.peer, agent="kimi"), self.peer])
        self.assertFalse(self.calls)
        remote["selected"]["conversation_id"] = origin["conversation_id"] = "session_" + str(uuid.uuid4())
        with patch.object(manager._OwnerCLI, "_run", autospec=True,
                          side_effect=[b'{"status":"verified"}', manager._bytes(origin)]):
            active = self.configure(ready, [self.local, remote, self.peer])
        self.assertEqual(active["session"]["placements"][1], dict(agent="kimi", computer="mac", name=origin["name"]))
        remote_grant, = [g for (_, route), g in self.grants.items() if route == "mac"]
        self.assertEqual(remote_grant["slots"][0]["existing"], origin)

    def test_selected_targets_pin_verified_owner_origins_before_approval(self):
        ready = self.add()
        local, here = self.selected(self.local)
        remote, there = self.selected(dict(self.peer, folder="/peer/other"))

        def verify(owner, argv, stdin):
            self.assertIsNone(stdin)
            self.assertIsNotNone(owner._read_deadline)
            self.assertFalse(self.calls)
            # The registry must remain available during an owner lookup.
            self.assertEqual(self.request("list"), {"providers": [ready]})
            if argv[0] == "/usr/bin/ssh":
                self.assertIn("-oBatchMode=yes", argv)
                self.assertIn("-oStrictHostKeyChecking=yes", argv)
                self.assertEqual(argv[-2], remote["computer"])
                self.assertIn("--expect-machine " + remote["machine"], argv[-1])
                self.assertIn("provider origin 'codex/fixture/old $tag' --json", argv[-1])
                return manager._bytes(there)
            if argv[-2] == "caller":
                return b'{"status":"verified"}'
            self.assertEqual(argv, ["/unused", "extension", "provider", "origin", here["name"], "--json"])
            return manager._bytes(here)

        with patch.object(manager._OwnerCLI, "_run", autospec=True, side_effect=verify) as calls:
            active = self.configure(ready, [local, remote, self.peer])
            self.assertEqual(calls.call_count, 3)
        first, second = self.grants.values()
        self.assertEqual(first["slots"][0]["existing"], here)
        self.assertEqual(second["slots"][0]["existing"], there)
        self.assertNotIn("existing", second["slots"][1])
        self.assertNotIn("selected", json.dumps([first, second]))
        self.assertEqual(active["session"]["placements"], [
            dict(agent="claude", computer="", name=here["name"]),
            dict(agent="codex", computer="mac", name=there["name"]),
            dict(agent="codex", computer="mac")])
        for origin in (here, there):
            for key, value in origin.items():
                if key != "name":
                    self.assertNotIn(value, json.dumps(active))
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke", "revoke"])

    def test_stale_malformed_or_ambiguous_selection_never_authorizes(self):
        ready = self.add()
        local, origin = self.selected(self.local)
        chosen = local["selected"]
        with patch.object(manager._OwnerCLI, "_run") as query:
            for bad in (None, {}, dict(chosen, conversation_id=""), dict(chosen, name="codex/p/stale"),
                        dict(chosen, name="claude/p/unsafe\n"), dict(chosen, fingerprint="f"*64)):
                with self.assertRaisesRegex(manager.Failure, "destination"):
                    self.configure(ready, [self.peer, dict(local, selected=bad), self.peer])
            with self.assertRaises(manager.Failure):
                self.configure(ready, [self.peer, dict(self.local, existing=origin), self.peer])
            query.assert_not_called()
        replies = [TimeoutError(), b"{}", b"[]", b'{"name":"a","name":"b"}',
                   manager._bytes(dict(origin, name="claude/fixture/replacement")),
                   manager._bytes(dict(origin, fingerprint="bad"))]
        replies += [manager._bytes(dict(origin, **{k: str(uuid.uuid4())}))
                    for k in ("launch_id", "session_id", "run_id", "conversation_id", "machine_id")]
        for reply in replies:
            with patch.object(manager._OwnerCLI, "_run", side_effect=[reply]), \
                    self.assertRaisesRegex(manager.Failure, "destination"):
                self.configure(ready, [self.peer, local, self.peer])
        with patch.object(manager._OwnerCLI, "_run", return_value=manager._bytes(origin)), \
                self.assertRaisesRegex(manager.Failure, "destination"):
            self.configure(ready, [self.peer, local, local])
        self.assertEqual(self.request("list"), {"providers": [ready]})
        self.assertFalse(self.calls)

    def test_reinstall_during_selection_does_not_authorize_the_replacement(self):
        ready = self.add()
        local, origin = self.selected(self.local)

        def reinstall(argv, stdin):
            self.assertEqual(self.change(ready, "remove"), [])
            self.add()
            return manager._bytes(origin)

        with patch.object(manager._OwnerCLI, "_run", side_effect=reinstall), \
                self.assertRaisesRegex(manager.Failure, "stale"):
            self.configure(ready, [self.peer, local, self.peer])
        self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "ready")
        self.assertFalse(self.calls)

    def test_reserved_labels_and_unknown_authority_are_refused_before_import(self):
        for name in ("studio.workroom", "zerus.abc", "review.x", "p.0x", "a.x-", "a." + "a" * 41):
            with self.subTest(name=name), self.assertRaisesRegex(manager.Failure, "invalid"):
                self.add(name)
        for key, value in (("targets", 3), ("targets", "17"), ("account", "default"), ("api", "provider.session/2")):
            source = WORKROOM.read_text()
            header, body = source.split("\n", 1)
            meta = json.loads(header.removeprefix(manager.desktop.HEADER))
            meta[key] = value
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("add", source=manager.desktop.HEADER + json.dumps(meta) + "\n" + body)
        self.assertEqual(self.request("list"), {"providers": []})
        self.assertFalse(self.calls)

    def test_strict_counts_escaped_installer_and_separate_display_limit(self):
        for count in ("0", "00", "01", " 1", "1 ", "1\n", "+16", "1.6e1", "١٦", "17", [], {}, None, True, 16):
            with self.subTest(count=count), self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("add", source=SOURCE.replace('"16"', json.dumps(count)))
        for source in (SOURCE.replace('"16"', '"16","targets":"3"'),
                       SOURCE.replace('"test.large"', '["test.large"]'),
                       SOURCE.replace("import json", "# coding: latin1"),
                       SOURCE.replace("import json", "if True"), SOURCE + "\x00",
                       SOURCE.ljust(524289), SOURCE.ljust(524287) + "é"):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("add", source=source)

        def exchange(payload):
            result = subprocess.run(
                [sys.executable, "-ISB", "-c",
                 "import sys; sys.path.insert(0,sys.argv.pop(1)); from provider_lab.session_desktop import main; main()",
                 str(Path(__file__).resolve().parents[1]), self.root, "/unused"],
                input=payload, capture_output=True, timeout=14, cwd=self.root.parent, env={})
            self.assertEqual((result.returncode, result.stderr), (0, b""))
            return json.loads(result.stdout)

        display = SOURCE.replace("provider.session/1", "provider.view/1").replace(',"targets":"16"', '')
        for body in (b'{"op":"list"}'.ljust(524289), manager._bytes(dict(op="add", source=display.ljust(65537))),
                     manager._bytes(dict(op="add", source=SOURCE.ljust(524289)))):
            self.assertEqual(exchange(body), {"error": "invalid"})
        # Control bytes in a Python comment expand to six bytes on the JSON wire.
        exact = SOURCE.ljust(524288, "\x01")
        payload = manager._bytes(dict(op="add", source=exact))
        self.assertGreater(len(payload), 3_000_000)
        item, = exchange(payload)["ok"]["providers"]
        self.assertEqual(item["session"]["targets"], 16)
        self.assertEqual(item["digest"], manager.sha256(exact.encode()).hexdigest())
        self.assertEqual(self.request("list"), {"providers": [item]})
        self.assertFalse(self.calls)

    def test_extended_text_header_is_optional_exact_and_shared_with_the_operator(self):
        for value in ('1024', 'true', 'null', '"01024"', '"1024","unknown":"x"',
                      '"1024","maxTextBytes":"1024"'):
            bad = SOURCE.replace('"targets"', '"maxTextBytes":' + value + ',"targets"', 1)
            with self.assertRaises(manager.Failure):
                self.request("add", source=bad)
            with self.assertRaisesRegex(ValueError, "invalid session header"):
                manager.Host.text_bytes(bad.encode())
        self.assertEqual(manager.Host.text_bytes(SOURCE.encode()), 256)
        self.assertEqual(manager.Host.text_bytes(b"# comment\n" + SOURCE.encode()), 256)
        source = SOURCE.replace('"targets"', '"maxTextBytes":"1024","targets"', 1)
        self.assertEqual(manager.Host.text_bytes(source.encode()), 1024)
        item, = self.request("add", source=source)["providers"]
        self.assertEqual(self.request("list"), {"providers": [item]})
        self.assertFalse(self.calls)

    def test_only_a_session_manifest_can_request_the_exact_result_text_limit(self):
        for value in ('384', 'false', 'null', '"0384"', '"383"', '"385"', '[]',
                      '"384","resultTextBytes":"384"', '"384","extra":"data"'):
            source = SOURCE.replace('"targets"', '"resultTextBytes":' + value + ',"targets"', 1)
            with self.subTest(value=value), self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("add", source=source)
        display = SOURCE.replace("provider.session/1", "provider.view/1").replace(
            '"targets":"16"', '"resultTextBytes":"384"')
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.request("add", source=display)
        self.assertEqual(self.request("list"), {"providers": []})
        ready = self.add()
        self.assertNotIn("resultTextBytes", ready["session"])
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.configure(ready, self.plan, resultTextBytes="384")
        self.assertFalse(self.calls)

    def test_result_text_needs_native_review_of_the_exact_source_before_contact(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"1","resultTextBytes":"384"')
        ready, = self.request("add", source=source)["providers"]
        self.assertEqual(ready["session"], dict(targets=1, phase="ready", expires=None, resultTextBytes=384))
        self.assertEqual(ready["digest"], manager.sha256(source.encode()).hexdigest())
        fields = dict(id=ready["id"], generation=ready["generation"], digest=ready["digest"],
                      scope=dict(targets=[self.local]))
        with patch.object(manager, "_local") as local, patch.object(manager.desktop._Program, "invoke") as preview:
            # An earlier desktop's otherwise valid enable envelope cannot authorize result notes.
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("enable", **fields)
            for value in [True, 384, None, "0384", "256", ""]:
                with self.subTest(value=value), self.assertRaisesRegex(manager.Failure, "invalid"):
                    self.request("enable", **fields, resultTextBytes=value)
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.request("enable", **dict(fields, digest="f"*64), resultTextBytes="384")
            self.assertEqual(self.change(ready, "remove"), [])
            replacement, = self.request("add", source=source + "# changed")["providers"]
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.request("enable", **fields, resultTextBytes="384")
            local.assert_not_called()
            preview.assert_not_called()
        self.assertEqual(self.request("list"), {"providers": [replacement]})
        self.assertFalse(self.calls)

    def test_result_text_refuses_an_older_owner_without_sending_credentials(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"1","resultTextBytes":"384"')
        ready, = self.request("add", source=source)["providers"]
        with self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.configure(ready, [self.local], resultTextBytes="384")
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "enrolling")
        self.assertEqual(pending["session"]["resultTextBytes"], 384)
        ended, = self.change(pending, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")
        self.assertEqual(ended["session"]["resultTextBytes"], 384)
        self.assertFalse(self.grants)
        self.assertFalse(self.calls)

    def test_result_notes_keep_the_same_budget_and_cannot_downgrade_the_registered_envelope(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"1","maxTextBytes":"1024","resultTextBytes":"384"')
        ready, = self.request("add", source=source)["providers"]

        def modern(host, argv, stdin):
            if argv[-1].endswith("--describe"):
                return b'{"sessionAuthority":{"api":"session.owner/1","resultTextBytes":384}}'
            return self.cli(host, argv, stdin)

        with patch.object(manager.Host, "_run", new=modern):
            active = self.configure(ready, [self.local], resultTextBytes="384")
        self.assertTrue(active["enabled"])
        self.assertEqual(active["session"]["resultTextBytes"], 384)
        approval, = self.grants.values()
        self.assertEqual(approval["sha256"], ready["digest"])
        self.assertEqual(approval["limit"], 128)
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            port = host.connect(host.generation)
            target, = port({"op": "targets"})["targets"]
            self.assertEqual(port(dict(op="start", id="start", target=target)), {"status": "unknown"})
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed'")
            handle, = host.db.execute("SELECT handle FROM effects").fetchone()
            send = dict(op="send", id="check", session=handle, text="x"*1024, resultTextBytes=384)
            self.assertEqual(port(send), {"status": "unknown"})
            note = "private result"
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed',result=3,result_text=? WHERE op='send'", (note,))
            self.assertEqual(port(dict(op="receipt", request=send)), dict(status="confirmed", result=3, resultText=note))
            self.assertEqual(self.request("list"), {"providers": [active]})
            self.assertNotIn(note, json.dumps(active))
            budget, original = host.db.execute("SELECT budget,targets FROM installation").fetchone()
            self.assertEqual(budget, 126)
            self.assertEqual(json.loads(original)[0], "session.owner/1+result-text/1")

            def replace_envelope(envelope):
                with host.db:
                    host.db.execute("UPDATE installation SET targets=?", (envelope,))
                    host.db.execute("UPDATE control SET scope_digest=?", (manager.sha256(envelope).hexdigest(),))

            replace_envelope(manager._bytes(["session.owner/1", list(host.targets.items())]))
            damaged, = self.request("list")["providers"]
            self.assertEqual(damaged["session"]["phase"], "unavailable")
            self.assertEqual(damaged["session"]["resultTextBytes"], 384)
            with self.assertRaisesRegex(manager.Failure, "store"):
                self.change(active, "tick")
            replace_envelope(original)
        self.assertEqual(self.request("list"), {"providers": [active]})
        ended, = self.change(active, "disable")
        self.assertEqual(ended["session"]["resultTextBytes"], 384)
        self.assertEqual(self.change(ended, "remove"), [])
        self.assertEqual(self.calls, ["authorize", "revoke"])

    def test_maximum_plan_pins_every_selected_origin_and_bounds_owners(self):
        ready, = self.request("add", source=SOURCE)["providers"]
        owners = [self.local] + [dict(self.peer, machine=str(uuid.uuid4()), computer="peer" + str(n))
                                 for n in range(4)]
        valid = [owners[i % 4] for i in range(16)]
        self.assertEqual(len(manager._targets({"targets": valid}, self.machine, 16)), 16)
        for bad in (valid[:-1], valid + [self.local], valid[:-1] + [owners[-1]]):
            with self.assertRaises(manager.Failure):
                self.configure(ready, bad)
        self.assertFalse(self.calls)
        plan, replies = zip(*(self.selected(dict(self.local, account=f"review-{i}")) for i in range(16)))
        with patch.object(manager._OwnerCLI, "_run", side_effect=[manager._bytes(o) for o in replies]):
            active = self.configure(ready, list(plan))
        approval, = self.grants.values()
        self.assertEqual([s["existing"] for s in approval["slots"]], list(replies))
        self.assertEqual([s["account"] for s in approval["slots"]], [s["account"] for s in plan])
        self.assertEqual(len({s["target"] for s in approval["slots"]}), 16)
        self.assertEqual(len(active["session"]["placements"]), 16)
        self.assertEqual(self.request("list"), {"providers": [active]})
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "revoke"])

    def test_upgrade_active_legacy_registry_is_atomic_and_preserves_every_identity(self):
        active = self.configure(self.add(), self.plan)
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("BEGIN IMMEDIATE")
            db.execute("ALTER TABLE session_packages RENAME TO fresh")
            db.execute("""CREATE TABLE session_packages(
                id TEXT PRIMARY KEY, name TEXT NOT NULL, installation TEXT UNIQUE NOT NULL,
                digest TEXT NOT NULL, program BLOB NOT NULL CHECK(length(program)<=65536),
                targets INTEGER NOT NULL CHECK(targets BETWEEN 1 AND 4), owner_generation TEXT)""")
            db.execute("INSERT INTO session_packages SELECT * FROM fresh")
            db.execute("DROP TABLE fresh")
        def saved(connection):
            return [tuple(connection.execute("SELECT * FROM " + table).fetchone())
                    for table in ("session_packages", "session_reservations")]

        with manager.desktop._store(self.root, False) as db:
            before = saved(db)
            db.set_authorizer(lambda op, *_: manager.sqlite3.SQLITE_DENY
                              if op == manager.sqlite3.SQLITE_DROP_TABLE else manager.sqlite3.SQLITE_OK)
            with self.assertRaises(manager.sqlite3.DatabaseError):
                manager._records(db)
            self.assertFalse(db.in_transaction)
        # macOS system Python 3.9 cannot clear a SQLite authorizer with
        # None. Reopen as the next desktop request would after the failure.
        with manager.desktop._store(self.root, False) as db:
            self.assertEqual(saved(db), before)
            self.assertEqual(manager._records(db)[active["id"]]["digest"], active["digest"])
            self.assertEqual(saved(db), before)
            self.assertEqual(db.execute("PRAGMA user_version").fetchone()[0], 1)
            self.assertFalse(db.execute("SELECT 1 FROM sqlite_schema WHERE name='previous_session_packages'").fetchone())
        self.assertEqual(self.request("list"), {"providers": [active]})
        original, large = self.request("add", source=SOURCE.ljust(524288))["providers"]
        self.assertEqual(original, active)
        self.assertEqual(large["session"]["targets"], 16)
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke", "revoke"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_full_size_session_preview_tick_view_and_retirement(self):
        # A generated program can carry a large one-line literal immediately
        # after its manifest. This is source, never a guest callback frame.
        source = SOURCE.replace("import json", "DATA = " + repr("x" * (400 * 1024)) + "\nimport json")
        ready, = self.request("add", source=source.ljust(524288))["providers"]
        active, = self.change(ready, "enable")
        self.assertEqual(self.change_tick(active), {"idle": True})
        page = dict(provider=active["id"], surface="page", selection=None, op="view")
        self.assertEqual(self.request("display", request=page)["view"]["rows"][0]["value"], "16")
        approval, = self.grants.values()
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            targets = json.loads((host.state_dir / "checkpoint").read_bytes())
            self.assertEqual(targets, [s["target"] for s in approval["slots"]])
            self.assertEqual(targets, list(host.targets))
        ended, = self.change(active, "disable")
        self.assertEqual(self.change(ended, "remove"), [])
        self.assertEqual(self.calls, ["authorize", "revoke"])

    def test_display_channel_cannot_arm_or_drive_a_program(self):
        row = self.add()
        self.assertEqual(row["session"], dict(phase="ready", targets=3, expires=None))
        for op in ("enable", "tick", "send", "start", "remove"):
            with self.assertRaises(manager.Failure):
                self.request("display", request=dict(provider=row["id"], op=op))
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.request("enable", id=row["id"], generation=row["generation"], digest=row["digest"])
        self.assertFalse(self.calls)
        self.assertEqual(self.request("display", request=dict(op="list")), {"providers": []})

    def test_interrupt_needs_the_native_review_and_only_reaches_codex(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"2","interrupt":"1"', 1)
        for token in ('0', '1', 'true', 'null', '"0"', '"01"', '"1","interrupt":"1"'):
            with self.subTest(token=token), self.assertRaises(manager.Failure):
                self.request("add", source=source.replace('"interrupt":"1"', '"interrupt":' + token))
        ready, = self.request("add", source=source)["providers"]
        self.assertEqual(ready["session"]["interrupt"], 1)
        for grant in ({}, {"interrupt": 1}, {"interrupt": True}, {"interrupt": "01"}):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.configure(ready, [self.local, self.peer], **grant)
        with self.assertRaises(manager.Failure):
            self.configure(ready, [dict(self.local, interrupt=True), self.peer], interrupt="1")
        self.assertEqual(self.calls, [])
        def modern(host, argv, stdin):
            raw = self.cli(host, argv, stdin)
            if argv[-1].endswith("--describe"):
                data = json.loads(raw)
                data["sessionAuthority"].update(turn=1, interrupt=1)
                return manager._bytes(data)
            return raw
        with patch.object(manager.Host, "_run", modern):
            active = self.configure(ready, [self.local, self.peer], interrupt="1")
        self.assertTrue(active["enabled"])
        self.assertEqual(self.request("list"), {"providers": [active]})
        self.assertEqual(len(self.grants), 2)
        for (_, route), approval in self.grants.items():
            spec, = approval["slots"]
            if route:
                self.assertIs(spec["interrupt"], True)
            else:
                self.assertNotIn("interrupt", spec)
        previous = active["session"]["expires"]
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.request("renew", id=active["id"], generation=active["generation"], digest=active["digest"],
                         previous=str(previous), expires=str(previous + 1))
        self.assertEqual(self.request("list"), {"providers": [active]})

    def test_operation_limit_requires_a_canonical_header_and_exact_native_review(self):
        def program(token):
            return SOURCE.replace('"targets":"16"', '"targets":"1","operationLimit":' + token, 1)

        for token in ('0', 'true', 'null', '[]', '{}', '512', '""', '"0"', '"01"', '"-1"', '" 9"',
                      '"10.0"', '"１２"', '"10001"', '"1","operationLimit":"2"'):
            with self.subTest(token=token), self.assertRaises(manager.Failure):
                self.request("add", source=program(token))
        for limit in (128, 1, 10000):
            self.expected_limit = limit
            ready, = self.request("add", source=program(json.dumps(str(limit))))["providers"]
            self.assertEqual(ready["session"].get("operationLimit", 128), limit)
            self.assertEqual("operationLimit" in ready["session"], limit != 128)
            before = self.calls.copy()
            for wrong in (None, limit, "0128", "128", "10001", "2"):
                with self.assertRaisesRegex(manager.Failure, "invalid"):
                    self.configure(ready, [self.local], operationLimit=wrong)
            opts = {}
            if limit != 128:
                with self.assertRaisesRegex(manager.Failure, "invalid"):
                    self.configure(ready, [self.local])
                opts["operationLimit"] = str(limit)
            self.assertEqual(self.calls, before)
            active = self.configure(ready, [self.local], **opts)
            self.assertTrue(active["enabled"])
            self.assertEqual(self.request("list"), {"providers": [active]})
            with manager.local_tool(self.root, active["id"], active["digest"]) as tool:
                self.assertEqual(tool.control(limit=1)[0]["budget"], limit)
            ended, = self.change(active, "disable")
            self.assertEqual(self.change(ended, "remove"), [])

    def test_maximum_limit_keeps_the_original_checkpoint_encoding_and_enforces_the_last_slot(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"1","operationLimit":"10000"')
        ready, = self.request("add", source=source)["providers"]
        self.expected_limit = 10000
        active = self.configure(ready, [self.local], operationLimit="10000")
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            port = host.connect(host.generation)
            target, = port({"op": "targets"})["targets"]
            port(dict(op="start", id="s", target=target))
            handle = host.db.execute("SELECT handle FROM effects").fetchone()[0]
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed'")
                # Populate past, settled effects without dispatching thousands of messages.
                host.db.executemany("""INSERT INTO effects(id,op,body,request,target,slot,handle,state,result)
                                    VALUES(?, 'send', ?, ?, ?, 0, ?, 'confirmed', 1)""",
                                    ((str(n), b"x"*1024, str(n), target, handle) for n in range(9998)))
                host.db.execute("UPDATE installation SET budget=1")
            with manager.desktop._store(self.root, False) as db:
                row = manager._records(db)[active["id"]]
                self.assertTrue(manager._reservations(db, host, row, advance=True))
                saved = manager._progress(db, row)
                self.assertEqual(saved["spent"], 9999)
                # The previous desktop encoded the prefix in one JSON array.
                prefix = [[*r[:-1], manager.sha256(r[-1]).hexdigest()] for r in host.db.execute(
                    "SELECT seq,id,op,request,target,slot,handle,body FROM effects ORDER BY seq LIMIT 9999")]
                self.assertEqual(saved["digest"], manager.sha256(manager._bytes(prefix)).digest())
                last = dict(op="send", id="last", session=handle, text="ok")
                self.assertEqual(port(last), {"status": "unknown"})
                self.assertTrue(manager._reservations(db, host, row, advance=True))
                self.assertEqual(manager._progress(db, row)["spent"], 10000)
                self.assertTrue(manager._reservations(db, host, row))
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed',result=1 WHERE id='last'")
            self.assertEqual(port(last)["result"], 1)
            self.assertEqual(port(dict(last, id="over"))["reason"], "limit")
            self.assertEqual(self.request("list"), {"providers": [active]})
            with host.db:
                host.db.execute("UPDATE installation SET budget=1")
            damaged, = self.request("list")["providers"]
            self.assertEqual(damaged["session"]["phase"], "unavailable")

    def test_older_operator_cannot_refund_shared_capacity_or_block_disable(self):
        active = self.configure(self.add(), self.plan)
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, \
                closing(manager.sqlite3.connect(":memory:")) as saved:
            host.db.backup(saved)
            port = host.connect(host.generation)
            targets = port({"op": "targets"})["targets"]
            port(dict(op="start", id="one", target=targets[0]))
            with patch.object(manager, "_reservations", wraps=manager._reservations) as verify, \
                    patch.object(manager.Host, "pump", side_effect=RuntimeError("lost response")):
                with self.assertRaisesRegex(RuntimeError, "lost response"):
                    self.change_tick(active)
                verify.assert_called_once()
                self.assertTrue(verify.call_args.kwargs["advance"])
            self.assertEqual(self.request("list"), {"providers": [active]})
            with host.db:
                host.db.execute("UPDATE effects SET target=? WHERE id='one'", (targets[1],))
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change_tick(active)
            saved.backup(host.db)
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change_tick(active)
            # Changing owners while restoring the same count is also stale.
            port(dict(op="start", id="two", target=targets[1]))
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change_tick(active)
        self.assertEqual(self.calls, ["authorize", "authorize"])
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "closing")
        ended, = self.change(pending, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")
        self.assertEqual(self.calls.count("revoke"), 2)
        self.assertEqual(self.change(ended, "remove"), [])

    def test_pre_authorize_snapshot_still_closes_each_previously_contacted_owner(self):
        active = self.configure(self.add(), self.plan)
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, host.db:
            host.db.execute("UPDATE installation SET state='enrolling'")
            host.db.execute("UPDATE owners SET attempted=0,grant_id=NULL")
        pending, = self.request("list")["providers"]
        ended, = self.change(pending, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")
        self.assertEqual(self.routes[-2:], [("mac", "close"), ("", "close")])

    def test_restoring_active_journal_cannot_undo_partial_revoke(self):
        active = self.configure(self.add(), self.plan)
        self.failures.add(("mac", "revoke"))
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, \
                closing(manager.sqlite3.connect(":memory:")) as saved:
            host.db.backup(saved)
            with self.assertRaises(TimeoutError):
                self.change(active, "disable")
            saved.backup(host.db)
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.change_tick(active)
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "closing")
        self.failures.clear()
        ended, = self.change(pending, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")

    def test_missing_checkpoint_blocks_active_work_but_preserves_revocation(self):
        active = self.configure(self.add(), self.plan)
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("DROP TABLE session_reservations")
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.change_tick(active)
        pending, = self.request("list")["providers"]
        ended, = self.change(pending, "disable")
        self.assertEqual(self.routes[-2:], [("mac", "revoke"), ("", "revoke")])
        self.assertEqual(self.change(ended, "remove"), [])

    def test_individual_folders_stay_bound_to_slots_after_restart(self):
        private = self.root.parent / "individual"
        private.mkdir()
        info = private.stat()
        own = dict(self.local, separateFolder=True, folder=str(private),
                   inode=str(info.st_ino), device=str(info.st_dev))
        remote = dict(self.peer, separateFolder=True, folder="/peer/individual")
        # Interleave shared slots and exceptions on both computers.
        targets = [self.peer, own, remote, self.local, self.peer, self.local]
        item, = self.request("add", source=SOURCE.replace('"targets":"16"', '"targets":"6"'))["providers"]
        active = self.configure(item, targets)
        self.assertEqual(self.request("list"), {"providers": [active]})
        self.assertNotIn(str(private), json.dumps(active))
        self.assertNotIn("/peer/", json.dumps(active))
        self.assertEqual(active["session"]["placements"],
                         [dict(agent=p["agent"], computer=p["computer"]) for p in targets])
        for (_, route), approval in self.grants.items():
            slots = approval["slots"]
            intended = [p for p in targets if p["computer"] == route]
            self.assertEqual([s["folder"] for s in slots], [p["folder"] for p in intended])
            self.assertTrue(all("separateFolder" not in s for s in slots))
            if not route:
                self.assertEqual(slots[0]["expected_directory"], [info.st_dev, info.st_ino])
                self.assertEqual(slots[0]["account"], "local-claude")
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke", "revoke"])

    def test_only_the_launch_owner_receives_the_chosen_account_model(self):
        explicit = dict(self.peer, account="remote", model="A_3." * 30, separateFolder=True)
        local = dict(self.local, model="model-local")
        active = self.configure(self.add(), [explicit, local, self.peer])
        self.assertEqual(self.request("list"), {"providers": [active]})
        for (_, route), approval in self.grants.items():
            slots = approval["slots"]
            intended = explicit if route else local
            for key in ("account", "model"):
                self.assertEqual(slots[0][key], intended[key])
                self.assertNotIn(intended[key], json.dumps(active))
            if route:
                self.assertNotIn("model", slots[1])
        self.assertEqual(len(self.grants), 2)
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")

    def test_only_the_local_owner_receives_the_reviewed_server_and_model(self):
        codex = dict(self.scope, agent="codex", computer="", model="org/fixture:7b@main+Q4",
                     server=dict(name="_Lab-1.test", root="http://[::1]:11434"))
        claude = dict(self.scope, agent="claude", computer="", separateFolder=True, model="m" * 120,
                      server=dict(name="x" * 64, root="https://models.example/api".ljust(512, "a")))
        targets = [codex, self.peer, claude]
        active = self.configure(self.add(), targets)
        local, peer = self.grants.values()
        self.assertEqual(active["session"]["placements"],
                         [dict(agent=p["agent"], computer=p["computer"]) for p in targets])
        self.assertEqual(self.request("list"), {"providers": [active]})
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            port = host.connect(host.generation)
            keys = port({"op": "targets"})["targets"]
            start = dict(op="start", id="worker", target=keys[0])
            self.assertEqual(port(start), {"status": "unknown"})
            row = host.db.execute("SELECT * FROM effects").fetchone()
            origin = dict(machine_id=self.machine, launch_id=row["request"], run_id=str(uuid.uuid4()),
                          conversation_id=str(uuid.uuid4()))
            host._record(row, "confirmed", origin=manager._bytes(origin))
            member = dict(handle=port(start)["session"], label="Worker", primary=True)
            report = dict(groups=[dict(id="team", label="Team", members=[member])])
            groups, _ = manager.session_views._project_groups(host, report)
            self.assertEqual(set(groups["groups"][0]["members"][0]),
                             {"label", "primary", "machine", "launch", "run", "conversation"})
            for idx, spec, slot in ((0, codex, local["slots"][0]), (2, claude, local["slots"][1])):
                self.assertEqual(slot, dict(agent=spec["agent"], target=keys[idx], slot=0, folder=self.scope["folder"],
                                            expected_directory=[int(self.scope["device"]), int(self.scope["inode"])],
                                            model=spec["model"], server=spec["server"]))
                self.assertEqual(host.targets[keys[idx]]["slots"][0]["server"], spec["server"])
                for private in (spec["model"], spec["server"]["name"], spec["server"]["root"]):
                    self.assertNotIn(private, json.dumps([active, peer, keys, groups]))
        ended, = self.change(active, "disable")
        self.assertEqual(self.change(ended, "remove"), [])

    def test_server_requests_require_a_new_local_slot_and_a_canonical_root(self):
        server = dict(name="fixture", root="https://models.example/api")
        valid = dict(self.scope, agent="codex", computer="", model="model", server=server)
        selected, origin = self.selected(valid)
        bad = [dict(self.peer, model="model", server=server), dict(valid, account="account"), dict(valid, effort="low"),
               dict(valid, agent="kimi"), selected, dict(valid, existing=origin), dict(valid, inode="0"),
               {k: v for k, v in valid.items() if k != "model"}]
        bad.extend(dict(valid, server=value) for value in (None, "fixture", [], {}, dict(name="fixture"),
                   dict(server, key="unexpected"), dict(server, kind="openai"), dict(server, model="model")))
        bad.extend(dict(valid, server=dict(server, name=value)) for value in
                   (None, "", "-name", ".name", "a" * 65, "bad/name", "a b", "a:b", "ü"))
        bad.extend(dict(valid, server=dict(server, root=value)) for value in
                   (None, "", "ftp://models.example", "https:///api", "http://:80/api", "https://[bad", "https://a:0",
                    "https://a:65536", "https://a:", "https://a|b", "https://<host>", "https://ü", "https://a b",
                    "https://a\tb", "https://a/.",
                    "https://a/../b", "https://a/%3F", "https://a?query", "https://a#fragment", "https://u:p@a",
                    "http://a\\b", "https://a/", "https://a/v1", "https://a/api/v1", "https://a/".ljust(513, "a")))
        bad.extend(dict(valid, model=value) for value in
                   (None, "", "-flag", "/id", ".", "..", "a//b", "a/../b", "a/./b", "a/", "a b", "ü", "a" * 121))
        ready = self.add()
        for item in bad:
            with self.subTest(item=item), self.assertRaises(manager.Failure):
                self.configure(ready, [self.local, self.peer, item])
        self.assertFalse(self.calls)
        self.assertEqual(self.request("list"), {"providers": [ready]})

    def test_server_unsupported_does_not_authorize_an_account_fallback(self):
        target = dict(self.scope, agent="codex", computer="", model="fixture",
                      server=dict(name="lab", root="http://127.0.0.1:8000"))
        with patch.object(manager.Host, "_call", return_value=dict(
                sessionAuthority=dict(api="session.owner/1", observedModel=True))), \
                self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.configure(self.add(), [target, self.local, self.peer])
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "enrolling")
        self.assertEqual(self.change(pending, "disable")[0]["session"]["phase"], "ended")
        self.assertFalse(self.calls)

    def test_effort_stays_private_and_pinned_to_the_requested_new_slot(self):
        targets = [dict(self.peer, account="remote", model="test", effort="persistent"),
                   dict(self.local, model="fixture", effort="none"), self.peer]
        active = self.configure(self.add(), targets)
        for (_, route), approval in self.grants.items():
            slots = approval["slots"]
            self.assertEqual(slots[0]["effort"], "persistent" if route else "none")
            if route:
                self.assertNotIn("effort", slots[1])
        self.assertNotIn("effort", json.dumps(active))
        self.assertEqual(len(self.grants), 2)
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")

    def test_older_owner_gives_a_specific_recoverable_error(self):
        targets = [dict(self.local, model="fixture", effort="high"), self.local, self.local]
        with patch.object(manager.Host, "_call", return_value=dict(
                sessionAuthority=dict(api="session.owner/1", observedModel=True))), \
                self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.configure(self.add(), targets)
        self.assertFalse(self.grants)
        incomplete, = self.request("list")["providers"]
        self.assertEqual(incomplete["session"]["phase"], "enrolling")
        self.assertEqual(self.change(incomplete, "disable")[0]["session"]["phase"], "ended")
        self.assertFalse(self.calls)

    def test_effort_requires_a_supported_level_for_a_new_model(self):
        selected, _ = self.selected(self.local)
        for row in [self.local, dict(selected, model="test"),
                    dict(self.peer, model="example")]:
            with self.assertRaises(manager.Failure):
                manager._targets(dict(targets=[dict(row, effort="high")]), self.machine, 1)
        for level in (None, False, [], "High", "high\n", "default", "--help", "", "persistent"):
            with self.subTest(level=level), self.assertRaises(manager.Failure):
                manager._targets(dict(targets=[dict(self.local, model="test", effort=level)]), self.machine, 1)
        self.assertFalse(self.calls)

    def test_model_selection_needs_a_new_slot_and_an_exact_account(self):
        selected, _ = self.selected(self.local)
        for row in (selected, self.peer):
            with self.assertRaises(manager.Failure):
                manager._targets(dict(targets=[dict(row, model="example")]), self.machine, 1)
        for row in (self.local, dict(self.peer, account="explicit")):
            for model in (None, False, [], "a" * 121, "0123\n", "before/after", "-flag", ""):
                with self.subTest(model=model), self.assertRaises(manager.Failure):
                    manager._targets(dict(targets=[dict(row, model=model)]), self.machine, 1)
        self.assertFalse(self.calls)

    def test_separate_folder_is_explicit_and_never_relaxes_other_slots(self):
        remote = dict(self.peer, separateFolder=True, folder="/peer/individual")
        local = dict(self.local, separateFolder=True)
        selected, _ = self.selected(self.local)
        for bad in ([self.peer, remote, dict(self.peer, folder=remote["folder"])],
                    [dict(remote, separateFolder=False)], [dict(remote, separateFolder=1)],
                    [dict(local, separateFolder=None)], [dict(local, inode="0")],
                    [dict(remote, folder="/never/..")], [dict(selected, separateFolder=True)],
                    [self.peer, dict(remote, machine=str(uuid.uuid4()))]):
            with self.subTest(bad=bad), self.assertRaises(manager.Failure):
                manager._targets(dict(targets=bad), self.machine, len(bad))
        self.assertFalse(self.calls)

    def test_explicit_destinations_preserve_order_and_share_one_budget(self):
        active = self.configure(self.add(), self.plan)
        self.assertTrue(active["enabled"])
        self.assertEqual(active["session"]["placements"],
                         [dict(agent=p["agent"], computer=p["computer"]) for p in self.plan])
        self.assertEqual(self.request("list"), {"providers": [active]})
        self.assertEqual(self.request("display", request=dict(op="list")), {"providers": [active["id"]]})
        remote, local = self.grants.values()
        for secret in (remote["key"], local["key"], self.machine, self.peer["machine"], self.scope["folder"],
                       self.peer["folder"], "local-claude", "peer.account"):
            self.assertNotIn(secret, json.dumps(active))
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            port = host.connect(host.generation)
            targets = port({"op": "targets"})["targets"]
            self.assertEqual(len(set(targets)), 3)
            self.assertEqual(local["slots"], [dict(target=targets[1], slot=0, agent="claude", account="local-claude",
                             folder=self.scope["folder"], expected_directory=[int(self.scope["device"]),
                                                                             int(self.scope["inode"])])])
            self.assertEqual(remote["slots"], [
                dict(target=targets[0], slot=0, agent="claude", folder="/peer/work", account="peer.account"),
                dict(target=targets[2], slot=0, agent="codex", folder="/peer/work")])
            self.assertEqual(remote["expires"], local["expires"])
            self.assertEqual(remote["expires"], active["session"]["expires"])
            for n, target in enumerate(targets):
                self.assertEqual(port(dict(op="start", id=str(n), target=target)), {"status": "unknown"})
            self.assertEqual(port(dict(op="start", id="repeat", target=targets[0]))["reason"], "limit")
            # Simulate confirmed launches and settled sends without any CLI.
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed'")
            handles = [r[0] for r in host.db.execute("SELECT handle FROM effects ORDER BY seq")]
            for n in range(125):
                self.assertEqual(port(dict(op="send", id=str(n + 3), session=handles[n % 3], text="ok")),
                                 {"status": "unknown"})
                with host.db:
                    host.db.execute("UPDATE effects SET state='confirmed',result=1 WHERE op='send'")
            for handle in handles:
                self.assertEqual(port(dict(op="send", id="spent", session=handle, text="ok"))["reason"], "limit")
        self.assertEqual(self.request("list"), {"providers": [active]})
        stopped, = self.change(active, "disable")
        self.assertEqual(stopped["session"]["placements"], active["session"]["placements"])
        self.assertEqual(self.change(stopped, "remove"), [])

    def test_invalid_or_inconsistent_destinations_never_contact_an_owner(self):
        row = self.add()
        peer = self.peer
        wrong = [None, dict(peer, agent="other"), dict(peer, inode="123"), dict(peer, machine=self.machine),
                 dict(peer, machine=uuid.uuid4().hex), dict(peer, machine=str(uuid.UUID(int=0))),
                 dict(peer, computer="elsewhere"), dict(peer, machine=str(uuid.uuid4())),
                 dict(peer, computer="MAC", machine=str(uuid.uuid4())), dict(peer, folder="/different"),
                 dict(self.local, inode="0"), dict(self.local, machine=self.machine),
                 dict(self.local, account=None), dict(self.local, account="a" * 129), dict(peer, account="-bash")]
        wrong += [dict(peer, computer=s) for s in ("-oProxy", "guest@mac", "@mac", "m ac", "m/a", "a" * 64)]
        wrong += [dict(peer, folder=s) for s in ("", "/", "relative", "//peer", "/peer/", "/peer//work",
                 "/./peer", "/peer/../work", "/peer\n", "/peer\u200b", "/peer\u202e", "/peer ", "/" + "я"*512)]
        for plan in [None, [], self.plan[:2], self.plan * 2] + [[peer, self.local, x] for x in wrong]:
            with self.subTest(plan=plan), self.assertRaises(manager.Failure):
                self.configure(row, plan)
        self.assertEqual(self.request("list"), {"providers": [row]})
        self.assertFalse(self.calls)

    def test_lost_first_revoke_still_fences_other_owners_and_retries_only_missing(self):
        active = self.configure(self.add(), self.plan)
        self.failures.add(("mac", "revoke"))
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            port = host.connect(host.generation)
            first = port({"op": "targets"})["targets"][0]
            with self.assertRaises(TimeoutError):
                self.change(active, "disable")
            self.assertEqual(self.routes[-2:], [("mac", "revoke"), ("", "revoke")])
            self.assertEqual(port(dict(op="start", id="1", target=first))["reason"], "inactive")
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change_tick(active)
        closing_row, = self.request("list")["providers"]
        self.assertEqual(closing_row["session"]["phase"], "closing")
        self.assertEqual(closing_row["session"]["placements"], active["session"]["placements"])
        self.failures.clear()
        closed, = self.change(closing_row, "disable")
        self.assertEqual(self.routes[-1], ("mac", "revoke"))
        self.assertEqual(self.calls.count("revoke"), 3)
        self.assertEqual(closed["session"]["phase"], "ended")

    def test_partial_enrollment_closes_the_uncertain_grant_without_authorizing_again(self):
        self.failures.add(("", "authorize"))
        with self.assertRaises(TimeoutError):
            self.configure(self.add(), self.plan)
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "enrolling")
        self.assertFalse(pending["enabled"])
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.configure(pending, self.plan)
        closed, = self.change(pending, "disable")
        self.assertEqual(closed["session"]["phase"], "ended")
        self.assertEqual(self.routes, [("mac", "authorize"), ("", "authorize"), ("mac", "revoke"), ("", "close")])

    def test_remote_only_never_stats_a_peer_path(self):
        with patch.object(manager, "_folder", side_effect=AssertionError("unexpected local directory")):
            row = self.configure(self.add(), [self.peer] * 3)
            self.assertTrue(row["enabled"])
            self.assertEqual(self.routes, [("mac", "authorize")])
            self.assertEqual(self.change(row, "disable")[0]["session"]["phase"], "ended")

    def test_interrupted_removal_finishes_without_owner_credentials(self):
        active = self.configure(self.add(), self.plan)
        stopped, = self.change(active, "disable")
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            host.remove()  # Simulate interruption before the registry commits deletion.
        self.assertEqual(self.change(stopped, "remove"), [])
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke", "revoke"])

    def test_operator_rewrites_cannot_change_the_registered_approval(self):
        active = self.configure(self.add(), self.plan)

        def refused():
            unavailable, = self.request("list")["providers"]
            self.assertEqual(unavailable["session"]["phase"], "unavailable")
            self.assertNotIn("placements", unavailable["session"])
            with self.assertRaisesRegex(manager.Failure, "store"):
                self.change_tick(active)
            self.assertEqual(self.calls, ["authorize", "authorize"])

        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, \
                closing(manager.sqlite3.connect(":memory:")) as saved:
            db = host.db
            db.backup(saved)
            for change in ("UPDATE control SET scope_digest='changed'", "DELETE FROM control",
                           "UPDATE installation SET budget=127", "UPDATE installation SET program=x'00'",
                           "UPDATE owners SET alias='local' WHERE alias IS NULL", "UPDATE owners SET approval=NULL",
                           "UPDATE owners SET grant_id=NULL", "DELETE FROM owners WHERE alias IS NULL"):
                with self.subTest(change=change):
                    with db:
                        db.execute(change)
                    refused()
                    saved.backup(db)
            # A consistent rewrite of the operator's targets, approval and
            # history must still disagree with the separate registration.
            with db:
                approval = json.loads(db.execute("SELECT approval FROM owners WHERE alias='mac'").fetchone()[0])
                approval["slots"][0]["account"] = "other"
                next(iter(host.targets.values()))["slots"][0]["account"] = "other"
                targets = manager._bytes(["session.owner/1", list(host.targets.items())])
                db.execute("UPDATE owners SET approval=? WHERE alias='mac'", (manager._bytes(approval),))
                db.execute("UPDATE installation SET targets=?", (targets,))
                db.execute("UPDATE control SET scope_digest=?", (manager.sha256(targets).hexdigest(),))
            refused()
            saved.backup(db)
        self.assertEqual(self.change(active, "disable")[0]["session"]["phase"], "ended")

    def test_recover_precontact_interruption_and_retire_old_timer(self):
        row = self.add()
        original = manager.Host.prepare

        def crash(*args, **kwargs):
            original(*args, **kwargs).close()
            raise InterruptedError

        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            with patch.object(manager.Host, "prepare", side_effect=crash), self.assertRaises(InterruptedError):
                self.change(row, "enable")
            self.assertFalse(self.calls)
            active, = self.change(row, "enable")
            self.assertTrue(active["enabled"])
            stopped, = self.change(active, "disable")
            self.assertEqual(stopped["session"]["phase"], "ended")
            self.assertEqual(self.change(stopped, "remove"), [])
            self.add()
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.change(active, "tick")
        self.assertEqual(self.calls, ["authorize", "revoke"])

    def test_lost_second_journal_does_not_prevent_revocation(self):
        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            self.change(self.add("a.one"), "enable")
            self.change(self.add("b.two"), "enable")
        (self.path("b.two") / "operator.db").unlink()
        normal, lost = self.request("list")["providers"]
        self.assertTrue(normal["enabled"])
        self.assertFalse(lost["enabled"])
        self.assertEqual(lost["session"]["phase"], "unavailable")
        self.assertEqual(self.request("display", request=dict(op="list")), {"providers": ["a.one"]})
        for op in ("enable", "remove", "tick"):
            with self.assertRaisesRegex(manager.Failure, "store"):
                self.change(lost, op)
        stopped, _ = self.change(normal, "disable")
        self.assertEqual(stopped["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke"])

    def test_bad_program_cannot_run_or_block_a_different_stop(self):
        with patch.object(manager.desktop._Program, "invoke", return_value=({}, {})), \
                patch.object(manager.views, "validate"):
            self.change(self.add("a.one"), "enable")
            _, old = self.change(self.add("b.two"), "enable")
        with manager.desktop._store(self.root, False) as db, db:
            db.execute("UPDATE session_packages SET program=? WHERE id='b.two'", (b"tampered",))
        normal, lost = self.request("list")["providers"]
        self.assertEqual(lost["session"]["phase"], "unavailable")
        with self.assertRaisesRegex(manager.Failure, "store"):
            self.change_tick(old)
        stopped, _ = self.change(normal, "disable")
        self.assertEqual(stopped["session"]["phase"], "ended")
        self.assertEqual(self.calls, ["authorize", "authorize", "revoke"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_preview_requires_session_callback_before_authorizing(self):
        source = WORKROOM.read_text().replace("def native_step(", "def missing_step(")
        row, = self.request("add", source=source)["providers"]
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.change(row, "enable")
        self.assertEqual(self.calls, [])
        self.assertEqual(self.request("list"), {"providers": [row]})

    def test_only_unsupported_groups_survive_fresh_desktop_requests(self):
        active = self.configure(self.add(), self.plan)
        query = dict(op="groups", provider=active["id"])
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            empty = dict(generation=host.generation, groups=[])
        # Every management request opens a new operator and display registry.
        with patch.object(manager.session_views._Display, "invoke", side_effect=[
                manager.channel.ProtocolError("interrupted"), {"groups": []},
                manager.channel.UnsupportedMethod("unsupported groups/1")]) as invoke:
            with self.assertRaises((manager.channel.ProtocolError, manager.Failure)):
                self.request("display", request=query)
            for _ in range(2):
                self.assertEqual(self.request("display", request=query), empty)
            self.assertEqual(self.request("display", request=dict(query, notices="1")), empty)
            self.assertEqual(invoke.call_count, 3)

        # A new activation must be probed even for the same provider ID.
        ended, = self.change(active, "disable")
        self.change(ended, "remove")
        replacement = self.configure(self.add(), self.plan)
        with closing(manager.Host(self.path(replacement["id"]), cli="/unused")) as host, \
                patch.object(manager.session_views._Display, "invoke", return_value={"groups": []}) as invoke:
            self.assertNotEqual(host.generation, empty["generation"])
            self.assertEqual(self.request("display", request=query),
                             dict(generation=host.generation, groups=[]))
            invoke.assert_called_once()

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_tide_notice_without_members_through_the_desktop_envelope(self):
        source = ('# zerus-provider: {"id":"sea.tide","name":"Tide","api":"provider.session/1","targets":"2"}\n'
                  + Path(__file__).with_name("tide.py").read_text())
        ready, = self.request("add", source=source)["providers"]
        active, = self.change(ready, "enable")
        query = dict(op="groups", provider=active["id"])
        wire = json.dumps(dict(op="display", request=dict(query, notices="1")))
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host:
            empty = dict(generation=host.generation, groups=[])
            self.assertEqual(manager.dispatch(self.root, manager.desktop._object(wire), cli="/unused"),
                             dict(empty, notices=[]))
            self.assertFalse(host.state_dir.exists())
            host.state_dir.mkdir()
            state = host.state_dir / "checkpoint"
            state.write_text(json.dumps(dict(reports=[1, 2], answers=[271, 1])))
            self.assertEqual(self.request("display", request=query), empty)
            self.assertEqual(self.request("display", request=dict(query, notices="1")),
                             dict(empty, notices=["East probe is degraded"]))
            self.assertEqual(list(host.state_dir.iterdir()), [state])
            self.assertFalse(host._has("view_tickets"))
        self.assertEqual(self.calls, ["authorize"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_document_uses_the_installed_session_display_without_new_authority(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"2"').replace(
            'API = {"view": 1}', 'API = {"view": 1, "command": 1, "input.document": 1}').replace(
            '"actions": []', '"actions": [dict(id="read", label="Read", input="Text", document=dict(maxBytes=65536))]')
        source += r'''
def command(path, event):
    assert event["document"] == "\t🚀\r\n " * 8192
    assert set(event) == {"surface", "selection", "revision", "request", "id", "features", "document"}
    return {"status": "applied"}
'''
        ready, = self.request("add", source=source)["providers"]
        active, = self.change(ready, "enable")
        page = dict(provider=active["id"], surface="page", selection=None)
        token = self.request("display", request=dict(page, op="view"))["token"]
        command = dict(page, op="command", token=token, id="read")
        text = "\t🚀\r\n " * 8192
        for bad in (dict(command, value=text), dict(command, document=text + "x"),
                    dict(command, document=text, filename="note")):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.request("display", request=bad)
        wire = json.dumps(dict(op="display", request=dict(command, document=text)), ensure_ascii=False)
        self.assertEqual(manager.dispatch(self.root, manager.desktop._object(wire), cli="/unused"),
                         {"status": "applied"})
        self.assertEqual(self.request("display", request=dict(command, document=text)), {"status": "stale"})
        fresh = self.request("display", request=dict(page, op="view"))["token"]
        self.assertEqual(self.calls, ["authorize"])
        self.change(active, "disable")
        with self.assertRaisesRegex(manager.Failure, "unavailable"):
            self.request("display", request=dict(command, document=text, token=fresh))
        self.assertEqual(self.calls, ["authorize", "revoke"])

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_long_edit_uses_actual_utf8_wire_budget(self):
        source = SOURCE.replace('"targets":"16"', '"targets":"2"').replace(
            'API = {"view": 1}', 'API = {"view": 1, "input.edit": 1, "command": 1, "outcome": 1}').replace(
            '"actions": []', '"actions": [dict(id="save", label="Save", input="Memo", edit=dict(initial="", max=480))]')
        source += """
def command(path, event):
    assert event["value"] == "🚀" * 480
    path.write_text(event["request"])
    return {"status": "applied"}
def outcome(path, event):
    return {"status": "applied" if path.read_text() == event["request"] else "absent"}
"""
        ready, = self.request("add", source=source)["providers"]
        active, = self.change(ready, "enable")
        page = dict(provider=active["id"], surface="page", selection=None)
        token = self.request("display", request=dict(page, op="view"))["token"]
        command = dict(page, op="command", token=token, id="save", value="🚀" * 480)
        self.assertEqual(self.request("display", request=command), {"status": "applied"})

    @unittest.skipUnless(ISOLATED, "opt-in desktop sandbox")
    def test_tick_lease_does_not_admit_a_command_or_drop_membership(self):
        active, = self.change(self.add(), "enable")
        self.assertEqual(self.change_tick(active), {"idle": True})
        page = dict(provider=active["id"], surface="page", selection=None)
        ticket = self.request("display", request=dict(page, op="view"))["token"]
        cmd = dict(page, op="command", token=ticket, id="add", value="one")
        with closing(manager.Host(self.path(active["id"]), cli="/unused")) as host, host._lock():
            groups = self.request("display", request=dict(op="groups", provider=active["id"]))
            self.assertEqual(groups, {"status": "busy", "generation": host.generation})
            self.assertEqual(self.request("display", request=cmd), {"status": "stale"})
        self.assertEqual(self.request("display", request=cmd), {"status": "stale"})
        self.assertEqual(self.calls, ["authorize"])

    def change_tick(self, active):
        return self.request("tick", id=active["id"], generation=active["generation"])
