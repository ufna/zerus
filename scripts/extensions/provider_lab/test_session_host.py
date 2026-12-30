"""Session operator decision, fencing and liveness without real commands."""
from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import uuid

if __package__:
    from . import session_host as host
else:
    import session_host as host


class Operator(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "installation"
        self.program = Path(tmp.name) / "probe.py"
        self.program.write_text("def native_step(path, call): return {}")
        self.machine = str(uuid.uuid4())
        self.review = dict(package="fixture.demo", project=str(uuid.uuid4()),
                           sha256=sha256(self.program.read_bytes()).hexdigest(),
                           limit=6, expires=int(time.time()) + 500,
                           targets=[dict(machine=self.machine, slots=[dict(agent=a, folder="/tmp")])
                                    for a in ("codex", "claude")])
        self.cli = Path("/opt/example/hgs")
        self.calls = []
        mock = patch.object(host.Host, "_run", side_effect=self.fake)
        self.transport = mock.start()
        self.addCleanup(mock.stop)

    def fake(self, args, data):
        self.calls.append(args)
        if args[-1] == "version":
            return b"hgs"
        if args[-2] == "grant":
            return host._bytes(dict(owner=self.machine, key=json.loads(data)["key"], grant=str(uuid.uuid4())))
        if args[-2] == "revoke":
            return b'{"status":"revoked"}'
        raise AssertionError("unexpected command")

    def install(self):
        h = host.Host.install(self.root, self.program, self.review, cli=self.cli)
        self.addCleanup(h.close)
        self.port = h.connect(h.generation)
        self.targets = self.port({"op": "targets"})["targets"]
        return h

    def start(self, n):
        return self.port(dict(op="start", id=str(n), target=self.targets[n]))

    def test_order_and_conflicts_survive_restart(self):
        ids = ["f"*32, "1"*32]
        with patch.object(host.lab, "opaque", side_effect=ids):
            h = self.install()
        self.assertEqual(self.targets, ids)
        self.assertEqual(self.start(0), {"status": "unknown"})
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            self.assertEqual(list(reopened.targets), ids)
            self.assertEqual(self.start(0), {"status": "unknown"})
            self.assertEqual(len(reopened.audit()), 1)
            self.assertEqual(self.port(dict(op="start", id="0", target=ids[1]))["reason"], "conflict")
            self.assertEqual(self.port(dict(op="start", id="2", target=ids[0]))["reason"], "limit")
            self.assertEqual(self.port(dict(op="start", id="2", target="d"*32))["reason"], "target")
        self.assertEqual(h.audit(after=1), [])

    def test_lost_expect_and_lost_abandon_cannot_block_a_replacement(self):
        h = self.install()
        self.start(0)
        start = h.db.execute("SELECT * FROM effects").fetchone()
        origin = dict(name="agent", run_id="run", conversation_id="conversation", session_id="session")
        h._record(start, "confirmed", origin=host._bytes(origin))
        item = dict(op="send", id="first", session=start["handle"], text="sample")
        self.assertEqual(self.port(item), {"status": "unknown"})
        replies = [TimeoutError(), dict(status="waiting", active=True),
                   TimeoutError(), dict(status="abandoned", active=False, late=None)]
        with patch.object(h, "_provider", side_effect=replies) as owner, \
                patch.object(h, "_origin", return_value=origin), \
                patch.object(h, "_call", side_effect=[dict(origin, activity="idle"), dict(origin, run_id="other")]):
            h.pump()
            self.assertEqual(h.audit()[1]["state"], "reserved")
            h.pump()
            self.assertEqual(h.audit()[1]["state"], "declining")
            h.pump()
            self.assertEqual(h.audit()[1]["state"], "refused")
            self.assertEqual([x.args[1] for x in owner.call_args_list],
                             ["expect", "receipt", "abandon", "receipt"])
            self.assertEqual(self.port(dict(item, id="replacement")), {"status": "unknown"})

    def test_terminal_commands_refused_before_reservation(self):
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed")
        for text in ("   /x", "!echo", "a\x1b[0m", " \t", "\r", "\rhello", "\x85hello"):
            response = self.port(dict(op="send", id="input", session=row["handle"], text=text))
            self.assertEqual(response, host.lab.refused("text"))
        self.assertEqual(len(h.audit()), 1)

    def test_absent_or_malformed_result_cannot_stall_another_worker(self):
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed")
        send = dict(op="send", id="input", session=row["handle"], text="hello")
        self.assertEqual(self.port(send), {"status": "unknown"})
        h._record(h.db.execute("SELECT * FROM effects WHERE id='input'").fetchone(),
                  "confirmed", delivery="submitted")
        self.start(1)
        for proof in (dict(status="absent", active=True), {}, [], dict(status="confirmed", active=True, value=True)):
            with self.subTest(proof=proof), patch.object(h, "_provider", return_value=proof), \
                    patch.object(h, "_launch") as launch:
                h.pump()
                launch.assert_called_once()
                self.assertEqual(h.audit()[1]["problem"], "invalid_receipt")
                self.assertEqual(self.port(dict(op="receipt", request=send)), {"status": "confirmed"})
        with patch.object(h, "_provider", return_value=dict(status="confirmed", active=True, value=0)), \
                patch.object(h, "_launch"):
            h.pump()
        self.assertIsNone(h.audit()[1]["problem"])
        self.assertEqual(self.port(dict(op="receipt", request=send)), dict(status="confirmed", result=0))

    def test_fence_wins_before_admission_even_while_pumping(self):
        h = self.install()
        self.start(0)
        observed = threading.Event()
        output = []

        def revoke():
            with closing(host.Host(self.root, cli=self.cli)) as other:
                other.revoke()
                output.append(other._status())

        def concurrent(row, *args):
            thread.start()
            for _ in range(150):
                if h._status() == "closing":
                    observed.set()
                    break
                time.sleep(.01)
            self.assertTrue(observed.is_set())
            h._record(row, "unknown")

        thread = threading.Thread(target=revoke)
        with patch.object(h, "_launch", concurrent), self.assertRaisesRegex(ValueError, "inactive"):
            h.pump()
        thread.join(timeout=5)
        self.assertEqual(output, ["revoked"])
        self.assertEqual(h.audit()[0]["state"], "reserved")
        self.assertEqual(self.start(1)["reason"], "inactive")

    def test_failed_or_busy_target_cannot_starve_other_owners(self):
        for fault in (False, True):
            with self.subTest(fault=fault):
                self.root = self.root.with_name(str(fault))
                h = self.install()
                self.start(0)
                self.start(1)

                def launch(row, machine, slot):
                    if slot["agent"] == "codex":
                        if fault:
                            raise TimeoutError("offline")
                        return
                    h._record(row, "unknown")
                with patch.object(h, "_launch", launch):
                    h.pump()
                self.assertEqual([r["state"] for r in h.audit()], ["reserved", "unknown"])
                self.assertEqual(h.audit()[0]["problem"], "unavailable" if fault else None)

    def test_disconnected_revoke_fences_before_ack_and_preserves_receipts(self):
        h = self.install()
        self.start(0)
        self.transport.side_effect = TimeoutError()
        with self.assertRaises(TimeoutError):
            h.revoke()
        self.assertEqual(h._status(), "closing")
        self.assertEqual(self.start(0), {"status": "refused", "reason": "inactive"})
        self.transport.side_effect = self.fake
        h.revoke()
        h.remove()
        h.remove()
        self.assertIsNone(h.active(h.generation))
        self.assertEqual(h._status(), "removed")
        self.assertEqual(len(h.audit()), 1)

    def test_approval_and_budget_cannot_be_reset(self):
        self.review["limit"] = 1
        self.program.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "unapproved"):
            self.install()
        self.assertFalse(self.calls)
        self.review["sha256"] = sha256(b"changed").hexdigest()
        self.install()
        self.start(0)
        with self.assertRaises(FileExistsError):
            self.install()
        self.assertEqual(self.start(1)["reason"], "limit")
