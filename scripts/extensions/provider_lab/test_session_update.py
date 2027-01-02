"""Compatible session updates with a disposable operator and simulated owners."""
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
from unittest.mock import patch
import uuid

if __package__:
    from . import session_update as update
    from .session_host import Host
    from .session_views import SessionViews
else:
    import session_update as update
    from session_host import Host
    from session_views import SessionViews


V1 = '''
import json
def native_step(path, call):
    record = json.loads(path.read_bytes())
    reply = call({"op": "receipt", "request": record.pop("pending")})
    record["seen"].append(reply["result"])
    path.write_text(json.dumps(record))
    return record
'''

# The frozen v1 reader cannot migrate a future schema.
V2 = V1.replace('"seen"', '"values"') + '''
API = {"migrate": 1}
def migrate(path, event):
    record = json.loads(path.read_bytes())
    fields = {1:"seen", 2:"values"}
    record[fields[event["to"]]] = record.pop(fields[event["from"]])
    path.write_text(json.dumps(record))
    return {"schema":event["to"]}
'''


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def uid():
    return str(uuid.uuid4())


class RotationHost(Host):
    """Two persistent synthetic owners. Each key replays only the exact grant."""

    def boundary(self, op):
        pass

    def _call(self, machine, args, data=None, *, plain=False):
        if args == ["version"]:
            return "version"
        if args == ["extension", "provider", "--describe"]:
            return {"sessionAuthority": {"api": "session.owner/1"}}
        if args[:2] != ["extension", "provider"] or args[2] not in ("authorize", "revoke"):
            raise AssertionError("unexpected operation")
        op = args[2]
        body = json.loads(data)
        with closing(sqlite3.connect(self.root.parent / machine)) as db, db:
            db.execute("CREATE TABLE IF NOT EXISTS grants(key PRIMARY KEY, approval, id UNIQUE, closed)")
            db.execute("CREATE UNIQUE INDEX IF NOT EXISTS live ON grants(closed) WHERE closed=0")
            if op == "authorize":
                db.execute("INSERT INTO grants VALUES(?,?,?,0) ON CONFLICT(key) DO NOTHING",
                           (body["key"], data, uid()))
                grant, = db.execute("SELECT id FROM grants WHERE key=? AND approval=? AND closed=0",
                                    (body["key"], data)).fetchone()
                reply = dict(owner=machine, grant=grant, key=body["key"])
            else:
                updated = db.execute("UPDATE grants SET closed=1 WHERE key=? AND id=?",
                                     (body["key"], body["grant"]))
                if updated.rowcount != 1:
                    raise AssertionError("unknown authority")
                reply = {"status": "revoked"}
        self.boundary(op)  # Durable at owner. Local acknowledgement has not happened yet.
        return reply


class Updates(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.root, self.cli = root / "operator", root / "unavailable"
        self.one, self.two = root / "one.py", root / "two.py"
        self.one.write_text(V1)
        self.two.write_text(V2)
        self.a, self.b = uid(), uid()
        self.grants, self.current, self.answers, self.sends = {}, {}, {}, []
        self.deadline = int(time.time()) + 600
        self.fail = None
        mock = patch.object(Host, "_call", side_effect=self.call)
        mock.start()
        self.addCleanup(mock.stop)

    def call(self, machine, args, stdin=None, *, plain=False):
        if args == ["version"]:
            return "version"
        if args == ["extension", "provider", "--describe"]:
            return {"sessionAuthority": {"api": "session.owner/1", "resultTextBytes": 384,
                                         "documentBytes": 65536}}
        if args[0] == "inspect":
            return dict(self.origin, agent="codex", cwd="/tmp", activity="idle")
        if args[:3] == ["extension", "provider", "origin"]:
            return self.origin
        data = json.loads(stdin)
        if args[:2] == ["delivery", "receipt"]:
            proof = {key.removeprefix("expected_"): value for key, value in data.items()}
            return dict(proof, name=args[2], status="unknown")
        self.assertEqual(args[:2], ["extension", "provider"])
        op = args[2]
        if op == "authorize":
            grant = self.current.get(machine, uid())
            self.current[machine] = grant
            self.assertEqual(self.grants.setdefault(grant, data), data)
            reply = dict(grant=grant, owner=machine, key=data["key"])
        elif op == "close":
            approval = self.grants[self.current.pop(machine)]
            self.assertEqual(data, {k: approval[k] for k in ("owner", "package", "project", "generation", "key")})
            reply = {"status": "revoked"}
        else:
            grant = data["grant"]
            self.assertEqual(self.grants[grant]["key"], data["key"])
            if op == "revoke":
                self.assertEqual(self.current.pop(machine, grant), grant)
                reply = {"status": "revoked"}
            else:
                self.assertEqual(self.current[machine], grant)
                if op == "start":
                    self.origin = dict(machine_id=machine, launch_id=data["request"],
                                       session_id=uid(), conversation_id=uid(), run_id=uid(), name="codex/test/j")
                    reply = dict(status="started", name=self.origin["name"], request=data["request"], owner=machine,
                                 run_id=self.origin["run_id"], session_id=self.origin["session_id"])
                elif op == "send":
                    self.sends.append(data["request"])
                    reply = dict(self.origin, request_id=data["request"],
                                 digest=sha256(data["wire"].encode()).hexdigest(),
                                 status="submitted", transport="terminal")
                elif op == "expect":
                    reply = {"ticket": uid()}
                    if "result_text_bytes" in data:
                        reply["result_text_bytes"] = data["result_text_bytes"]
                    if "document" in data:
                        reply["document_sha256"] = sha256(data["document"].encode()).hexdigest()
                    if "result_document_bytes" in data:
                        reply["result_document_bytes"] = data["result_document_bytes"]
                elif op == "action":
                    reply = {"status": "unknown"}
                else:
                    self.assertEqual(op, "receipt")
                    reply = dict(active=True, status="waiting")
                    if data["request"] in self.answers:
                        reply.update(status="confirmed", value=self.answers[data["request"]])
                        if getattr(self, "note", None):
                            reply["text"] = self.note
                        if getattr(self, "document", None):
                            reply.update(document=self.document, document_sha256=sha256(self.document.encode()).hexdigest())
        if self.fail == (machine, op):
            self.fail = None
            raise TimeoutError("lost reply")
        return reply

    def install(self, limit=4, issuer=Host):
        targets = [dict(machine=m, slots=[dict(agent="codex", folder="/tmp")]) for m in (self.a, self.b)]
        review = dict(package="fixture.demo", project=uid(), sha256=digest(self.one),
                      expires=self.deadline, limit=limit, targets=targets)
        h = issuer.install(self.root, self.one, review, cli=self.cli)
        self.addCleanup(h.close)
        return h

    def test_no_installation_if_approval_cannot_be_recorded(self):
        with patch(Host.__module__ + "._decision", side_effect=sqlite3.OperationalError):
            with self.assertRaises(sqlite3.OperationalError):
                self.install()
        self.assertFalse(self.grants)
        with closing(sqlite3.connect(self.root / "operator.db")) as db:
            for table in ("installation", "owners", "control"):
                self.assertIsNone(db.execute(f"SELECT 1 FROM {table}").fetchone())

    def test_instruction_size_is_pinned_to_the_program_and_old_receipts_survive(self):
        prefix = '# zerus-provider: {"id":"fixture.demo","name":"Reporter","api":"provider.session/1","targets":"2",'
        h = self.install(limit=7)
        old = h.connect(h.generation)
        job = dict(op="send", id="long", session="1"*32, text="ы"*512)
        for size in ('1024', 'false', '"01024"', '"256"', '"1024","maxTextBytes":"1024"'):
            self.two.write_text(prefix + '"maxTextBytes":' + size + '}\n' + V2)
            with self.assertRaisesRegex(ValueError, "invalid session header"):
                update.upgrade(h, self.two, digest(self.two))
            self.assertFalse(update.pending(h))
        invalid = dict(status="refused", reason="invalid")
        self.assertEqual(old(job), invalid)
        self.assertEqual(old(dict(op="receipt", request=job)), invalid)
        self.two.write_text(prefix + '"maxTextBytes":"1024"}\n' + V2)
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "active")
        self.assertEqual(old(job)["reason"], "inactive")
        first = self.send(h, "first")
        self.settle(h, 1)
        port = self.reopen().connect(h.generation)
        job["session"] = first["session"]
        self.assertEqual(port(dict(job, text=job["text"]+"x")), invalid)
        for marker in (" !", "/", "\x00"):
            self.assertEqual(port(dict(job, text=marker+"a"*400))["reason"], "text")
        self.assertEqual(port(job), {"status": "unknown"})
        self.fail = self.a, "send"
        h.pump()
        self.assertEqual(len(self.sends), 2)
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        self.settle(h, 0)
        current = h.connect(h.generation)
        self.assertEqual(current(dict(op="receipt", request=job)), dict(status="confirmed", result=0))
        self.assertEqual(current(job), dict(status="confirmed", result=0))
        self.assertEqual(current(dict(job, text="x"*350))["reason"], "conflict")
        self.assertEqual(current(dict(job, id="new", text="x"*257)), invalid)
        self.assertEqual(len(h.audit()), 3)
        self.assertEqual(len(self.sends), 2)

    def reopen(self):
        h = Host(self.root, cli=self.cli)
        self.addCleanup(h.close)
        return h

    def send(self, h, key, *, delivery="submitted", **kwargs):
        call = h.connect(h.generation)
        launch = dict(op="start", id="start", target=next(iter(h.targets)))
        if not h.audit():
            self.assertEqual(call(launch), {"status": "unknown"})
            h.pump()
            h.pump()
        started = call(dict(op="receipt", request=launch))
        message = dict(op="send", id=key, text="read", session=started["session"], **kwargs)
        self.assertEqual(call(message), {"status": "unknown"})
        h.pump()
        self.assertEqual(h.audit()[-1]["delivery"], delivery)
        return message

    def settle(self, h, value):
        self.answers[self.sends[-1]] = value
        h.pump()
        self.assertEqual(update.resume(h), "active")

    def test_documents_survive_compatible_rotation_while_event_cursors_do_not(self):
        prefix = ('# zerus-provider: {"id":"fixture.demo","name":"Reporter","api":"provider.session/1",'
                  '"targets":"2","documentBytes":"65536"}\n')
        self.one.write_text(prefix + V1)
        h = self.install()
        with self.assertRaisesRegex(update.ProtocolError, "fresh installation"):
            update.upgrade(h, self.two, digest(self.two))
        old = h.connect(h.generation)
        self.assertEqual(old(dict(op="snapshot"))["cursor"], 0)
        job = self.send(h, "review", document="Assignment\n" * 1000, resultDocumentBytes=65536)
        page = old(dict(op="events", after=0))
        self.assertEqual([e["kind"] for e in page["events"]], ["start", "send"])
        self.two.write_text(prefix + V2)
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        self.document = "Reply\n" * 1000
        self.settle(h, 0)
        request = dict(op="receipt", request=job)
        self.assertEqual(old(request)["reason"], "inactive")
        cursor = page["cursor"]
        for rollback in (False, True):
            if rollback:
                self.assertEqual(update.rollback(h, digest(self.one)), "active")
            port = h.connect(h.generation)
            self.assertEqual(port(request), dict(status="confirmed", result=0, resultDocument=self.document,
                                                resultDocumentSha256=sha256(self.document.encode()).hexdigest()))
            self.assertEqual(port(dict(op="events", after=cursor)), {"gap": True})
            cursor = port(dict(op="snapshot"))["cursor"]
            self.assertEqual(port(dict(op="events", after=cursor))["events"], [])
        self.assertEqual(len(self.sends), 1)

    def test_result_text_survives_matching_rotation_and_rollback_only(self):
        prefix = ('# zerus-provider: {"id":"fixture.demo","name":"Reporter","api":"provider.session/1",'
                  '"targets":"2","resultTextBytes":"384"}\n')
        self.one.write_text(prefix + V1)
        h = self.install()
        with self.assertRaises(ValueError):
            # A pre-extension reader must not open this as a numeric-only installation.
            dict(json.loads(h.db.execute("SELECT targets FROM installation").fetchone()[0]))
        with self.assertRaisesRegex(update.ProtocolError, "fresh installation"):
            update.upgrade(h, self.two, digest(self.two))
        self.assertFalse(update.pending(h))
        job = self.send(h, "review", resultTextBytes=384)
        before = h.generation
        self.two.write_text(prefix + V2)
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        self.note = "Test fails on line 21"
        self.settle(h, 3)
        self.assertNotEqual(before, h.generation)
        expected = dict(status="confirmed", result=3, resultText=self.note)
        request = dict(op="receipt", request=job)
        self.assertEqual(h.connect(h.generation)(request), expected)
        self.assertEqual(update.rollback(h, digest(self.one)), "active")
        self.assertEqual(h.connect(h.generation)(request), expected)
        self.assertEqual(len(self.sends), 1)

    @unittest.skipUnless(sys.platform == "linux", "the source migrator requires Linux Bubblewrap")
    def test_full_size_migrator_and_reverse_preserve_state_and_slots(self):
        h = self.install()
        h.state_dir.mkdir(exist_ok=True)
        (h.state_dir / "checkpoint").write_text('{"seen":[1,2]}')
        original, targets = h.generation, list(h.targets)
        self.two.write_text(V2.ljust(524289))
        with self.assertRaisesRegex(update.ProtocolError, "unapproved fixture"):
            update.upgrade(h, self.two, digest(self.two), schema=2)
        self.assertEqual(h.generation, original)
        self.assertFalse(update.pending(h))
        self.two.write_text(V2.ljust(524288))
        self.assertEqual(update.upgrade(h, self.two, digest(self.two), schema=2), "active")
        self.assertEqual(json.loads((h.state_dir / "checkpoint").read_bytes()), {"values": [1, 2]})
        self.assertEqual(list(h.targets), targets)
        self.assertEqual(update.rollback(h, digest(self.one)), "active")
        self.assertEqual(json.loads((h.state_dir / "checkpoint").read_bytes()), {"seen": [1, 2]})
        self.assertEqual(list(h.targets), targets)

    def test_pending_upgrade_and_rollback_preserve_receipts_slots_and_budget(self):
        h = self.install()
        stale = self.reopen()
        first = self.send(h, "first")
        sent = self.sends[:]
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        old = h.connect(h.generation)
        self.assertEqual(old(dict(first, id="blocked"))["reason"], "updating")
        with self.assertRaisesRegex(ValueError, "updating"):
            h.step()
        h.close()
        h = self.reopen()
        self.assertEqual(update.resume(h), "pending")
        h.pump()
        self.assertEqual(update.resume(h), "pending")
        self.settle(h, 0)
        self.assertNotEqual(stale.generation, h.generation)
        self.assertEqual(self.sends, sent)
        self.assertEqual(stale.connect(stale.generation)(first)["reason"], "inactive")
        for operation in (stale.revoke, stale.remove, stale.enroll):
            with self.assertRaisesRegex(ValueError, "stale"):
                operation()
        self.assertEqual(h.connect(h.generation)(first), dict(status="confirmed", result=0))
        self.assertEqual(h.connect(h.generation)(dict(first, text="other"))["reason"], "conflict")
        second = self.send(h, "second")
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        self.settle(h, 17)
        port = h.connect(h.generation)
        self.assertEqual(port(second), dict(status="confirmed", result=17))
        self.assertEqual(port(dict(op="start", id="dup", target=next(iter(h.targets))))["reason"], "limit")
        self.assertEqual(port(dict(first, id="last")), {"status": "unknown"})
        self.assertEqual(port(dict(op="start", id="more", target=list(h.targets)[1]))["reason"], "limit")
        self.assertEqual([r["request"] for r in h.audit()[1:3]], self.sends)
        self.assertEqual(len(set(self.sends)), 2)
        self.assertEqual(len({g["key"] for g in self.grants.values()}), 6)
        self.assertEqual(len({g["generation"] for g in self.grants.values()}), 3)
        self.assertEqual([g["limit"] for g in self.grants.values()], [4, 4, 2, 2, 1, 1])
        self.assertEqual({g["expires"] for g in self.grants.values()}, {self.deadline})
        self.assertEqual({g["per_hour"] for g in self.grants.values()}, {4})
        for machine in (self.a, self.b):
            entries = [(k, g) for k, g in self.grants.items() if g["owner"] == machine]
            self.assertNotIn("previous", entries[0][1])
            for (grant, old), (_, current) in zip(entries, entries[1:]):
                self.assertEqual(current["previous"], {"grant": grant, "key": old["key"]})
                self.assertEqual(current["slots"], old["slots"])
        with self.assertRaisesRegex(update.ProtocolError, "no rollback"):
            update.rollback(h, digest(self.one))

    def test_unknown_delivery_waits_for_authenticated_result_without_replay(self):
        h = self.install()
        self.fail = self.a, "send"
        request = self.send(h, "first", delivery=None)
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        h.pump()
        self.assertEqual(update.resume(h), "pending")
        self.assertEqual(len(self.grants), 2)
        self.settle(h, 123)
        self.assertEqual(h.connect(h.generation)(request)["result"], 123)
        self.assertEqual(h.audit()[-1]["delivery"], "unknown")
        self.assertEqual(self.sends, [h.audit()[-1]["request"]])

    @unittest.skipUnless(os.name == "posix", "requires SIGKILL and file locks")
    def test_sigkill_during_rotation_resumes_with_original_owner_keys(self):
        code = """
import os, signal, sys
sys.path.insert(0, sys.argv[1])
from test_session_update import RotationHost, update
host = RotationHost(sys.argv[2], cli=sys.argv[3])
phase = sys.argv[6]
def die(*args):
    os.kill(os.getpid(), signal.SIGKILL)
counts = {"authorize": 0, "revoke": 0}
def boundary(op):
    counts[op] += 1
    if phase == op + str(counts[op]):
        die()
host.boundary = boundary
if phase == "fence":
    update._rotate = die
if phase == "commit":
    host.enroll = die
update.upgrade(host, sys.argv[4], sys.argv[5])
"""
        for phase in ("fence", "revoke1", "revoke2", "commit", "authorize1", "authorize2"):
            with self.subTest(phase=phase):
                self.a, self.b = uid(), uid()
                self.root = self.root.with_name(phase)
                h = self.install(issuer=RotationHost)
                old = h.generation
                h.close()
                child = subprocess.run([sys.executable, "-ISB", "-c", code, Path(__file__).resolve().parent,
                                        self.root, self.cli, self.two, digest(self.two), phase],
                                       capture_output=True, timeout=15, env={})
                self.assertEqual(child.returncode, -signal.SIGKILL, child.stderr)
                with closing(RotationHost(self.root, cli=self.cli)) as h:
                    switched = phase in ("commit", "authorize1", "authorize2")
                    self.assertEqual(h._status(), "enrolling" if switched else "updating")
                    self.assertEqual(h.generation != old, switched)
                    self.assertIsNone(h.active(h.generation))
                    with self.assertRaisesRegex(ValueError, "inactive"):
                        update.cancel(h)
                    self.assertEqual(update.resume(h), "active")
                    self.assertEqual(update.resume(h), "active")
                    self.assertNotEqual(h.generation, old)
                    self.assertEqual(h.active(h.generation)["digest"], digest(self.two))
                    for row in h.db.execute("SELECT * FROM owners"):
                        with closing(sqlite3.connect(self.root.parent / row["machine"])) as db:
                            grants = db.execute("SELECT id,approval,closed FROM grants ORDER BY rowid").fetchall()
                        self.assertEqual([g[2] for g in grants], [1, 0])
                        self.assertEqual(grants[1][0], row["grant_id"])
                        self.assertEqual(json.loads(grants[1][1]), json.loads(row["approval"]))
                        self.assertEqual(json.loads(grants[1][1])["generation"], h.generation)

    def test_changed_migration_can_be_cancelled_before_closing_any_owner(self):
        h = self.install()
        request = self.send(h, "first")
        h.state_dir.mkdir(mode=0o700)
        (h.state_dir / "checkpoint").write_text("original")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        staged = next(self.root.glob("data-*"))
        (staged / "checkpoint").write_text("changed")
        with self.assertRaisesRegex(update.ProtocolError, "damaged migration"):
            self.settle(h, 1)
        self.assertEqual(h.active(h.generation)["digest"], digest(self.one))
        self.assertEqual(update.cancel(h), "active")
        self.assertFalse(update.pending(h))
        self.assertFalse(staged.exists())
        self.assertEqual((h.state_dir / "checkpoint").read_text(), "original")
        self.assertEqual(len(self.current), 2)
        self.assertEqual(len(self.grants), 2)
        self.assertEqual(h.connect(h.generation)(request)["result"], 1)
        self.send(h, "next")
        h.remove()

    def test_resume_rechecks_every_owner_pin_before_the_first_revoke(self):
        h = self.install()
        self.send(h, "first")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        previous = self.current.copy()
        # A staged checkpoint cannot override a durable owner restriction.
        with h.db:
            h.db.execute("UPDATE owners SET pinned=1 WHERE machine=?", (self.b,))
        with self.assertRaisesRegex(update.ProtocolError, "pinned"):
            self.settle(self.reopen(), 1)
        self.assertEqual(self.current, previous)
        self.assertEqual(h._status(), "active")
        self.assertEqual(update.cancel(h), "active")
        self.assertTrue(h.active(h.generation))

    def test_cancel_damaged_rollback_preserves_prior_version_and_inflight_request(self):
        h = self.install()
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "active")
        request = self.send(h, "pending")
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        with h.db:
            h.db.execute("UPDATE release_state SET candidate=?", (b"damaged",))
        self.assertEqual(update.cancel(h), "active")
        staged, cancelled = h.control()[-2:]
        self.assertEqual([staged["action"], cancelled["action"]], ["stage", "cancel"])
        self.assertEqual(staged["request"], cancelled["request"])
        self.assertEqual(staged["input_digest"], digest(self.one))
        self.assertEqual(cancelled["input_digest"], digest(self.one))
        self.assertEqual(h.active(h.generation)["digest"], digest(self.two))
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        self.settle(h, 17)
        self.assertEqual(h.connect(h.generation)(request)["result"], 17)
        self.assertEqual(len(self.sends), 1)

    def test_cancel_never_traverses_substituted_links(self):
        h = self.install()
        self.send(h, "first")
        marker = self.root.parent / "outside" / "keep"
        marker.parent.mkdir()
        marker.write_text("untouched")
        for nested in (True, False):
            self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
            staged = next(self.root.glob("data-*"))
            if nested:
                (staged / "link").symlink_to(marker.parent, target_is_directory=True)
            else:
                staged.rmdir()
                staged.symlink_to(marker.parent, target_is_directory=True)
            self.assertEqual(update.cancel(h), "active")
            self.assertEqual(marker.read_text(), "untouched")
            self.assertFalse(staged.exists() or staged.is_symlink())
        self.assertEqual(len(self.current), 2)
        self.assertEqual(len(self.sends), 1)

    def test_candidate_rechecked_before_and_after_closing_owners(self):
        h = self.install()
        self.send(h, "first")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        with h.db:
            h.db.execute("UPDATE release_state SET candidate=?", (b"wrong",))
        with self.assertRaisesRegex(update.ProtocolError, "damaged candidate"):
            self.settle(h, 3)
        self.assertEqual(len(self.current), 2)
        self.assertEqual(update.cancel(h), "active")
        self.fail = self.a, "revoke"
        with self.assertRaises(TimeoutError):
            update.upgrade(h, self.two, digest(self.two))
        with h.db:
            h.db.execute("UPDATE release_state SET candidate=?", (b"wrong",))
        with self.assertRaisesRegex(update.ProtocolError, "damaged candidate"):
            update.resume(h)
        self.assertEqual(h._status(), "updating")
        self.assertFalse(self.current)
        self.assertEqual(len(self.grants), 2)
        with self.assertRaisesRegex(ValueError, "inactive"):
            update.cancel(h)
        h.remove()

    def test_checkpoint_damaged_after_first_revoke_keeps_original_fenced(self):
        h = self.install()
        h.state_dir.mkdir(mode=0o700)
        original = h.state_dir / "checkpoint"
        original.write_text("original")
        self.fail = self.a, "revoke"
        with self.assertRaises(TimeoutError):
            update.upgrade(h, self.two, digest(self.two))
        (next(self.root.glob("data-*")) / "checkpoint").unlink()
        with self.assertRaisesRegex(update.ProtocolError, "damaged migration"):
            update.resume(h)
        self.assertEqual(h._status(), "updating")
        self.assertIsNone(h.active(h.generation))
        self.assertFalse(self.current)
        self.assertEqual(original.read_text(), "original")
        h.remove()

    def test_deadline_rechecked_before_rotation_and_inside_cutover_commit(self):
        h = self.install()
        self.send(h, "first")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        self.answers[self.sends[-1]] = 5
        h.pump()
        original = update._fingerprint

        def expire(staged):
            h._until = 0
            return original(staged)

        with patch.object(update, "_fingerprint", side_effect=expire):
            with self.assertRaisesRegex(update.ProtocolError, "expired transition"):
                update.resume(h)
        self.assertEqual(len(self.current), 2)
        # New installation for a distinct, post-revocation deadline.
        h.remove()
        self.root = self.root.with_name("commit")
        h = self.install()
        old_generation = h.generation

        def expire_at_commit(token, old, release):
            self.assertTrue(h.db.in_transaction)
            self.assertEqual(token, release["candidate_id"])
            self.assertEqual(old["generation"], old_generation)
            h._until = 0

        with patch.object(h, "_transition", side_effect=expire_at_commit, create=True):
            with self.assertRaisesRegex(update.ProtocolError, "expired transition"):
                update.upgrade(h, self.two, digest(self.two))
        self.assertEqual(h._status(), "updating")
        self.assertEqual(h.db.execute("SELECT generation FROM installation").fetchone()[0], old_generation)
        self.assertFalse(self.current)
        h.remove()

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_omitted_schema_preserves_the_active_schema(self):
        h = self.install()
        h.state_dir.mkdir(mode=0o700)
        (h.state_dir / "checkpoint").write_text(json.dumps({"seen": [11]}))
        self.assertEqual(update.upgrade(h, self.two, digest(self.two), schema=2), "active")
        # A compatible patch without any migration method can keep schema 2.
        patch_version = self.root.parent / "patch.py"
        patch_version.write_text(V2.split("API =")[0])
        self.assertEqual(update.upgrade(h, patch_version, digest(patch_version)), "active")
        self.assertEqual(h.db.execute("SELECT version FROM release_state").fetchone()[0], 2)
        self.assertEqual(json.loads((h.state_dir / "checkpoint").read_bytes()), {"values": [11]})

    def test_lost_owner_replies_are_resumed_from_saved_identity(self):
        for failure, state in (("revoke", "updating"), ("authorize", "enrolling")):
            with self.subTest(failure=failure):
                self.root = self.root.with_name(failure)
                h = self.install()
                old = h.generation
                self.fail = self.b, failure
                with self.assertRaises(TimeoutError):
                    update.upgrade(h, self.two, digest(self.two))
                self.assertEqual(h._status(), state)
                self.assertIsNone(h.active(old))
                h.close()
                h = self.reopen()
                self.assertEqual(update.resume(h), "active")
                self.assertEqual(update.resume(h), "active")
                self.assertEqual(h.active(h.generation)["digest"], digest(self.two))
                self.assertEqual(len(self.grants), 4)
                h.remove()
                self.assertFalse(self.current)
                self.grants.clear()

    def test_revoke_wins_during_pending_rotation_and_enrollment(self):
        for failure in (None, "revoke", "authorize"):
            with self.subTest(failure=failure):
                self.root = self.root.with_name(str(failure))
                h = self.install()
                if failure is None:
                    self.send(h, "pending")
                    self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
                else:
                    self.fail = self.b, failure
                    with self.assertRaises(TimeoutError):
                        update.upgrade(h, self.two, digest(self.two))
                h.remove()
                with self.assertRaisesRegex(ValueError, "inactive"):
                    update.resume(h)
                self.assertFalse(update.pending(h))
                self.assertFalse(self.current)
                for field in ("previous", "candidate"):
                    self.assertIsNone(h.db.execute("SELECT " + field + " FROM release_state").fetchone()[0])

    def test_refuse_unknown_commands_and_unapproved_versions(self):
        h = self.install()
        with self.assertRaisesRegex(update.ProtocolError, "unapproved"):
            update.upgrade(h, self.two, digest(self.one))
        for table in ("view_tickets", "notifications"):
            with h.db:
                h.db.execute(f"CREATE TABLE {table}(activation, status)")
                h.db.execute(f"INSERT INTO {table} VALUES(?,'unknown')", (h.generation,))
            with self.assertRaisesRegex(update.ProtocolError, "outstanding"):
                update.upgrade(h, self.two, digest(self.two))
            with h.db:
                h.db.execute(f"UPDATE {table} SET status='stale'")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "active")
        with self.assertRaisesRegex(update.ProtocolError, "unapproved rollback"):
            update.rollback(h, digest(self.two))

    def test_exhausted_budget_can_consume_original_result_without_grants(self):
        h = self.install(limit=2)
        request = self.send(h, "only")
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        self.settle(h, 12)
        self.assertFalse(self.current)
        self.assertEqual(len(self.grants), 2)
        self.assertEqual(h.connect(h.generation)(request)["result"], 12)
        self.assertEqual(h.connect(h.generation)(dict(request, id="extra"))["reason"], "limit")
        for row in h.db.execute("SELECT * FROM owners"):
            self.assertTrue(row["closed"])
            self.assertIsNone(row["grant_id"])
            self.assertEqual(json.loads(row["approval"])["generation"], h.generation)
        h.remove()

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_second_module_drains_reserved_start_and_send_and_fences_old_views(self):
        source = Path(__file__).with_name("tide.py").read_text()
        self.one.write_text(source)
        self.two.write_text(source + """
old_step = native_step
def native_step(path, call):
    return dict(old_step(path, call), release=2)
""")
        h = self.install()
        self.assertEqual(h.step()["reason"], "unknown")
        views = SessionViews([h])
        context = dict(provider="fixture.demo", surface="page", selection=None)
        offer = views.request(dict(context, op="view"))
        command = dict(context, op="command", id="next", token=offer["token"])
        self.assertEqual(update.upgrade(h, self.two, digest(self.two)), "pending")
        self.assertEqual(views.request({"op": "list"}), {"providers": []})
        h.pump()
        self.assertEqual(update.resume(h), "pending")
        h.pump()
        self.assertEqual(update.resume(h), "active")
        with self.assertRaisesRegex(update.ProtocolError, "stale"):
            views.request(command)
        self.assertEqual(SessionViews([h]).request(command), {"status": "stale"})
        self.assertEqual(h.step()["release"], 2)
        self.assertEqual(h.step()["reason"], "unknown")
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        self.assertEqual(self.sends, [])
        h.pump()
        self.settle(h, 271)
        self.assertEqual(h.step(), dict(status="running", completed=1, healthy=1))
        self.assertEqual(len(self.sends), 1)

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_newer_program_migrates_pending_request_both_ways(self):
        h = self.install()
        first = self.send(h, "first")
        h.state_dir.mkdir(mode=0o700)
        (h.state_dir / "checkpoint").write_text(json.dumps({"seen": [], "pending": first}))
        self.assertEqual(update.upgrade(h, self.two, digest(self.two), schema=2), "pending")
        self.settle(h, 1000)
        self.assertEqual(h.step(), {"values": [1000]})
        second = self.send(h, "second")
        (h.state_dir / "checkpoint").write_text(json.dumps({"values": [1000], "pending": second}))
        self.assertEqual(update.rollback(h, digest(self.one)), "pending")
        self.settle(h, 0)
        self.assertEqual(h.step(), {"seen": [1000, 0]})
        self.assertEqual(len(self.sends), 2)

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_failed_migration_discards_only_staged_writes(self):
        h = self.install()
        h.state_dir.mkdir(mode=0o700)
        state = h.state_dir / "checkpoint"
        state.write_text("original")
        self.two.write_text('API={"migrate":1}\ndef migrate(path,event):\n'
                            '    path.write_text("wrong")\n    return {"schema":True}\n')
        with self.assertRaisesRegex(update.ProtocolError, "migration refused"):
            update.upgrade(h, self.two, digest(self.two), schema=2)
        self.assertEqual(state.read_text(), "original")
        self.assertFalse(update.pending(h))
        self.assertEqual(h.active(h.generation)["digest"], digest(self.one))
