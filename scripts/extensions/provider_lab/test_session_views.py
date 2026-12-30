"""An ordinary-session installation owns the state displayed in the desktop."""
from hashlib import sha256
import json
import os
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import uuid

if __package__:
    from . import channel, gateway, session_host, session_update, session_views
else:
    import channel
    import gateway
    import session_host
    import session_update
    import session_views


PROGRAM = '''
import json
API = dict(view=1, command=1, outcome=1, notify=1)
def _load(path):
    return json.loads(path.read_text()) if path.exists() else {}
def native_step(path, call):
    return {"changes":len(_load(path))}
def view(path, event):
    revision = 1 + len(_load(path))
    return dict(revision=revision, title="Example", rows=[], actions=[dict(id="edit",label="Edit")])
def change(path, event):
    changes=_load(path)
    assert event["request"] not in changes
    changes[event["request"]]="applied"
    path.write_text(json.dumps(changes))
    return {"status":"applied"}
command=notify=change
def outcome(path, event):
    return {"status":_load(path).get(event["request"],"absent")}
'''


@unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
class Panels(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        machine = str(uuid.uuid4())
        self.program = self.root / "example.py"
        self.program.write_text(PROGRAM)
        def fake(args, data):
            if args[-1] == "version":
                return b"hgs"
            if args[-2] == "grant":
                return session_host._bytes(dict(owner=machine, key=json.loads(data)["key"], grant=str(uuid.uuid4())))
            if args[-2] == "revoke":
                return b'{"status":"revoked"}'
            raise AssertionError("no other effects")
        self.enterContext(patch.object(session_host.Host, "_run", side_effect=fake))
        self.digest = sha256(self.program.read_bytes()).hexdigest()
        review = dict(package="fixture.panels", project=str(uuid.uuid4()), sha256=self.digest,
                      expires=int(time.time()) + 600, limit=1, targets=[
                          dict(machine=machine, slots=[dict(agent="codex", folder="/tmp")])])
        self.host = session_host.Host.install(self.root / "app", self.program, review, cli="/opt/example/hgs")
        self.addCleanup(self.host.close)
        self.service = session_views.SessionViews([self.host])
        self.page = dict(provider="fixture.panels", surface="page", selection=None)
        self.tab = dict(self.page, surface="tab", selection="2"*32)

    def offer(self, context):
        snapshot = self.service.request(dict(context, op="view"))
        return dict(context, op="command", id="edit", token=snapshot["token"])

    def test_registry_and_selection_fences_on_one_live_checkpoint(self):
        page, tab = self.offer(self.page), self.offer(self.tab)
        self.assertEqual(self.service.request(dict(tab, selection="3"*32)), {"status": "stale"})
        self.assertEqual(self.service.request(page), {"status": "applied"})
        self.assertEqual(self.service.request(tab), {"status": "stale"})
        self.assertEqual(self.service.request(page), {"status": "stale"})
        self.assertEqual(self.host.step(), {"changes": 1})
        original = self.offer(self.page)
        self.host.revoke()
        self.assertEqual(self.service.request({"op": "list"}), {"providers": []})
        with self.assertRaises(channel.ProtocolError):
            self.service.request(original)

    def test_operator_only_input_survives_lost_reply_without_repeating(self):
        key = uuid.uuid4().hex
        for op in ("notify", "start", "send", "migrate"):
            with self.assertRaises(channel.ProtocolError):
                self.service.request(dict(self.page, op=op, request=key, value="sample"))
        offer = self.offer(self.page)
        original = channel.Worker.invoke
        def lose(*args):
            original(*args)
            raise TimeoutError
        with patch.object(channel.Worker, "invoke", lose), self.assertRaises(TimeoutError):
            self.host.notify(key, "sample")
        with self.assertRaisesRegex(ValueError, "unresolved"):
            self.host.step()
        with self.assertRaises(channel.ProtocolError):
            session_update.upgrade(self.host, self.program, self.digest)
        self.assertEqual(self.service.request(offer), {"status": "stale"})
        with self.assertRaises(ValueError):
            self.host.notify(key, "different")
        for _ in range(2):
            self.assertEqual(self.host.notify(key, "sample"), {"status": "applied"})
        self.assertEqual(self.host.step(), {"changes": 1})
        self.assertEqual(self.service.request(offer), {"status": "stale"})
        self.assertEqual(self.host.audit(), [])

    def test_command_key_cannot_supply_a_notification_outcome(self):
        offer = self.offer(self.page)
        self.assertEqual(self.service.request(offer), {"status": "applied"})
        with patch.object(channel.Worker, "invoke", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.host.notify(offer["token"], "sample")
        self.assertEqual(self.host.notify(offer["token"], "sample"), {"status": "refused"})
        self.assertEqual(self.host.step(), {"changes": 1})
        self.assertEqual(self.host.notify(uuid.uuid4().hex, "sample"), {"status": "applied"})

    def test_unsupported_method_cannot_block_other_commands(self):
        self.program.write_text(PROGRAM.replace("notify=1", "notify=0").replace("command=1", "command=0"))
        with self.host.db:
            self.host.db.execute("UPDATE installation SET program=?,digest=?",
                                 (self.program.read_bytes(), sha256(self.program.read_bytes()).hexdigest()))
        key = uuid.uuid4().hex
        for _ in range(2):
            self.assertEqual(self.host.notify(key, "sample"), {"status": "refused"})
        self.assertEqual(self.service.request(self.offer(self.page)), {"status": "refused"})
        self.assertEqual(self.host.step(), {"changes": 0})

    def test_uncommitted_and_committed_commands_recover_after_a_lost_reply(self):
        for committed in (False, True):
            req = self.offer(self.page)
            invoke = channel.Worker.invoke
            def lose(worker, owner, method, event):
                if method != "command":
                    return invoke(worker, owner, method, event)
                if committed:
                    invoke(worker, owner, method, event)
                raise TimeoutError
            with patch.object(channel.Worker, "invoke", lose), self.assertRaises(TimeoutError):
                self.service.request(req)
            with self.assertRaisesRegex(ValueError, "unresolved"):
                self.host.step()
            expected = "applied" if committed else "refused"
            outcome = dict(self.page, op="outcome", token=req["token"])
            for _ in range(2):
                self.assertEqual(self.service.request(outcome), {"status": expected})
            self.assertEqual(self.host.step(), {"changes": int(committed)})

    def test_contention_retires_only_the_unadmitted_offer(self):
        req = self.offer(self.page)
        with self.host._lock():
            self.assertEqual(self.service.request(req), {"status": "stale"})
        self.assertEqual(self.service.request(req), {"status": "stale"})
        self.assertEqual(self.host.step(), {"changes": 0})

    def test_old_command_outcomes_survive_rotation_and_audit_survives_removal(self):
        old = self.offer(self.page)
        self.assertEqual(self.service.request(old), {"status": "applied"})
        unused = self.offer(self.tab)
        self.assertEqual(self.host.notify(uuid.uuid4().hex, "local only"), {"status": "applied"})
        self.program.write_text(PROGRAM + "\n# version 2")
        before = self.host.generation
        digest = sha256(self.program.read_bytes()).hexdigest()
        self.assertEqual(session_update.upgrade(self.host, self.program, digest), "active")
        service = session_views.SessionViews([self.host])
        for context, key, status in ((self.page, old, "applied"), (self.tab, unused, "stale")):
            req = dict(context, op="outcome", token=key["token"])
            self.assertEqual(service.request(req), {"status": status})
            self.assertEqual(service.request(key), {"status": "stale"})
        self.assertEqual(session_update.rollback(self.host, self.digest), "active")
        self.host.remove()
        history = self.host.control()
        self.assertEqual([r["action"] for r in history],
                         ["install", "command", "command", "notify", "notify", "stage", "upgrade",
                          "stage", "rollback", "revoke", "remove"])
        self.assertEqual([r["outcome"] for r in history[1:5]], ["unknown", "applied"] * 2)
        self.assertEqual(self.host.control(after=4, limit=2), history[4:6])
        self.assertEqual(history[6]["parent"], before)
        self.assertEqual(history[6]["program_digest"], digest)
        self.assertEqual(history[8]["parent"], history[6]["generation"])
        self.assertEqual(history[0]["package"], "fixture.panels")
        self.assertNotIn("local only", json.dumps(history))

    def test_socket_is_the_view_contract_only(self):
        path = self.root / "display"
        with gateway.serve_at(path) as server:
            def respond():
                server.settimeout(4)
                connection, _ = server.accept()
                gateway.respond(connection, self.service)
            thread = threading.Thread(target=respond)
            thread.start()
            result = gateway.connect(path, dict(self.page, op="view"))
            thread.join(6)
            self.assertEqual(result["view"]["revision"], 1)
            self.assertEqual(sorted(result), ["token", "view"])
        self.assertFalse(path.exists())
