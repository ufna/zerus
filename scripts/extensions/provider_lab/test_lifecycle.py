"""Upgrade and rollback through real workers, with disposable synthetic state."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import lab, lifecycle
else:
    import lab
    import lifecycle


# The two releases really use different keys. Neither the old schema nor the
# meaning of an outcome is known to the supervisor. Retain the pending request.
FIXTURE = '''
import json
API = {"view": 1}

def view(path, event):
    data = json.loads(path.read_bytes())
    return {"version": VERSION, "values": data[str(VERSION)]}

def step(path, call):
    if path.exists():
        data = json.loads(path.read_bytes())
    else:
        target = call({"op":"targets"})["targets"][0]
        data = {str(VERSION): [], "pending":{"op":"start","id":"start","target":target}}
        path.write_text(json.dumps(data))

    request = data["pending"]
    reply = call({"op":"receipt", "request":request})
    if reply["status"] == "absent":
        reply = call(request)
    if reply["status"] == "confirmed":
        if request["op"] == "start":
            data["pending"] = {"op":"send","id":"read","session":reply["session"],"text":"read"}
        elif "result" in reply:
            data[str(VERSION)].append(reply["result"])
            data["pending"] = {**request, "id":"next"}
        path.write_text(json.dumps(data))
    return reply
'''

# The frozen first version contains no migrator.
MIGRATION = '''
API["migrate"] = 1

def migrate(path, event):
    assert (event["from"], event["to"]) in ((1, 2), (2, 1))
    data = json.loads(path.read_bytes())
    data[str(event["to"])] = data.pop(str(event["from"]))
    path.write_text(json.dumps(data))
    return {"schema": event["to"]}
'''


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


class LifecycleTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.v1 = self.fixture(1)
        self.v2 = self.fixture(2, FIXTURE + MIGRATION)
        self.host = None
        self.open()
        self.addCleanup(lambda: self.host.close())

    def open(self):
        if self.host:
            self.host.close()
        self.host = lab.Lab(self.root / "host.db")
        self.sdk = lifecycle.Lifecycle(self.host, self.root / "private",
                                       isolate=os.environ.get("ZERUS_LAB_BWRAP") == "1")

    def fixture(self, version, body=FIXTURE):
        path = self.root / f"version-{version}.py"
        path.write_text(f"VERSION = {version}\n" + body)
        return path

    def install(self, package="demo.sensor", program=None, hourly=20):
        path = program or self.v1
        review = lab.Review(package, digest(path), "project", (("west", "a"), ("east", "b")),
                            tuple(lab.VERSIONS), 4, hourly)
        return self.sdk.install(review, path)

    def upgrade(self, token):
        return self.sdk.upgrade(token, self.v2, digest(self.v2), 2)

    def view(self, token):
        return self.sdk.invoke(token, "view", {})

    def assert_stale(self, token):
        self.assertFalse(self.sdk.active(token))
        for action in (self.sdk.disable, self.sdk.remove, self.sdk.rollback, self.upgrade,
                       self.view, self.sdk.scope, lambda t: self.sdk.step(t, [])):
            with self.assertRaises(lifecycle.ProtocolError):
                action(token)

    def test_round_trip_migrates_latest_state_and_keeps_scope(self):
        first = self.install(hourly=2)
        scope = self.sdk.scope(first)
        self.v1.write_text("raise RuntimeError('source replaced')")
        self.sdk.step(first, [])
        sent = []
        self.sdk.step(first, sent)
        with self.sdk._lease(first) as port:
            old_sender = port.connect(first)
        next_version = self.upgrade(first)
        self.v2.write_text("raise RuntimeError('source replaced')")
        self.open()
        self.assert_stale(first)
        with self.assertRaises(lifecycle.ProtocolError):
            old_sender(sent[0])
        self.assertEqual(self.sdk.current("demo.sensor", "project"), next_version)
        self.assertEqual(self.view(next_version), {"version": 2, "values": []})
        self.assertEqual(self.sdk.scope(next_version), scope)
        self.assertTrue(self.host.result(scope, sent[0]["session"], sent[0]["id"], 77))
        effects = []
        self.assertEqual(self.sdk.step(next_version, effects)["result"], 77)
        self.assertEqual(effects, [])

        restored = self.sdk.rollback(next_version)
        self.open()
        self.assertEqual(len({first, next_version, restored}), 3)
        self.assert_stale(first)
        self.assert_stale(next_version)
        self.assertEqual(self.view(restored), {"version": 1, "values": [77]})
        with self.assertRaisesRegex(lifecycle.ProtocolError, "no rollback"):
            self.sdk.rollback(restored)
        self.assertEqual(self.sdk.step(restored, [])["reason"], "hourly")
        self.assertEqual(self.host.row("SELECT count(*) FROM grants")[0], 1)
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 2)

    def test_unknowns_stay_unknown_and_confirmed_send_not_replayed(self):
        for fault in ("reserved", "executed", "confirmed"):
            with self.subTest(fault=fault):
                first = self.install(fault + ".sensor")
                scope = self.sdk.scope(first)
                self.sdk.step(first, [])
                self.host.crash = fault
                with self.assertRaises(lab.Interrupted):
                    self.sdk.step(first, [])
                self.open()
                second = self.upgrade(first)
                effects = []
                expected = "confirmed" if fault == "confirmed" else "unknown"
                self.assertEqual(self.sdk.step(second, effects)["status"], expected)
                restored = self.sdk.rollback(second)
                self.open()
                self.assertEqual(self.sdk.step(restored, effects)["status"], expected)
                self.assertEqual(effects, [])
                self.assertEqual(self.host.row("SELECT count(*) FROM events WHERE gen=? AND "
                                               "kind='send'", scope)[0], int(fault != "reserved"))

    def test_one_install_commit_even_if_the_reply_is_lost(self):
        self.host.crash = "installing"
        with self.assertRaises(lab.Interrupted):
            self.install()
        self.open()
        self.assertIsNone(self.sdk.current("demo.sensor", "project"))
        self.assertEqual(self.host.row("SELECT count(*) FROM grants")[0], 0)
        self.host.crash = "installed"
        with self.assertRaises(lab.Interrupted):
            self.install()
        self.open()
        current = self.sdk.current("demo.sensor", "project")
        self.assertEqual(self.sdk.step(current, [])["status"], "confirmed")
        self.assertEqual(self.host.row("SELECT count(*) FROM grants")[0], 1)

    def test_supervisor_dies_on_either_side_of_publication(self):
        token = self.install()
        self.sdk.step(token, [])
        # Exit the managing process abruptly, without running context cleanup.
        script = """
import os, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
from lab import Lab
from lifecycle import Lifecycle
root = Path(sys.argv[2])
host = Lab(root / "host.db")
host._stop = lambda phase: os._exit(73) if phase == sys.argv[5] else None
sdk = Lifecycle(host, root / "private", isolate=sys.argv[6] == "True")
sdk.upgrade(sys.argv[3], root / "version-2.py", sys.argv[4], 2)
"""
        for phase in ("activating", "activated"):
            with self.subTest(phase=phase):
                process = subprocess.run(
                    [sys.executable, "-ISB", "-c", script, str(Path(__file__).resolve().parent),
                     str(self.root), token, digest(self.v2), phase, str(self.sdk.isolate)],
                    env={}, timeout=15, check=False)
                self.assertEqual(process.returncode, 73)
                self.open()
                current = self.sdk.current("demo.sensor", "project")
                self.assertEqual(current == token, phase == "activating")
                self.assertEqual(self.view(current)["version"], 1 if current == token else 2)

    def test_broken_migration_only_mutates_the_private_copy(self):
        first = self.install()
        self.sdk.step(first, [])
        with self.assertRaises(lifecycle.ProtocolError):
            self.sdk.invoke(first, "migrate", {"from": 1, "to": 2})
        for failure in ("return {'schema': True}", "return {'schema': 2, 'extra': 1}",
                        "import os\n    os._exit(17)"):
            bad = self.fixture(2, "API = {'migrate': 1}\ndef migrate(path, event):\n"
                               "    path.write_text('broken')\n    " + failure)
            with self.assertRaises((lifecycle.ProtocolError, EOFError, OSError)):
                self.sdk.upgrade(first, bad, digest(bad), 2)
            self.open()
            self.assertEqual(self.view(first), {"version": 1, "values": []})

    def test_failed_reverse_migration_keeps_latest_checkpoint(self):
        first = self.install()
        self.sdk.step(first, [])
        self.fixture(2, FIXTURE + MIGRATION.replace(
            'return {"schema": event["to"]}', 'return {"schema": 2 if event["to"] == 2 else True}'))
        second = self.upgrade(first)
        with self.assertRaisesRegex(lifecycle.ProtocolError, "migration refused"):
            self.sdk.rollback(second)
        self.open()
        self.assertEqual(self.view(second), {"version": 2, "values": []})

    def test_pin_schema_and_checkpoint_checks(self):
        first = self.install()
        self.sdk.step(first, [])
        with self.assertRaises(lifecycle.ProtocolError):
            self.sdk.upgrade(first, self.v2, digest(self.v1), 2)
        with self.assertRaises(lifecycle.ProtocolError):
            self.sdk.upgrade(first, self.v2, digest(self.v2), True)
        link = self.sdk.root / first / "outside"
        link.symlink_to(self.v1)
        with self.assertRaises(lifecycle.ProtocolError):
            self.upgrade(first)
        link.unlink()
        with link.open("wb") as file:
            file.truncate(17 * 1024 * 1024)
        with self.assertRaises(lifecycle.ProtocolError):
            self.upgrade(first)
        self.assertTrue(self.sdk.active(first))

    def test_revoke_after_migration_before_publication_wins(self):
        first = self.install()
        self.sdk.step(first, [])
        original = lifecycle.Worker.invoke
        with closing(lab.Lab(self.root / "host.db")) as other:
            def revoke(worker, port, method, event):
                result = original(worker, port, method, event)
                other.revoke(self.sdk.scope(first))
                return result

            with patch.object(lifecycle.Worker, "invoke", revoke):
                with self.assertRaises(lifecycle.ProtocolError):
                    self.upgrade(first)
        self.assertFalse(self.sdk.active(first))
        self.assertEqual(self.sdk.current("demo.sensor", "project"), first)
        self.assertEqual(self.sdk.remove(first), "removed")

    def test_disable_preempts_a_step_and_rejects_late_calls(self):
        first = self.install()

        def disable():
            with closing(lab.Lab(self.root / "host.db")) as other:
                return lifecycle.Lifecycle(other, self.sdk.root).disable(first)

        with ThreadPoolExecutor(max_workers=1) as pool:
            with self.sdk._lease(first) as port:
                send = port.connect(first)
                target = send({"op": "targets"})["targets"][0]
                self.assertEqual(pool.submit(disable).result(timeout=3), "revoked")
                with self.assertRaises(lifecycle.ProtocolError):
                    send({"op": "start", "id": "late", "target": target})
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 0)

    def test_late_disable_never_revokes_replacement(self):
        first = self.install()
        self.sdk.step(first, [])
        original = self.host.revoke

        def race(scope, **kwargs):
            self.upgrade(first)
            return original(scope, **kwargs)

        with patch.object(self.host, "revoke", race):
            with self.assertRaises(lifecycle.ProtocolError):
                self.sdk.disable(first)
        self.assertTrue(self.sdk.active(self.sdk.current("demo.sensor", "project")))

    def test_busy_checkpoint_refuses_copy_and_removal_but_not_revocation(self):
        first = self.install()
        self.sdk.step(first, [])
        with lifecycle._freeze(self.sdk.root / first):
            with self.assertRaisesRegex(lifecycle.ProtocolError, "checkpoint busy"):
                self.upgrade(first)
            with self.assertRaisesRegex(lifecycle.ProtocolError, "checkpoint busy"):
                self.sdk.remove(first)
        self.assertFalse(self.sdk.active(first))
        self.assertEqual(self.sdk.remove(first), "removed")

    def test_partition_and_removal_leave_other_provider_operational(self):
        tide = Path(__file__).with_name("tide.py")
        cedar = Path(__file__).with_name("cedar.py")
        left = self.install("sea.tide", tide)
        right = self.install("forest.cedar", cedar)
        self.sdk.step(left, [])
        self.sdk.step(right, [])
        prior_scope = self.sdk.scope(left)
        self.host.partition("west")
        self.assertEqual(self.sdk.disable(left), "pending")
        self.open()
        self.assertFalse(self.sdk.active(left))
        self.assertEqual(self.sdk.remove(left), "pending")
        with self.assertRaises(lifecycle.ProtocolError):
            self.sdk.step(left, [])
        self.host.partition("west", False)
        self.assertEqual(self.sdk.disable(left), "revoked")
        self.assertEqual(self.sdk.remove(left), "removed")
        self.assertIsNone(self.sdk.current("sea.tide", "project"))
        replacement = self.install("sea.tide", tide)
        self.assertNotEqual(prior_scope, self.sdk.scope(replacement))
        self.assert_stale(left)
        same_schema = self.sdk.upgrade(right, cedar, digest(cedar), 1)
        effects = []
        self.sdk.step(self.sdk.rollback(same_schema), effects)
        self.assertEqual(effects[0]["id"], "start-2")
        fresh = []
        self.sdk.step(replacement, fresh)
        self.assertEqual(fresh[0]["id"], "start-1")
