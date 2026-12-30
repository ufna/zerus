"""SIGKILL at session/1 boundaries with disposable, independent SQLite owners.

The supervisor, provider channel and operator commits are real. No CLI, SSH,
account or agent is used. A fake transport records each launch and terminal
input without deduplication. A synthetic worker commits an integer separately.
"""
from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
if __package__:
    from . import channel, session_host
else:
    import channel
    import session_host


PROVIDER = """
import json, os, signal
def native_step(path, call):
    phase, request = json.loads(path.read_bytes())
    if phase == "before":
        os.kill(os.getpid(), signal.SIGKILL)
    reply = call(request)
    if phase == "after":
        os.kill(os.getpid(), signal.SIGKILL)
    return reply
"""


def uid():
    return str(uuid.uuid4())


def killed(*args):
    # No inherited environment or passing credentials through process arguments.
    result = subprocess.run([sys.executable, "-ISB", str(Path(__file__).resolve()), "--child"],
                            input=json.dumps(args).encode(), capture_output=True, env={}, timeout=10)
    if result.returncode != -signal.SIGKILL:
        raise AssertionError((result.returncode, result.stderr))


def die():
    if __name__ != "__main__" or sys.argv[1:] != ["--child"]:
        raise AssertionError("only a disposable child can die")
    os.kill(os.getpid(), signal.SIGKILL)


def append(path, op, request, evidence, phase=None):
    with closing(sqlite3.connect(path)) as db:
        with db:
            db.execute("INSERT INTO journal VALUES(?,?,?)", (op, request, evidence))
            if phase == "before":
                die()
        if phase == "after":
            die()


def records(path, op):
    with closing(sqlite3.connect(path)) as db:
        return db.execute("SELECT id,evidence FROM journal WHERE op=? ORDER BY rowid", (op,)).fetchall()


class Issuer(session_host.Host):
    """Keep the live admission and recovery paths, replacing only the owner RPC."""
    fault = None
    partition = None
    hide_delivery = False

    def _record(self, row, state, **values):
        if self.fault == ("before", state):
            die()
        super()._record(row, state, **values)
        if self.fault == ("after", state):
            die()

    def _call(self, machine, args, data=None, *, plain=False):
        path = self.root.parent / machine
        op = args[2] if args[:2] == ["extension", "provider"] else args[0]
        body = json.loads(data) if data else {}
        if op == "version":
            return "fixture"
        if op == "grant":
            return dict(owner=machine, grant=uid(), key=body["key"])

        def transport(request, evidence):
            if self.partition and self.partition[:2] == (machine, op):
                killed("transport", str(path), op, request, evidence, self.partition[2])
                raise TimeoutError("transport lost")
            append(path, op, request, evidence)

        if op == "revoke":
            transport(body["grant"], "closed")
            return {"status": "revoked"}
        if op == "codex":
            launch = args[args.index("--launch-id") + 1]
            origin = dict(machine_id=machine, name="codex/test/session", launch_id=launch,
                          session_id=uid(), run_id=uid(), conversation_id=uid())
            transport(launch, json.dumps(origin))
            return "hgs: started " + origin["name"]
        if op in ("inspect", "origin", "send"):
            origin = json.loads(records(path, "codex")[0][1])
            if op == "inspect":
                return dict(origin, cwd=str(self.root.parent), agent="codex", activity="idle")
            if op == "origin":
                return origin if args[3] == origin["name"] else dict(origin, launch_id=uid())
            digest = sha256(data).hexdigest()
            transport(body["request_id"], digest)
            return dict(origin, status="submitted", request_id=body["request_id"],
                        transport="terminal", digest=digest)
        if op in ("expect", "receipt"):
            with closing(sqlite3.connect(path)) as db, db:
                if op == "expect":
                    db.execute("INSERT OR IGNORE INTO tickets VALUES(?,?,?)",
                               (body["request"], body["input_sha256"], uid()))
                ticket, = db.execute("SELECT ticket FROM tickets WHERE id=? AND digest=?",
                                     (body["request"], body["input_sha256"])).fetchone()
            if op == "expect":
                return {"ticket": ticket}
            values = dict(records(path, "result"))
            if ticket in values:
                return dict(active=True, status="confirmed", value=values[ticket])
            return dict(active=True, status="waiting")
        if op == "delivery":
            proof = {k.removeprefix("expected_"): v for k, v in body.items()}
            key = body["message_request_id"], body["native_digest"]
            if not self.hide_delivery and key in records(path, "send"):
                return dict(proof, name=args[2], status="submitted", proof="original_receipt")
            return dict(proof, name=args[2], status="unknown")
        raise AssertionError(op)


@unittest.skipUnless(os.name == "posix", "requires SIGKILL and file locks")
class SessionFaults(unittest.TestCase):
    def install(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name).resolve()
        self.program = root / "probe.py"
        self.program.write_text(PROVIDER)
        self.west, self.east = uid(), uid()
        self.path = root / self.west
        for machine in (self.west, self.east):
            with closing(sqlite3.connect(root / machine)) as db:
                db.executescript("CREATE TABLE journal(op,id,evidence);"
                                 "CREATE TABLE tickets(id PRIMARY KEY,digest,ticket);")
        review = dict(package="fixture.faults", project=uid(), expires=int(time.time()) + 600,
                      sha256=sha256(self.program.read_bytes()).hexdigest(), limit=2,
                      targets=[dict(machine=m, slots=[dict(agent="codex", folder=str(root))])
                               for m in (self.west, self.east)])
        self.host = Issuer.install(root / "operator", self.program, review, cli=root / "absent")
        self.addCleanup(self.host.close)
        self.call = self.host.connect(self.host.generation)
        self.start = dict(op="start", id="a", target=next(iter(self.host.targets)))

    def reopen(self):
        self.host.close()
        self.host = Issuer(self.host.root, cli=self.host.cli)
        self.addCleanup(self.host.close)
        self.call = self.host.connect(self.host.generation)

    def receipt(self, effect):
        return self.call(dict(op="receipt", request=effect))

    def prepare(self, op, *, reserve=True):
        self.install()
        request = self.start
        if op == "send":
            self.assertEqual(self.call(self.start), {"status": "unknown"})
            self.host.pump()
            self.host.pump()
            request = dict(op="send", id="b", text="answer", session=self.receipt(self.start)["session"])
        if reserve:
            self.assertEqual(self.call(request), {"status": "unknown"})
        return request

    def settle(self, effect, expected):
        self.reopen()
        op = effect["op"]
        if op == "start" and expected and self.host.audit()[0]["state"] == "unknown":
            with self.assertRaisesRegex(ValueError, "wrong launch"):
                self.host.recover_start("a", "codex/test/other")
            self.host.recover_start("a", "codex/test/session")
        for _ in range(3):
            self.host.pump()
        status = self.receipt(effect)
        self.assertEqual(status["status"], "confirmed" if expected else "unknown")
        self.assertNotIn("result", status)
        self.assertEqual(self.call(effect), status)
        self.host.pump()
        events = records(self.path, "codex" if op == "start" else "send")
        self.assertEqual(len(events), expected)
        if events:
            self.assertEqual(events[0][0], self.host.audit()[-1]["request"])
        self.assertEqual(len(self.host.audit()), 1 if op == "start" else 2)

    def test_supervisor_dies_on_both_sides_of_each_commit(self):
        for op, settled in (("start", "launched"), ("send", "confirmed")):
            for state in ("unknown", settled):
                for phase in ("before", "after"):
                    with self.subTest(op=op, state=state, phase=phase):
                        effect = self.prepare(op)
                        self.host.close()
                        killed("supervisor", str(self.host.root), phase, state)
                        action = "codex" if op == "start" else "send"
                        self.assertEqual(len(records(self.path, action)), int(state == settled))
                        # Before the irreversible admission the reservation is
                        # still dispatchable. Just after it no evidence exists.
                        self.settle(effect, int((state, phase) != ("unknown", "after")))

    def test_transport_dies_before_and_after_external_commit(self):
        for op, action in (("start", "codex"), ("send", "send")):
            for phase in ("before", "after"):
                with self.subTest(op=op, phase=phase):
                    effect = self.prepare(op)
                    self.host.partition = (self.west, action, phase)
                    self.host.pump()
                    self.assertEqual(self.receipt(effect), {"status": "unknown"})
                    self.settle(effect, int(phase == "after"))

    def test_worker_dies_on_either_side_of_result_commit(self):
        for phase in ("before", "after"):
            with self.subTest(phase=phase):
                effect = self.prepare("send")
                self.host.partition = (self.west, "send", "after")
                self.host.pump()
                with closing(sqlite3.connect(self.path)) as db:
                    ticket, = db.execute("SELECT ticket FROM tickets").fetchone()
                killed("worker", str(self.path), "result", ticket, 0, phase)
                self.reopen()
                self.host.hide_delivery = True
                self.host.pump()
                self.host.pump()
                expected = dict(status="confirmed", result=0) if phase == "after" else dict(status="unknown")
                self.assertEqual(self.receipt(effect), expected)
                self.assertEqual(len(records(self.path, "send")), 1)

    def test_provider_dies_on_either_side_of_reservation(self):
        for op, action in (("start", "codex"), ("send", "send")):
            for phase in ("before", "after"):
                with self.subTest(op=op, phase=phase):
                    effect = self.prepare(op, reserve=False)
                    # Trusted fixture only. Exercise the real child protocol with
                    # no dependency on Bubblewrap or a live Zerus installation.
                    with closing(channel.Worker(self.host, self.program.parent, self.host.generation,
                                                self.program, False, state_dir=self.host.state_dir)) as worker:
                        checkpoint = self.host.state_dir / "checkpoint"
                        checkpoint.write_text(json.dumps([phase, effect]))
                        with self.assertRaises(EOFError):
                            worker.step(self.host, [], native=True)
                        self.assertEqual(worker.process.returncode, -signal.SIGKILL)
                    self.reopen()
                    expected = "absent" if phase == "before" else "unknown"
                    self.assertEqual(self.receipt(effect), {"status": expected})
                    self.assertFalse(records(self.path, action))
                    if phase == "before":
                        self.host.pump()
                        self.assertEqual(self.receipt(effect), {"status": "absent"})
                        self.assertFalse(records(self.path, action))
                    else:
                        self.settle(effect, 1)

    def test_partition_during_revoke_blocks_dispatch_until_and_after_ack(self):
        for phase in ("before", "after"):
            with self.subTest(phase=phase):
                self.prepare("start")
                self.host.partition = (self.east, "revoke", phase)
                with self.assertRaises(TimeoutError):
                    self.host.revoke()
                self.reopen()
                self.assertEqual(self.host._status(), "closing")
                self.assertEqual(len(records(self.path, "revoke")), 1)
                east = self.path.parent / self.east
                self.assertEqual(len(records(east, "revoke")), int(phase == "after"))
                for status in ("closing", "revoked"):
                    self.assertEqual(self.host._status(), status)
                    self.assertEqual(self.call(dict(self.start, id="c", target=list(self.host.targets)[1])),
                                     {"status": "refused", "reason": "inactive"})
                    with self.assertRaisesRegex(ValueError, "inactive"):
                        self.host.pump()
                    self.assertFalse(records(self.path, "codex"))
                    self.assertFalse(records(east, "codex"))
                    self.host.revoke()
                self.assertEqual(len(records(self.path, "revoke")), 1)
                self.assertEqual(len(set(records(east, "revoke"))), 1)


if __name__ == "__main__":
    if sys.argv[1:] == ["--child"]:
        role, *args = json.load(sys.stdin)
        if role == "supervisor":
            root, phase, state = args
            with closing(Issuer(root, cli=Path(root) / "absent")) as host:
                host.fault = (phase, state)
                host.pump()
        elif role in ("transport", "worker"):
            append(*args)
        raise AssertionError("missed crash point")
    unittest.main()
