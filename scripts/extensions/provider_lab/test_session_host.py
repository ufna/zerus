"""Session operator decision, fencing and liveness without real commands."""
from contextlib import closing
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
    from . import protocol, session_host as host
else:
    import protocol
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
        if args[-1] == "--describe":
            return host._bytes(dict(sessionAuthority=dict(api="session.owner/1", observedModel=True,
                                                          observedEffort=True, modelServer=True)))
        if args[-2] == "caller":
            return b'{"status":"verified"}'
        if args[-2] == "authorize":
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

    def test_expanded_scope_preserves_the_original_grant_bounds_and_order(self):
        slot = self.review["targets"][0]["slots"][0]
        targets = [dict(machine=self.machine, slots=[dict(slot, account=f"a{i}-{j}") for j in range(4)])
                   for i in range(16)]
        for bad in (targets + [targets[0]], targets[1:] + [dict(targets[0], slots=[slot] * 5)],
                    [dict(targets[0], slots=[slot] * 9)],
                    [dict(targets[0], machine=str(uuid.uuid4())) for _ in range(9)]):
            with self.subTest(count=len(bad)), self.assertRaises(ValueError):
                host.Host.prepare(self.root, self.program, dict(self.review, targets=bad), cli=self.cli)
        self.assertFalse(self.calls)
        self.assertFalse(self.root.exists())
        self.review["targets"] = targets
        self.program.write_bytes(self.program.read_bytes().ljust(524288))
        self.review["sha256"] = sha256(self.program.read_bytes()).hexdigest()
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as h:
            for capability in ({}, {"maxTargets": 15}, {"maxTargets": "16"}, {"maxTargets": True}):
                description = dict(sessionAuthority=dict(api="session.owner/1", **capability))
                with patch.object(h, "_run", side_effect=[b"hgs", host._bytes(description)]), \
                        self.assertRaisesRegex(ValueError, "unsupported owner target count"):
                    h.enroll()
                self.assertEqual(h.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
            self.transport.side_effect = lambda args, data: (
                b'{"sessionAuthority":{"api":"session.owner/1","maxTargets":16}}'
                if args[-1] == "--describe" else self.fake(args, data))
            h.enroll()
            keys = h.connect(h.generation)({"op": "targets"})["targets"]
            grant = json.loads(h.db.execute("SELECT approval FROM owners").fetchone()[0])
            self.assertEqual(len(keys), 16)
            self.assertEqual([(s["target"], s["slot"], s["account"]) for s in grant["slots"]],
                             [(key, j, f"a{i}-{j}") for i, key in enumerate(keys) for j in range(4)])
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            self.assertEqual(list(reopened.targets), keys)
            self.assertEqual(reopened.db.execute("SELECT program FROM installation").fetchone()[0],
                             self.program.read_bytes())

    def test_oversize_or_unapproved_session_code_never_enrolls(self):
        for code, approved in ((b"x" * 524289, b"x" * 524289), (b"x" * 524288, b"y" * 524288)):
            self.program.write_bytes(code)
            self.review["sha256"] = sha256(approved).hexdigest()
            with self.assertRaisesRegex(ValueError, "unapproved program"):
                self.install()
        self.assertFalse(self.root.exists())
        self.assertFalse(self.calls)

    def start(self, n):
        return self.port(dict(op="start", id=str(n), target=self.targets[n]))

    def existing(self):
        origin = dict(machine_id=self.machine, launch_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()),
                      run_id=str(uuid.uuid4()), conversation_id=str(uuid.uuid4()),
                      name="codex/demo/chosen", fingerprint="a"*64)
        self.review["targets"][0]["slots"][0]["existing"] = origin

        def transport(args, data):
            if args[-1] == "--describe":
                return b'{"sessionAuthority":{"api":"session.owner/1","existingSession":true}}'
            return self.fake(args, data)

        self.transport.side_effect = transport
        return origin

    def test_existing_slots_require_distinct_complete_established_origins(self):
        origin = self.existing()
        slot = self.review["targets"][0]["slots"][0]
        for invalid in [None, {}, dict(origin, extra=True), dict(origin, fingerprint="A"*64),
                        dict(origin, name="claude/demo/chosen"), dict(origin, name="codex/"),
                        dict(origin, name="codex/demo/unsafe\n"), dict(origin, machine_id=str(uuid.uuid4())),
                        dict(origin, session_id=uuid.uuid4().hex), dict(origin, launch_id=str(uuid.UUID(int=0))),
                        dict(origin, conversation_id=""), dict(origin, run_id=123)]:
            slot["existing"] = invalid
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "invalid existing session"):
                self.install()
        slot["existing"] = origin
        for key in ("launch_id", "session_id"):
            self.review["targets"][1]["slots"] = [dict(slot, existing=dict(origin, **{key: str(uuid.uuid4())}))]
            with self.assertRaisesRegex(ValueError, "invalid existing session"):
                self.install()
        self.assertFalse(self.calls)
        self.assertFalse(self.root.exists())

    def test_an_older_owner_never_gets_an_attachment_approval(self):
        self.existing()
        for n, support in enumerate(({}, {"existingSession": 1}, {"existingSession": False})):
            self.root = self.root.with_name(str(n))
            description = dict(sessionAuthority=dict(api="session.owner/1", firstMessage=True, **support))
            self.transport.side_effect = [b"hgs", host._bytes(description)]
            with self.assertRaisesRegex(ValueError, "unsupported existing session"):
                self.install()
            with closing(host.Host(self.root, cli=self.cli)) as pending:
                self.assertEqual(pending.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
                pending.remove()

    def test_kimi_is_existing_only_and_requires_owner_support(self):
        slot = self.review["targets"][0]["slots"][0]
        slot["agent"] = "kimi"
        with self.assertRaisesRegex(ValueError, "invalid launch slot"):
            self.install()
        origin = self.existing()
        origin["name"] = "kimi/demo/chosen"
        for bad in (str(uuid.uuid4()), "session_" + str(uuid.UUID(int=0)), "session_" + uuid.uuid4().hex,
                    "session_A1111111-2222-4333-8444-555555555555", "", None):
            origin["conversation_id"] = bad
            with self.assertRaisesRegex(ValueError, "invalid existing session"):
                self.install()
        self.assertFalse(self.calls)
        origin["conversation_id"] = "session_" + str(uuid.uuid4())
        self.assertFalse(host._native_origin(dict(origin, conversation_id=""), "kimi", first=True))
        for n, support in enumerate(({}, {"existingAgents": "kimi"}, {"existingAgents": ["codex", "claude"]})):
            self.root = self.root.with_name(str(n))
            description = dict(sessionAuthority=dict(api="session.owner/1", existingSession=True, **support))
            self.transport.side_effect = [b"hgs", host._bytes(description)]
            with self.assertRaisesRegex(ValueError, "unsupported existing session"):
                self.install()
            with closing(host.Host(self.root, cli=self.cli)) as pending:
                self.assertEqual(pending.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
                pending.remove()

    def test_owner_program_pin_survives_lost_enrollment_and_prevents_rotation_before_revoke(self):
        self.existing()
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as pending:
            with patch.object(pending, "_provider", side_effect=TimeoutError) as first, self.assertRaises(TimeoutError):
                pending.enroll()
            request = first.call_args.args[2]
        grant = dict(owner=self.machine, key=request["key"], grant=str(uuid.uuid4()), pinned=True)
        with closing(host.Host(self.root, cli=self.cli)) as pending:
            with patch.object(pending, "_provider", return_value=dict(grant, pinned=1)), \
                    self.assertRaisesRegex(ValueError, "wrong owner"):
                pending.enroll()
            with patch.object(pending, "_provider", return_value=grant) as recovered:
                pending.enroll()
                recovered.assert_called_once_with(self.machine, "authorize", request)
        self.program.write_text(self.program.read_text() + "\n# compatible")
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            with patch.object(reopened, "_provider", side_effect=AssertionError("premature revoke")):
                self.assertTrue(reopened.program_pinned())
                with self.assertRaisesRegex(host.session_update.ProtocolError, "pinned"):
                    host.session_update.upgrade(reopened, self.program, host._hash(self.program.read_bytes()))
                with self.assertRaisesRegex(host.session_update.ProtocolError, "pinned"):
                    host.session_update.rollback(reopened, self.review["sha256"])
                self.assertEqual(reopened.active(request["generation"]), dict(digest=self.review["sha256"]))
                self.assertFalse(host.session_update.pending(reopened))
                self.assertEqual([row["action"] for row in reopened.control()], ["install"])
            reopened.remove()
            self.assertEqual(reopened._status(), "removed")

    def test_preexisting_owners_reopen_without_a_pin(self):
        h = self.install()
        grant = h._owner(self.machine)
        with h.db:
            h.db.execute("ALTER TABLE owners DROP COLUMN pinned")
            h.db.execute("ALTER TABLE effects DROP COLUMN result_text")
        h.close()
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            self.assertEqual(reopened._owner(self.machine), grant)
            self.assertFalse(reopened.program_pinned())
            self.assertEqual(list(reopened.db.execute("SELECT result_text FROM effects")), [])
            self.program.write_text(self.program.read_text() + "\n# ordinary")
            self.assertEqual(host.session_update.upgrade(reopened, self.program, host._hash(self.program.read_bytes())),
                             "active")

    def test_result_notes_require_a_fresh_approved_program_and_exact_size(self):
        h = self.install()
        header = b'# zerus-provider: {"id":"fixture.demo","name":"Fixture","api":"provider.session/1",' \
                 b'"targets":"2","resultTextBytes":"384"}\n'
        self.assertEqual(h.message_limits(header), (256, 384))
        for invalid in [b'384', b'"0384"', b'null', b'"383"', b'"385"', b'"384","resultTextBytes":"384"']:
            with self.assertRaises(ValueError):
                h.message_limits(header.replace(b'"384"', invalid))
        self.program.write_bytes(header + self.program.read_bytes())
        with self.assertRaisesRegex(host.channel.ProtocolError, "fresh installation"):
            host.session_update.upgrade(h, self.program, host._hash(self.program.read_bytes()))
        self.assertEqual(h._status(), "active")
        self.assertFalse(host.session_update.pending(h))
        for action in (dict(op="send", id="work", session="a"*32, text="x"),
                       dict(op="start", id="begin", target=self.targets[0])):
            for value in (True, "384", None, 384.0, 0, 1, 383, 384, 385):
                item = dict(action, resultTextBytes=value)
                expected = type(value) is int and value == 384 and item["op"] == "send"
                for request in (item, dict(op="receipt", request=item)):
                    self.assertEqual(host._session_request(request), expected)
                    self.assertEqual(self.port(request), protocol.refused("invalid"))
        self.assertEqual(h.audit(), [])

    def test_result_text_is_one_printable_line_no_longer_than_384_utf8_bytes(self):
        self.assertTrue(host._result_text("я"*192))
        for text in ("", " ", " a", "b ", "я"*193, "a\tb", "x\u202ey", "a\u200db", "a\nb", "\udfff", None, 2):
            self.assertFalse(host._result_text(text))

    def test_closed_action_reads_only_a_recorded_request_between_revoke_and_remove(self):
        self.existing()
        h = self.install()
        self.start(0)
        with patch.object(h, "_provider", side_effect=TimeoutError):
            h.pump()
        row, = h.audit()
        request = row["request"]
        lookup = dict(h._owner(self.machine), request=request, input_sha256=row["digest"])
        with self.assertRaisesRegex(ValueError, "unavailable action"):
            h.closed_action(request)
        h.revoke()
        with patch.object(h, "_provider", return_value={"status": "unknown"}) as owner:
            with self.assertRaisesRegex(ValueError, "unknown action"):
                h.closed_action(str(uuid.uuid4()))
            self.assertEqual(h.closed_action(request), {"status": "unknown"})
            owner.assert_called_once_with(self.machine, "action", lookup)
        self.assertEqual(h.audit(), [row])
        h.remove()
        with self.assertRaisesRegex(ValueError, "unavailable action"):
            h.closed_action(request)

    def test_busy_before_attachment_or_send_reuses_the_same_approval_request_and_wire(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        request = h.audit()[0]["request"]
        busy = dict(status="busy", owner=self.machine, request=request)
        attached = dict(status="attached", owner=self.machine, request=request, origin=origin)
        with patch.object(h, "_provider", side_effect=[busy, attached]) as owner:
            h.pump()
            self.assertEqual(h.audit()[0]["state"], "reserved")
            self.assertEqual(h.audit()[0]["problem"], "owner_busy")
            h.pump()
            self.assertEqual(owner.call_args_list[0], owner.call_args_list[1])
        handle = self.start(0)["session"]
        self.port(dict(op="send", id="work", session=handle, text="approved"))
        ticket = dict(ticket=str(uuid.uuid4()))
        busy = dict(busy, request=h.audit()[1]["request"])
        with patch.object(h, "_call", return_value=dict(origin, activity="idle")), \
                patch.object(h, "_origin", return_value=origin), \
                patch.object(h, "_provider", side_effect=[ticket, busy]) as owner:
            h.pump()
            self.assertEqual(h.audit()[1]["state"], "reserved")
            self.assertEqual(h.audit()[1]["problem"], "owner_busy")
            expected = owner.call_args_list
        h.close()
        with closing(host.Host(self.root, cli=self.cli)) as reopened, \
                patch.object(reopened, "_call", return_value=dict(origin, activity="idle")), \
                patch.object(reopened, "_origin", return_value=origin):
            with patch.object(reopened, "_provider", side_effect=[dict(ticket=str(uuid.uuid4()))]) as changed:
                reopened.pump()
                self.assertEqual(changed.call_args_list, expected[:1])
                self.assertEqual(reopened.audit()[1]["state"], "reserved")
            delivered = dict(origin, request_id=busy["request"], status="submitted", transport="terminal",
                             digest=host._hash(expected[-1].args[2]["wire"].encode()))
            with patch.object(reopened, "_provider", side_effect=[ticket, delivered]) as retry:
                reopened.pump()
                self.assertEqual(retry.call_args_list, expected)
            self.assertEqual(reopened.audit()[1]["delivery"], "submitted")
            self.assertEqual(reopened.db.execute("SELECT budget FROM installation").fetchone()[0],
                             self.review["limit"] - 2)

    def test_busy_requires_a_direct_exact_owner_reply_on_an_existing_slot(self):
        origin = self.existing()
        h = self.install()
        for i in range(2):
            self.start(i)
            entry = h.audit()[i]
            busy = dict(status="busy", owner=self.machine, request=entry["request"])
            # The first response has an extra field. The other targets a
            # fresh launch. Neither authorizes retries, even on an exact lookup.
            with patch.object(h, "_provider", side_effect=[dict(busy, extra=1) if i == 0 else busy, busy]) as owner:
                h.pump()
                h.pump()
                self.assertEqual([c.args[1] for c in owner.call_args_list], ["start", "action"])
                self.assertEqual(h.audit()[i]["state"], "unknown")
            if i == 0:
                with patch.object(h, "_provider", return_value=dict(busy, status="attached", origin=origin)):
                    h.pump()

    def test_mismatched_busy_send_or_late_busy_lookup_never_permits_resubmission(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        attached = dict(status="attached", owner=self.machine, request=h.audit()[0]["request"], origin=origin)
        with patch.object(h, "_provider", return_value=attached):
            h.pump()
        self.port(dict(op="send", id="work", session=self.start(0)["session"], text="approved"))
        busy = dict(status="busy", owner=self.machine, request=h.audit()[1]["request"])
        answers = [dict(ticket=str(uuid.uuid4())), dict(busy, request=attached["request"]), busy, busy]
        with patch.object(h, "_call", return_value=dict(origin, activity="idle")), \
                patch.object(h, "_origin", return_value=origin), \
                patch.object(h, "_provider", side_effect=answers) as owner:
            for _ in range(3):
                h.pump()
                self.assertEqual(h.audit()[1]["state"], "unknown")
            self.assertEqual([c.args[1] for c in owner.call_args_list], ["expect", "send", "action", "action"])

    def test_attached_start_rejects_launch_receipts_and_recovers_only_exact_owner_proof(self):
        origin = self.existing()
        h = self.install()
        request = dict(op="start", id="0", target=self.targets[0])
        for key in ("existing", "origin", "name"):
            self.assertEqual(self.port(dict(request, **{key: origin})), protocol.refused("invalid"))
        self.assertEqual(self.start(0), {"status": "unknown"})
        entry, = h.audit()
        lookup = dict(h._owner(self.machine), request=entry["request"], input_sha256=entry["digest"])
        receipt = dict(status="attached", owner=self.machine, request=entry["request"], origin=origin)
        started = dict(status="started", owner=self.machine, request=entry["request"],
                       **{k: origin[k] for k in ("name", "session_id", "run_id")})
        with patch.object(h, "_provider", side_effect=TimeoutError()) as owner:
            h.pump()
            owner.assert_called_once_with(self.machine, "start", dict(lookup, target=self.targets[0], slot=0))
        h.close()
        with closing(host.Host(self.root, cli=self.cli)) as resumed:
            port = resumed.connect(resumed.generation)
            for bad in [started, {"status": "absent"}, {"status": "unknown"}, dict(receipt, extra=1),
                        dict(receipt, owner=str(uuid.uuid4())), dict(receipt, request=origin["launch_id"])] + [
                    dict(receipt, origin=dict(origin, **{k: "changed"})) for k in origin]:
                with self.subTest(bad=bad), patch.object(resumed, "_provider", return_value=bad) as owner:
                    resumed.pump()
                    owner.assert_called_once_with(self.machine, "action", lookup)
                    self.assertEqual(port(request), {"status": "unknown"})
            with patch.object(resumed, "_provider", return_value=receipt) as owner:
                resumed.pump()
                resumed.pump()
                owner.assert_called_once_with(self.machine, "action", lookup)
            handle = port(dict(op="receipt", request=request))["session"]
            self.assertEqual(port(request), dict(status="confirmed", session=handle))
            self.assertEqual(port(dict(request, id="another")), protocol.refused("limit"))
            self.assertEqual(json.loads(resumed.db.execute("SELECT origin FROM effects").fetchone()[0]), origin)
            job = dict(op="send", id="job", session=handle, text="approved")
            self.assertEqual(port(job), {"status": "unknown"})
            with patch.object(resumed, "_call", return_value=dict(origin, activity="idle")), \
                    patch.object(resumed, "_origin", return_value=dict(origin, fingerprint="b"*64)), \
                    patch.object(resumed, "_provider", return_value={"status": "absent", "active": True}) as owner:
                resumed.pump()
                owner.assert_called_once()
                self.assertEqual(owner.call_args.args[1], "receipt")
            self.assertEqual(port(job), protocol.refused("stale"))

    def test_manual_attachment_recovery_cannot_substitute_a_name_or_live_run(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        receipt = dict(status="attached", owner=self.machine, request=h.audit()[0]["request"], origin=origin)
        with patch.object(h, "_provider", side_effect=[{"status": "unknown"}, receipt, receipt, receipt]), \
                patch.object(h, "_origin", side_effect=[dict(origin, run_id=str(uuid.uuid4())), origin]):
            h.pump()
            for hint in ("codex/demo/other", origin["name"]):
                with self.assertRaisesRegex(ValueError, "wrong existing session"):
                    h.recover_start("0", hint)
                self.assertEqual(self.start(0), {"status": "unknown"})
            h.recover_start("0", origin["name"])
        self.assertEqual(self.start(0)["status"], "confirmed")

    def test_owner_upgrade_cannot_drop_the_attachment_or_restore_its_slot(self):
        origin = self.existing()
        h = self.install()
        previous = h._owner(self.machine)
        self.start(0)
        receipt = dict(status="attached", owner=self.machine, request=h.audit()[0]["request"], origin=origin)
        with patch.object(h, "_provider", return_value=receipt):
            h.pump()
        confirmed = self.start(0)
        body = dict(op="start", id="0", target=self.targets[0])
        supported = self.transport.side_effect
        self.transport.side_effect = self.fake  # Owner temporarily lacks attachment support.
        self.program.write_text(self.program.read_text() + "\n# compatible update")
        with self.assertRaisesRegex(ValueError, "unsupported existing session"):
            host.session_update.upgrade(h, self.program, host._hash(self.program.read_bytes()))
        self.assertEqual(self.port(body), protocol.refused("inactive"))
        self.assertEqual(h._status(), "enrolling")
        self.transport.side_effect = supported
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            self.assertEqual(host.session_update.resume(reopened), "active")
            grant = json.loads(reopened.db.execute("SELECT approval FROM owners").fetchone()[0])
            self.assertEqual(grant["previous"], previous)
            self.assertEqual(grant["slots"][0]["existing"], origin)
            self.assertEqual(grant["limit"], self.review["limit"] - 1)
            port = reopened.connect(reopened.generation)
            self.assertEqual(port(body), confirmed)
            self.assertEqual(port(dict(body, id="replacement")), protocol.refused("limit"))
            self.assertEqual(reopened.audit(), h.audit())

    def test_noncanonical_slot_is_rejected_before_contacting_any_owner(self):
        for folder in ("/tmp/", "/tmp//project", "/tmp/./project", "//tmp/project", "/tmp/../project"):
            self.review["targets"][1]["slots"][0]["folder"] = folder
            with self.subTest(folder=folder), self.assertRaisesRegex(ValueError, "invalid launch slot"):
                host.Host.install(self.root, self.program, self.review, cli=self.cli)
            self.assertFalse(self.root.exists())
            self.assertFalse(self.calls)

    def test_model_choice_requires_owner_support_before_contact(self):
        self.review["targets"][0]["slots"][0]["model"] = "chosen"
        self.review["targets"] = self.review["targets"][:1]
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as pending:
            for flag in ({}, {"observedModel": 1}, {"observedModel": False}):
                description = dict(sessionAuthority=dict(api="session.owner/1", **flag))
                with patch.object(pending, "_call", return_value=description), \
                        patch.object(pending, "_provider") as contact, \
                        self.assertRaisesRegex(ValueError, "unsupported model"):
                    pending.enroll()
                contact.assert_not_called()
                self.assertEqual(pending.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
            pending.enroll()
            self.assertEqual(pending._status(), "active")

    def server_slot(self):
        self.review["targets"] = self.review["targets"][:1]
        slot = self.review["targets"][0]["slots"][0]
        slot.update(server=dict(name="lab-local", root="https://models.example/api"), model="lab/coder:7b")
        return slot

    def test_source_server_slot_cannot_attach_mix_account_options_or_use_ssh(self):
        slot = self.server_slot()
        target, = self.review["targets"]
        bad = [dict(target, alias="east")]
        for invalid in [dict(slot, account="personal"), dict(slot, effort="high"), dict(slot, existing={}),
                        dict(slot, server=dict(slot["server"], key="extra")), dict(slot, model="a/../b"),
                        {k: v for k, v in slot.items() if k != "model"}]:
            bad.append(dict(target, slots=[invalid]))
        for entry in bad:
            with self.subTest(entry=entry), self.assertRaisesRegex(ValueError, "invalid launch slot"):
                host.Host.prepare(self.root, self.program, dict(self.review, targets=[entry]), cli=self.cli)
        self.assertFalse(self.root.exists())
        self.assertFalse(self.calls)

    def test_server_approval_requires_discovery_at_enrollment_and_rotation(self):
        slot = self.server_slot()
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as pending:
            for flags in [dict(observedModel=True), dict(observedModel=True, modelServer=1),
                          dict(observedModel=True, modelServer=False), dict(modelServer=True)]:
                api = dict(sessionAuthority=dict(api="session.owner/1", **flags))
                with patch.object(pending, "_call", return_value=api), \
                        patch.object(pending, "_provider") as contact, self.assertRaises(host.UnsupportedSettings):
                    pending.enroll()
                contact.assert_not_called()
                self.assertEqual(pending.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
            pending.enroll()
            previous = pending._owner(self.machine)
            self.program.write_text(self.program.read_text() + "\n# compatible update")
            self.transport.side_effect = lambda args, data: (
                b'{"sessionAuthority":{"api":"session.owner/1","observedModel":true}}'
                if args[-1] == "--describe" else self.fake(args, data))
            with self.assertRaisesRegex(host.UnsupportedSettings, "unsupported server"):
                host.session_update.upgrade(pending, self.program, host._hash(self.program.read_bytes()))
            self.assertEqual(pending._status(), "enrolling")
        self.transport.side_effect = self.fake
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            self.assertEqual(host.session_update.resume(reopened), "active")
            grant = json.loads(reopened.db.execute("SELECT approval FROM owners").fetchone()[0])
            self.assertEqual(grant["previous"], previous)
            self.assertEqual(grant["slots"], [dict(slot, target=next(iter(reopened.targets)), slot=0)])
            self.assertEqual(grant["expires"], self.review["expires"])

    def test_effort_requires_an_explicit_account_model_and_owner_support(self):
        self.review["targets"] = self.review["targets"][:1]
        slot = self.review["targets"][0]["slots"][0]
        for extra in [dict(effort="high"), dict(effort="low", model="fixture"),
                      dict(effort=None, model="fixture", account="personal"),
                      dict(effort="persistent", account="personal", model="fixture", agent="claude")]:
            with self.assertRaisesRegex(ValueError, "invalid launch slot"):
                slot.update(extra)
                host.Host.install(self.root, self.program, self.review, cli=self.cli)
            self.assertFalse(self.calls)
            self.assertFalse(self.root.exists())
        slot.update(agent="codex", model="fixture", account="personal", effort="high")
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as pending:
            for flag in ({}, {"observedEffort": 1}, {"observedEffort": False}):
                api = dict(sessionAuthority=dict(api="session.owner/1", observedModel=True, **flag))
                with patch.object(pending, "_call", return_value=api), \
                        patch.object(pending, "_provider") as contact, \
                        self.assertRaisesRegex(host.UnsupportedSettings, "unsupported effort"):
                    pending.enroll()
                contact.assert_not_called()
                self.assertEqual(pending.db.execute("SELECT attempted FROM owners").fetchone()[0], 0)
            pending.enroll()
            self.assertEqual(pending._status(), "active")

    def test_owner_gets_only_its_own_slots_and_secrets_travel_in_stdin(self):
        remote = str(uuid.uuid4())
        self.review["per_hour"] = 2
        self.review["targets"][1].update(machine=remote, alias="east")
        self.review["targets"][1]["slots"].append(
            dict(agent="codex", folder="/tmp/approved", account="personal", model="fixture"))
        approvals = {}

        def transport(argv, stdin):
            if argv[-1] == "version":
                return b"hgs"
            if argv[-1].endswith("--describe"):
                return b'{"sessionAuthority":{"api":"session.owner/1","observedModel":true}}'
            if argv[-2] == "caller":
                self.assertIsNone(stdin)
                return b'{"status":"verified"}'
            body = json.loads(stdin)
            route = " ".join(argv)
            self.assertNotIn(body["key"], route)
            self.assertNotIn("personal", route)
            if "authorize" in route:
                approvals[body["owner"]] = body
                self.assertNotIn("east", stdin.decode())
                return host._bytes(dict(grant=str(uuid.uuid4()), owner=body["owner"], key=body["key"]))
            self.assertEqual(argv[0], "/usr/bin/ssh")
            self.assertIn("-oStrictHostKeyChecking=yes", argv)
            self.assertIn(remote, route)
            self.assertIn("extension provider start --json", route)
            self.assertEqual(set(body), {"key", "grant", "target", "slot", "request", "input_sha256"})
            self.assertEqual(body["key"], approvals[remote]["key"])
            self.assertEqual(body["target"], self.targets[1])
            self.assertEqual(body["slot"], 0)
            return b'{"status":"refused"}'

        self.transport.side_effect = transport
        h = self.install()
        for i, machine in enumerate((self.machine, remote)):
            self.assertEqual(approvals[machine]["per_hour"], 2)
            self.assertEqual(approvals[machine]["slots"], [
                dict(spec, target=self.targets[i], slot=n)
                for n, spec in enumerate(self.review["targets"][i]["slots"])
            ])
        self.start(1)
        h.pump()
        self.assertEqual(h.audit()[0]["state"], "refused")
        for args in (["send", "untrusted"], ["codex", "/tmp"]):
            with self.assertRaisesRegex(ValueError, "unsupported owner query"):
                h._call(self.machine, args)

    def test_unverified_local_caller_cannot_reach_the_remote_owner(self):
        remote = str(uuid.uuid4())
        self.review["targets"] = [dict(machine=remote, alias="east", slots=[dict(agent="codex", folder="/tmp")])]
        invocations = []

        def transport(argv, stdin):
            self.assertEqual(argv, [str(self.cli), "extension", "provider", "caller", "--json"])
            self.assertIsNone(stdin)
            invocations.append(argv)
            return b'{"status":"verified","extra":true}'

        self.transport.side_effect = transport
        with self.assertRaisesRegex(RuntimeError, "unverified local caller"):
            self.install()
        with closing(host.Host(self.root, cli=self.cli)) as pending:
            for op in ("authorize", "events", "turn"):
                with self.assertRaisesRegex(RuntimeError, "unverified local caller"):
                    pending._provider(remote, op, {})
            for op in ("start", "send", "interrupt"):
                self.assertEqual(pending._provider(remote, op, {}), {"status": "refused"})
            pending.remove()
        self.assertEqual(len(invocations), 7)

    def test_approval_rejected_before_enrollment(self):
        for limit in (False, 0, 10001, 1.5):
            with self.subTest(limit=limit), self.assertRaisesRegex(ValueError, "invalid approval"):
                self.review["per_hour"] = limit
                self.install()
        del self.review["per_hour"]
        large = dict(agent="codex", folder="/" + "x"*4095)
        self.review["targets"] = [dict(machine=self.machine, slots=[large]*8)] * 8
        with self.assertRaisesRegex(ValueError, "oversized owner approval"):
            self.install()
        self.assertFalse(self.root.exists())
        self.assertFalse(self.calls)

    def test_legacy_inbox_permits_cleanup_only(self):
        h = self.install()
        self.start(0)
        with h.db:
            scope = json.loads(h.db.execute("SELECT approval FROM owners").fetchone()[0])
            for key in ("slots", "owner", "per_hour"):
                del scope[key]
            h.db.execute("UPDATE installation SET targets=?", (host._bytes(list(h.targets.items())),))
            h.db.execute("UPDATE owners SET approval=?", (host._bytes(scope),))
        h.close()
        self.calls.clear()
        with closing(host.Host(self.root, cli=self.cli)) as old:
            self.assertIsNone(old.active(old.generation))
            self.assertEqual(old.connect(old.generation)({"op": "targets"}), protocol.refused("inactive"))
            with self.assertRaisesRegex(ValueError, "inactive"):
                old.pump()
            old.remove()
            self.assertEqual(old._status(), "removed")
            self.assertEqual(old.audit()[0]["state"], "reserved")
        self.assertEqual(self.calls, [[str(self.cli), "extension", "provider", "revoke", "--json"]])

    def test_unacknowledged_authorization_is_closed_without_reissuing(self):
        def lose(argv, stdin):
            if argv[-1] == "version":
                return b"hgs"
            if argv[-1] == "--describe":
                return b'{"sessionAuthority":{"api":"session.owner/1"}}'
            self.assertEqual(argv[-2], "authorize")
            self.approval = json.loads(stdin)
            raise TimeoutError("dropped")

        self.transport.side_effect = lose
        with self.assertRaises(TimeoutError):
            self.install()
        with closing(host.Host(self.root, cli=self.cli)) as old:
            with patch.object(old, "_provider", return_value={"status": "revoked"}) as provider:
                old.remove()
            provider.assert_called_once_with(self.machine, "close", {k: self.approval[k]
                                             for k in ("owner", "package", "project", "generation", "key")})
            self.assertEqual(old._status(), "removed")

    def test_old_peer_never_receives_authority_or_requires_a_close(self):
        remote = str(uuid.uuid4())
        self.review["targets"][1].update(machine=remote, alias="east")

        def transport(argv, stdin):
            if argv[0] == "/usr/bin/ssh":
                self.assertIn("extension provider --describe", argv[-1])
                self.assertIsNone(stdin)
                return b'{"api":"provider.result/1"}'
            return self.fake(argv, stdin)

        self.transport.side_effect = transport
        with self.assertRaisesRegex(ValueError, "unsupported session owner"):
            self.install()
        with closing(host.Host(self.root, cli=self.cli)) as pending:
            self.assertIsNone(pending.active(pending.generation))
            self.assertEqual(dict(pending.db.execute("SELECT machine,attempted FROM owners")),
                             {self.machine: 1, remote: 0})
            pending.remove()
            self.assertEqual(pending._status(), "removed")
        self.assertEqual(self.calls[-1], [str(self.cli), "extension", "provider", "revoke", "--json"])

    def test_revoke_fences_the_next_owner_during_enrollment(self):
        other = str(uuid.uuid4())
        self.review["targets"][1]["machine"] = other

        def transport(argv, stdin):
            if argv[-2] == "authorize":
                # Another operator commits this fence before waiting for
                # enrollment to finish its first slow round trip.
                with closing(host._open(self.root)) as db, db:
                    db.execute("UPDATE installation SET state='closing'")
            return self.fake(argv, stdin)

        self.transport.side_effect = transport
        with self.assertRaisesRegex(ValueError, "enrollment closed"):
            self.install()
        self.assertEqual(sum(call[-2] == "authorize" for call in self.calls), 1)
        with closing(host.Host(self.root, cli=self.cli)) as pending:
            attempted = dict(pending.db.execute("SELECT machine,attempted FROM owners"))
            self.assertEqual(attempted, {self.machine: 1, other: 0})
            pending.revoke()
            self.assertEqual(pending._status(), "revoked")

    def test_unknown_starts_query_original_receipt_only(self):
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        lookup = dict(h._owner(self.machine), request=row["request"], input_sha256=host._hash(row["body"]))
        mismatch = dict(status="started", name="codex/demo/x", request=str(uuid.uuid4()), owner=self.machine,
                        run_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()))
        responses = [TimeoutError(), {"status": "absent"}, {"status": "unknown"}, mismatch,
                     dict(mismatch, request=row["request"], run_id=uuid.uuid4().hex),
                     dict(mismatch, request=row["request"], session_id=str(uuid.UUID(int=0))),
                     dict(mismatch, request=row["request"], owner=str(uuid.uuid4())), {"status": "refused"}]
        with patch.object(h, "_provider", side_effect=responses) as provider:
            h.pump()
            for _ in range(len(responses)-1):
                self.assertEqual(h.audit()[0]["state"], "unknown")
                h.pump()
                provider.assert_called_with(self.machine, "action", lookup)
            self.assertEqual(h.audit()[0]["state"], "refused")
            h.pump()
            self.assertEqual([call.args[1] for call in provider.call_args_list],
                             ["start"] + ["action"]*(len(responses)-1))

    def test_start_pins_survive_restart_and_refuse_a_different_live_run(self):
        for field in ("run_id", "session_id"):
            with self.subTest(field=field):
                self.root = self.root.with_name(field)
                h = self.install()
                self.start(0)
                row = h.db.execute("SELECT * FROM effects").fetchone()
                pins = dict(run_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()))
                started = dict(status="started", name="codex/demo/x", request=row["request"],
                               owner=self.machine, **pins)
                origin = dict(machine_id=self.machine, name=started["name"], launch_id=row["request"],
                              conversation_id=str(uuid.uuid4()), **pins)
                origin[field] = str(uuid.uuid4())
                with patch.object(h, "_provider", return_value={"status": "unknown"}):
                    h.pump()
                with patch.object(h, "_provider", return_value=started), patch.object(h, "_origin", return_value=origin):
                    with self.assertRaisesRegex(ValueError, "wrong launch"):
                        h.recover_start("0", started["name"])
                    h.pump()
                with closing(host.Host(self.root, cli=self.cli)) as resumed:
                    self.assertEqual(resumed.audit()[0]["state"], "launched")
                    self.assertEqual(json.loads(resumed.db.execute("SELECT origin FROM effects").fetchone()[0]), pins)
                    snap = dict(origin, cwd="/tmp", agent="codex", activity="idle")
                    with patch.object(resumed, "_call", return_value=snap), patch.object(
                            resumed, "_origin", return_value=origin):
                        resumed.pump()
                    self.assertEqual(resumed.audit()[0]["state"], "refused")

    def fresh(self, h, slot=0):
        self.start(slot)
        agent = self.review["targets"][slot]["slots"][0]["agent"]
        row = h.db.execute("SELECT * FROM effects WHERE op='start' AND id=?", (str(slot),)).fetchone()
        pins = dict(run_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()), name=agent+"/demo/x")
        started = dict(status="started", request=row["request"], owner=self.machine, **pins)
        with patch.object(h, "_provider", return_value=started):
            h.pump()
        before = dict(pins, machine_id=self.machine, launch_id=row["request"], conversation_id="", fingerprint="a"*64)
        snap = dict(pins, agent=agent, launch_id=row["request"], cwd="/tmp", activity="unknown",
                    conversation_id=None, first_message_can_send=True)
        api = dict(sessionAuthority=dict(api="session.owner/1", firstMessage=True))
        return snap, api, before

    def test_server_model_is_checked_before_the_first_job_and_after_promotion(self):
        slot = self.server_slot()
        h = self.install()
        start = dict(op="start", id="0", target=self.targets[0])
        for key in ("server", "model"):
            self.assertEqual(self.port(dict(start, **{key: slot[key]})), protocol.refused("invalid"))
        snap, api, before = self.fresh(h)
        launch = h.db.execute("SELECT * FROM effects").fetchone()
        self.assertEqual(json.loads(launch["body"]), start)
        expected = dict(h._lookup(self.machine, launch), target=self.targets[0], slot=0, expected_model=slot["model"])
        self.assertEqual(h._action(self.machine, launch), expected)
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        self.assertEqual(h.audit()[0]["state"], "launched")
        snap["model"] = slot["model"]
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        session = self.start(0)["session"]
        self.assertEqual(self.start(0), dict(status="confirmed", session=session))
        job = dict(op="send", id="first", session=session, text="work")
        self.assertEqual(self.port(job), {"status": "unknown"})

        def submit(machine, op, data):
            if op == "first":
                return before
            if op == "expect":
                return dict(ticket=host._uuid())
            self.assertEqual(op, "send")
            self.assertEqual(data["expected_model"], slot["model"])
            self.assertNotIn("server", data)
            for value in (slot["model"], *slot["server"].values()):
                self.assertNotIn(value, data["wire"])
            return dict(name=before["name"], run_id=before["run_id"], conversation_id="",
                        request_id=data["request"], digest=host._hash(data["wire"].encode()),
                        status="submitted", transport="terminal")

        with patch.object(h, "_call", side_effect=[snap, api]), patch.object(h, "_provider", side_effect=submit):
            h.pump()
        after = dict(before, conversation_id=host._uuid(), fingerprint="b"*64)
        receipt = dict(status="confirmed", active=True, value=42, origin=after)
        with patch.object(h, "_provider", return_value=receipt):
            h.pump()
        self.assertEqual(self.port(job), dict(status="confirmed", result=42))
        later = dict(job, id="later")
        self.assertEqual(self.port(later), {"status": "unknown"})
        with patch.object(h, "_call", return_value=dict(after, activity="idle", model="changed")) as inspect, \
                patch.object(h, "_provider", return_value=dict(status="absent", active=True)) as owner:
            h.pump()
        inspect.assert_called_once_with(self.machine, ["inspect", after["name"], "--summary"])
        self.assertEqual([call.args[1] for call in owner.call_args_list], ["receipt"])
        self.assertEqual(self.port(later), protocol.refused("stale"))

    def test_late_footer_can_bind_the_same_launch_with_no_extra_effect(self):
        self.review["targets"][0]["slots"][0]["model"] = "chosen"
        h = self.install()
        snap, api, before = self.fresh(h)
        first, = h.audit()
        for missing in (None, ""):
            with patch.object(h, "_call", side_effect=[dict(snap, model=missing), api, before]):
                h.pump()
            self.assertEqual(h.audit(), [first])
        with patch.object(h, "_call", side_effect=[dict(snap, model="chosen"), api, before]):
            h.pump()
        self.assertEqual(h.audit(), [dict(first, state="confirmed")])

    def test_effort_waits_for_observation_on_the_same_launch(self):
        self.review["targets"][0]["slots"][0].update(model="chosen", account="fixture", effort="high")
        h = self.install()
        snap, api, before = self.fresh(h)
        first, = h.audit()
        snap.update(model="chosen", account_id="fixture")
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        self.assertEqual(h.audit(), [first])
        with patch.object(h, "_call", side_effect=[dict(snap, effort="high"), api, before]):
            h.pump()
        self.assertEqual(h.audit(), [dict(first, state="confirmed")])

    def test_effort_mismatch_is_final_even_when_the_model_is_still_absent(self):
        self.review["targets"][0]["slots"][0].update(model="chosen", account="fixture", effort="high")
        h = self.install()
        snap, api, before = self.fresh(h)
        first, = h.audit()
        snap.update(account_id="fixture", effort="low")
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        self.assertEqual(h.audit(), [dict(first, state="refused", problem="effort_unconfirmed")])

    def test_absent_model_expires_without_default_or_repeat(self):
        self.review["targets"][0]["slots"][0]["model"] = "chosen"
        h = self.install()
        snap, api, before = self.fresh(h)
        first, = h.audit()
        with patch.object(host.time, "time", return_value=first["stamp"] + 60), \
                patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        self.assertEqual(h.audit(), [dict(first, state="refused", problem="model_unconfirmed")])
        with patch.object(h, "_call") as call:
            h.pump()
            call.assert_not_called()

    def test_first_job_needs_fresh_codex_readiness_and_owner_support(self):
        h = self.install()
        snap, api, before = self.fresh(h)
        for replies in ([dict(snap, first_message_can_send=1)], [dict(snap, first_message_can_send=False)],
                        [snap, dict(sessionAuthority=dict(api="session.owner/1"))]):
            with patch.object(h, "_call", side_effect=replies):
                h.pump()
            self.assertEqual(h.audit()[0]["state"], "launched")
        with patch.object(h, "_call", side_effect=[snap, api, before]) as call:
            h.pump()
            call.assert_called_with(self.machine, ["extension", "provider", "first", "--json"],
                                    host._bytes(dict(name=before["name"], session_id=before["session_id"])))
        self.assertEqual(h.audit()[0]["state"], "confirmed")
        send = dict(op="send", id="a", session=self.start(0)["session"], text="job")
        self.port(send)
        for replies in ([dict(snap, first_message_can_send=False)], [snap, {}]):
            with patch.object(h, "_call", side_effect=replies):
                h.pump()
            self.assertEqual(h.audit()[1]["state"], "reserved")
        # A first turn from another source cannot become our conversation.
        with patch.object(h, "_call", side_effect=[dict(snap, conversation_id=str(uuid.uuid4())),
                                                  dict(status="absent", active=True)]):
            h.pump()
        self.assertEqual(h.audit()[1]["state"], "refused")
        other, _, _ = self.fresh(h, 1)
        with patch.object(h, "_call", side_effect=[other]):
            h.pump()
        self.assertEqual(h.audit()[2]["state"], "launched")

    def test_first_submission_preserves_the_original_route_even_after_a_lost_answer(self):
        h = self.install()
        snap, api, before = self.fresh(h)
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        job = dict(op="send", id="a", session=self.start(0)["session"], text="job")
        self.port(job)

        def submit(machine, op, data):
            if op == "first":
                return before
            self.assertEqual(data["origin"], before)
            if op == "expect":
                return dict(ticket=str(uuid.uuid4()))
            self.assertEqual(op, "send")
            return dict(name=before["name"], run_id=before["run_id"], conversation_id="",
                        request_id=data["request"], digest=host._hash(data["wire"].encode()),
                        status="submitted", transport="terminal")

        with patch.object(h, "_call", side_effect=[snap, api]), patch.object(h, "_provider", side_effect=submit):
            h.pump()
        self.assertEqual(h.audit()[1]["delivery"], "submitted")
        self.assertEqual(self.port(job), {"status": "confirmed"})
        with patch.object(h, "_provider", side_effect=TimeoutError()):
            h.pump()
        after = dict(before, conversation_id=str(uuid.uuid4()), fingerprint="f"*64)
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            answer = dict(status="confirmed", active=True, value=0, origin=after)
            with patch.object(reopened, "_provider", return_value=answer) as owner:
                reopened.pump()
                reopened.pump()
                owner.assert_called_once()
                self.assertEqual(owner.call_args.args[1], "receipt")
            start, send = reopened.db.execute("SELECT * FROM effects ORDER BY seq")
            self.assertEqual(json.loads(start["origin"]), after)
            self.assertEqual(json.loads(send["origin"]), before)
            self.assertEqual(send["result"], 0)

    def test_first_job_only_promotes_the_authenticated_result_after_restart(self):
        h = self.install()
        snap, api, before = self.fresh(h)
        with patch.object(h, "_call", side_effect=[snap, api, before]):
            h.pump()
        job = dict(op="send", id="a", session=self.start(0)["session"], text="job")
        self.port(job)
        ticket = dict(ticket=str(uuid.uuid4()))
        with patch.object(h, "_call", side_effect=[snap, api, before, ticket, TimeoutError()]) as call:
            h.pump()
            self.assertEqual(call.call_args.args[1], ["extension", "provider", "send", "--json"])
            body = json.loads(call.call_args.args[2])
            self.assertEqual(body["origin"], before)
            self.assertIs(json.loads(body["wire"])["only_when_idle"], False)
            self.assertEqual(json.loads(body["wire"])["expected_conversation_id"], "")
        h.close()
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            h = reopened
            port = h.connect(h.generation)
            self.assertEqual(port(job), {"status": "unknown"})

            def recover(machine, route, data):
                if route[2] == "action":
                    return dict(status="unknown")
                self.assertEqual(route, ["delivery", "receipt", before["name"], "--json"])
                request = json.loads(data)
                self.assertEqual(request["expected_conversation_id"], "")
                self.assertEqual(request["native_digest"], host._hash(body["wire"].encode()))
                evidence = {k.removeprefix("expected_"): v for k, v in request.items()}
                return dict(evidence, name=before["name"], proof="original_receipt", status="submitted")

            with patch.object(h, "_call", side_effect=recover):
                h.pump()
            self.assertEqual(port(job), {"status": "confirmed"})
            after = dict(before, name="codex/demo/renamed", conversation_id=str(uuid.uuid4()), fingerprint="b"*64)
            proof = dict(status="confirmed", active=True, value=42)
            for corrupted in [None, before, dict(after, fingerprint=""), dict(after, name="claude/demo/x")] + [
                    dict(after, **{k: str(uuid.uuid4())}) for k in ("launch_id", "session_id", "run_id", "machine_id")]:
                answer = dict(proof, origin=corrupted) if corrupted else proof
                with patch.object(h, "_provider", return_value=answer):
                    h.pump()
                self.assertEqual(h.audit()[1]["problem"], "invalid_receipt")
                self.assertEqual(port(job), {"status": "confirmed"})
            with patch.object(h, "_provider", return_value=dict(proof, origin=after)):
                # If the start changed during recovery neither write may commit.
                with h.db:
                    h.db.execute("UPDATE effects SET origin=? WHERE op='start'", (host._bytes(after),))
                h.pump()
                self.assertEqual(port(job), {"status": "confirmed"})
                with h.db:
                    h.db.execute("UPDATE effects SET origin=? WHERE op='start'", (host._bytes(before),))
                h.pump()
            self.assertEqual(port(job), {"status": "confirmed", "result": 42})
            start, send = h.db.execute("SELECT * FROM effects ORDER BY seq")
            self.assertEqual(json.loads(start["origin"]), after)
            self.assertEqual(json.loads(send["origin"]), before)
            self.assertEqual(send["name"], before["name"])
            self.assertEqual(send["wire"].decode(), body["wire"])
            self.assertEqual(send["delivery"], "submitted")
            self.assertEqual(port(dict(job, id="b")), {"status": "unknown"})
            with patch.object(h, "_call", side_effect=[dict(after, activity="idle"), after,
                                                      dict(ticket=str(uuid.uuid4())), {"status": "unknown"}]) as call:
                h.pump()
                second = json.loads(call.call_args.args[2])
                self.assertEqual(second["origin"], after)
                self.assertIs(json.loads(second["wire"])["only_when_idle"], True)
                self.assertEqual(json.loads(second["wire"])["expected_conversation_id"], after["conversation_id"])

    def test_closed_owner_before_and_after_ticket_registration(self):
        for registered in (False, True):
            with self.subTest(registered=registered):
                self.root = self.root.with_name(str(registered))
                h = self.install()
                self.start(0)
                start = h.db.execute("SELECT * FROM effects").fetchone()
                origin = dict(name="agent", run_id="run", conversation_id="conversation", session_id="session")
                h._record(start, "confirmed", origin=host._bytes(origin))
                item = dict(op="send", id="work", session=start["handle"], text="test")
                self.assertEqual(self.port(item), {"status": "unknown"})
                if registered:
                    replies = [dict(ticket=str(uuid.uuid4())), dict(status="refused"),
                               dict(status="closed", active=False, late=None), dict(status="abandoned", active=False)]
                    expected = ["expect", "send", "receipt", "abandon"]
                else:
                    replies = [host._Closed(), dict(status="absent", active=False)]
                    expected = ["expect", "receipt"]
                with patch.object(h, "_provider", side_effect=replies) as owner, \
                        patch.object(h, "_origin", return_value=origin), \
                        patch.object(h, "_call", return_value=dict(origin, activity="idle")):
                    h.pump()
                    h.pump()
                self.assertEqual(h.audit()[-1]["state"], "refused")
                self.assertEqual([x.args[1] for x in owner.call_args_list], expected)

    def test_only_exact_refusal_retires_unknown_send_after_revocation(self):
        h = self.install()
        self.start(0)
        start = h.db.execute("SELECT * FROM effects").fetchone()
        origin = dict(name="agent", run_id="run", conversation_id="conversation", session_id="session")
        h._record(start, "confirmed", origin=host._bytes(origin))
        item = dict(op="send", id="work", session=start["handle"], text="test")
        self.assertEqual(self.port(item), {"status": "unknown"})
        with patch.object(h, "_provider", side_effect=[dict(ticket=str(uuid.uuid4())), TimeoutError()]), \
                patch.object(h, "_origin", return_value=origin), \
                patch.object(h, "_call", return_value=dict(origin, activity="idle")):
            h.pump()
        self.assertEqual(h.audit()[-1]["state"], "unknown")

        def delivery(machine, args, data):
            self.assertEqual(args[:2], ["delivery", "receipt"])
            proof = {k.removeprefix("expected_"): v for k, v in json.loads(data).items()}
            return dict(proof, name=origin["name"], status="unknown")

        closed = dict(status="closed", active=False, late=5)
        for action in (dict(status="absent"), dict(status="unknown"), dict(status="refused", stale=True)):
            with self.subTest(action=action), patch.object(h, "_call", side_effect=delivery), \
                    patch.object(h, "_provider", side_effect=[action, closed]) as owner:
                h.pump()
                self.assertEqual(h.audit()[-1]["state"], "unknown")
                self.assertEqual([x.args[1] for x in owner.call_args_list], ["action", "receipt"])
        replies = [dict(status="refused"), closed, dict(status="abandoned", active=False)]
        with patch.object(h, "_provider", side_effect=replies) as owner:
            h.pump()
            h.pump()
        self.assertEqual([x.args[1] for x in owner.call_args_list], ["action", "receipt", "abandon"])
        self.assertEqual(h.audit()[-1]["state"], "refused")
        self.assertIsNone(h.audit()[-1]["result"])

    def test_order_and_conflicts_survive_restart(self):
        ids = ["f"*32, "1"*32]
        with patch.object(protocol, "opaque", side_effect=ids):
            h = self.install()
        # A previous operator with raw launch commands cannot open this state.
        with self.assertRaises(ValueError):
            dict(json.loads(h.db.execute("SELECT targets FROM installation").fetchone()[0]))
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

    def test_turn_proof_is_private_and_dropped_if_the_result_arrives_during_the_read(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed", origin=host._bytes(origin))
        send = dict(op="send", id="job", session=row["handle"], text="hello")
        self.assertEqual(self.port(send), {"status": "unknown"})
        row = h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()
        h._record(row, "confirmed", origin=host._bytes(origin), delivery="submitted",
                  wire=host._bytes(dict(text="hello")))
        original = h.audit()
        request = row["request"]
        pins = ("job", request, original[-1]["digest"], h.generation)
        proof = dict(status="current", request=request, turn="a" * 64)
        self.assertEqual(self.port(dict(op="turn", id="job")), host.protocol.refused("invalid"))
        with patch.object(h, "_call") as describe, patch.object(h, "_provider") as owner:
            with self.assertRaisesRegex(ValueError, "wrong submitted send"):
                h.current_turn("job", request, "0" * 64, h.generation)
            describe.assert_not_called()
            api = dict(api="session.owner/1")
            describe.return_value = dict(sessionAuthority=api)
            for version in (None, True, 2):
                api["turn"] = version
                self.assertIsNone(h.current_turn(*pins))
            owner.assert_not_called()
            api["turn"] = 1
            for reply in (dict(status="unproven", request=request), dict(proof, turn="bad"),
                          dict(proof, request=host._uuid()), dict(proof, extra=True), None):
                owner.return_value = reply
                self.assertIsNone(h.current_turn(*pins))
            owner.return_value = proof
            self.assertEqual(h.current_turn(*pins), proof["turn"])
            owner.assert_called_with(self.machine, "turn", dict(
                h._lookup(self.machine, row), owner=self.machine, origin=origin,
                target=row["target"], slot=row["slot"]))
            self.assertEqual(h.audit(), original)

            def result(*_):
                with h._lock(), h.db:
                    h.db.execute("UPDATE effects SET result=1 WHERE id='job'")
                return proof

            owner.side_effect = result
            self.assertIsNone(h.current_turn(*pins))
            owner.reset_mock()
            self.assertIsNone(h.current_turn(*pins))
            owner.assert_not_called()

    def test_activity_is_a_private_bounded_projection_of_one_pending_delivery(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed", origin=host._bytes(origin))
        send = dict(op="send", id="job", session=row["handle"], text="hello")
        query = dict(op="receipt", request=send, activity=1)
        for invalid in [dict(query, activity=True), dict(query, activity=2),
                        dict(query, request=json.loads(row["body"])), dict(send, activity=1)]:
            self.assertEqual(self.port(invalid), protocol.refused("invalid"))
        self.assertEqual(self.port(query), {"status": "absent"})
        self.assertEqual(self.port(send), {"status": "unknown"})
        self.assertEqual(self.port(query), {"status": "unknown"})
        h._record(h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone(),
                  "confirmed", delivery="submitted", origin=host._bytes(origin))
        self.assertEqual(self.port(dict(query, request=dict(send, text="changed"))),
                         protocol.refused("conflict"))
        bare = {"status": "confirmed"}
        self.assertFalse(h._has("observation"))
        now = int(time.time())
        snap = dict(origin, schema=1, process_state="running", runtime_state="live",
                    activity="attention", agent="codex", prompt="private", account_id="hidden")
        with patch.object(h, "_provider", return_value=dict(status="waiting", active=True)) as owner, \
                patch.object(h, "_call", return_value=snap) as inspect, \
                patch.object(host.time, "time", return_value=now) as clock:
            h.pump()
            self.assertEqual(self.port(query), bare)
            inspect.assert_not_called()
            h.pump()
            h.pump()
            inspect.assert_called_once_with(self.machine, ["inspect", origin["name"], "--summary", "--work-count"])
            self.assertEqual(self.port(query), dict(bare, activity=dict(
                state="needs_attention", since=now, sampled=now)))
            self.assertEqual(self.port(dict(op="receipt", request=send)), bare)
            self.assertEqual(self.port(send), bare)
            clock.return_value += 11
            h.pump()
            self.assertEqual(self.port(query)["activity"], dict(state="needs_attention", since=now, sampled=now+11))
            for new, state in [({"activity": "busy"}, "working"),
                               ({"activity": "busy", "phase": "tool"}, "working"),
                               ({"activity": "busy", "phase": "approval"}, "needs_attention"),
                               ({"activity": "busy", "phase": "input", "process_work": {"count": 2}},
                                "needs_attention"),
                               ({"activity": "busy", "phase": "input", "run_id": "changed"}, "unreadable"),
                               ({"activity": "busy", "phase": "approval", "process_state": "exited"}, "exited"),
                               ({"activity": "idle", "process_work": {"count": 0}}, "idle"),
                               ({"activity": "idle", "process_work": {"count": 2}}, "working"),
                               ({"process_work": {"count": 2}}, "needs_attention"),
                               ({"process_state": "exited"}, "exited"),
                               ({"run_id": "other"}, "unreadable"), ({"conversation_id": "other"}, "unreadable"),
                               ({"name": "other"}, "unreadable"), ({"agent": "other"}, "unreadable")]:
                clock.return_value += 11
                inspect.return_value = dict(snap, **new)
                h.pump()
                self.assertEqual(self.port(query)["activity"]["state"], state)
            for work in [{}, *[{"process_work": {"count": n}} for n in (None, -1, True, 1.0, "0", 2**64)]]:
                clock.return_value += 11
                inspect.return_value = dict(snap, activity="idle", **work)
                h.pump()
                self.assertEqual(self.port(query), bare)
            clock.return_value += 121
            self.assertEqual(self.port(query), bare)
            inspect.side_effect = TimeoutError()
            h.pump()
            self.assertEqual(self.port(query)["activity"], dict(state="unreadable", since=clock.return_value,
                                                               sampled=clock.return_value))
            owner.return_value = dict(status="confirmed", active=True, value=9)
            h.pump()
            self.assertEqual(self.port(query), dict(bare, result=9))
        h.revoke()
        self.assertEqual(self.port(query), protocol.refused("inactive"))

    def watching(self, count=1):
        self.review["targets"] = [dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp")])
                                  for _ in range(count)]
        self.review["limit"] = 2 * count + 1
        h = self.install()
        queries = []
        for i in range(count):
            self.start(i)
            row = h.db.execute("SELECT * FROM effects WHERE id=?", (str(i),)).fetchone()
            origin = host._bytes(dict(machine_id=self.machine, name=f"codex/demo/worker{i}",
                                      session_id=host._uuid(), run_id=host._uuid(), conversation_id=host._uuid()))
            h._record(row, "confirmed", origin=origin)
            send = dict(op="send", id=f"job{i}", session=row["handle"], text="hello")
            self.assertEqual(self.port(send), {"status": "unknown"})
            h._record(h.db.execute("SELECT * FROM effects WHERE id=?", (send["id"],)).fetchone(),
                      "confirmed", delivery="submitted", origin=origin)
            queries.append(dict(op="receipt", request=send, activity=1))
            self.assertEqual(self.port(queries[-1]), {"status": "confirmed"})
        return h, queries

    def test_provisional_codex_does_not_read_an_unpinned_conversation_or_report_a_fault(self):
        h, (query,) = self.watching()
        row = h.db.execute("SELECT * FROM effects WHERE op='send'").fetchone()
        origin = dict(json.loads(row["origin"]), conversation_id="")
        with h.db:
            h.db.execute("UPDATE effects SET origin=? WHERE seq=?", (host._bytes(origin), row["seq"]))
        with patch.object(h, "_provider", return_value=dict(status="waiting", active=True)), \
                patch.object(h, "_call") as inspect:
            h.pump()
            inspect.assert_not_called()
            self.assertEqual(self.port(query), {"status": "confirmed"})

    def test_activity_on_older_owner_keeps_identity_checks_and_never_guesses_idle(self):
        h, _ = self.watching()
        row = h.db.execute("SELECT * FROM effects WHERE op='send'").fetchone()
        origin = json.loads(row["origin"])
        snap = dict(origin, schema=1, process_state="running", runtime_state="live",
                    activity="idle", agent="codex")
        for extra, expected in (({}, None), ({"activity": "busy"}, "working"),
                                ({"activity": "busy", "phase": "input"}, "needs_attention"),
                                ({"activity": "busy", "phase": "approval"}, "needs_attention"),
                                ({"activity": "busy", "run_id": "changed"}, "unreadable")):
            with patch.object(h, "_call", side_effect=[host._OwnerCliFailure(), dict(snap, **extra)]) as read:
                self.assertEqual(h._activity(row), expected)
                self.assertEqual([call.args[1] for call in read.call_args_list], [
                    ["inspect", origin["name"], "--summary", "--work-count"],
                    ["inspect", origin["name"], "--summary"]])
        with patch.object(h, "_call", side_effect=TimeoutError()) as read:
            with self.assertRaises(TimeoutError):
                h._activity(row)
            self.assertEqual(read.call_count, 1)

    def test_activity_timeout_does_not_replace_or_refresh_good_evidence(self):
        h, (query,) = self.watching()
        now = int(time.time())
        with patch.object(h, "_provider", return_value=dict(status="waiting", active=True)), \
                patch.object(h, "_activity", side_effect=["working", TimeoutError(), TimeoutError()]), \
                patch.object(host.time, "time", return_value=now) as clock:
            h.pump()
            clock.return_value += 11
            h.pump()
            self.assertEqual(self.port(query)["activity"], dict(state="working", since=now, sampled=now))
            clock.return_value = now + 121
            self.assertEqual(self.port(query), dict(status="confirmed"))
            h.pump()
            self.assertEqual(self.port(query)["activity"]["state"], "unreadable")

    def test_activity_shares_remaining_budget_and_rotates_past_slow_reads(self):
        h, queries = self.watching(6)
        seen = []
        audit = h.audit()
        with patch.object(h, "_provider", return_value=dict(status="waiting", active=True)) as owner, \
                patch.object(host.time, "monotonic", return_value=time.monotonic()) as tick, \
                patch.object(host.time, "time", return_value=int(time.time())) as clock:
            def read(row):
                seen.append(row["id"])
                self.assertEqual(owner.call_count % len(queries), 0)
                self.assertFalse(h.db.in_transaction)
                if len(seen) == 1:
                    self.assertAlmostEqual(h._read_deadline - tick.return_value, 3)
                    tick.return_value += 3
                    raise TimeoutError("offline")
                return "working"

            with patch.object(h, "_activity", side_effect=read):
                h.pump(read_timeout=10, read_budget=0)
                self.assertFalse(seen)
                h.pump(read_timeout=10, read_budget=6)
                self.assertEqual(seen, ["job0"])
                self.assertIsNone(h._read_deadline)
                clock.return_value += 11
                h.pump()
                self.assertEqual(seen, [f"job{i}" for i in range(5)])
                h.pump()
                self.assertEqual(seen[-2:], ["job5", "job0"])
                h.pump()
                self.assertEqual(len(seen), 7)
            self.assertTrue(all(call.args[1] == "receipt" for call in owner.call_args_list))
            self.assertEqual(h.audit(), audit)
            self.assertTrue(all(self.port(q)["activity"]["state"] == "working" for q in queries))

    def test_activity_yields_the_lease_and_discards_an_inspection_after_the_result_or_revoke(self):
        for change in ("result", "replacement", "retired", "revoke", "generation"):
            with self.subTest(change=change):
                self.root = self.root.with_name(change)
                h, (query,) = self.watching()
                with closing(host.Host(self.root, cli=self.cli)) as other:
                    def inspect(machine, args):
                        self.assertFalse(h.db.in_transaction)
                        with other._lock():
                            row = other.db.execute("SELECT * FROM effects WHERE op='send'").fetchone()
                            if change in ("result", "replacement"):
                                other._record(row, "confirmed", result=0)
                            if change == "replacement":
                                port = other.connect(other.generation)
                                send = dict(query["request"], id="next")
                                self.assertEqual(port(send), {"status": "unknown"})
                                next_row = other.db.execute("SELECT * FROM effects WHERE id='next'").fetchone()
                                other._record(next_row, "confirmed", delivery="submitted", origin=row["origin"])
                                self.assertEqual(port(dict(query, request=send)), {"status": "confirmed"})
                            if change == "retired":
                                other._record(row, "refused", problem="result_abandoned")
                            if change == "generation":
                                with other.db:
                                    other.db.execute("UPDATE installation SET generation=?", (host._uuid(),))
                        if change == "revoke":
                            other.revoke()
                        return dict(json.loads(row["origin"]), schema=1, activity="busy", agent="codex",
                                    runtime_state="live", process_state="running")

                    with patch.object(h, "_provider", return_value=dict(status="waiting", active=True)), \
                            patch.object(h, "_call", side_effect=inspect) as read:
                        h.pump()
                        read.assert_called_once()
                    self.assertIsNone(h.db.execute("SELECT state FROM observation").fetchone()[0])
                    self.assertNotIn("activity", self.port(query))

    def test_activity_does_not_publish_over_a_newer_poll_of_the_same_send(self):
        h, (query,) = self.watching()
        waiting = dict(status="waiting", active=True)
        with closing(host.Host(self.root, cli=self.cli)) as other, \
                patch.object(host.time, "time", return_value=int(time.time())) as clock, \
                patch.object(h, "_provider", return_value=waiting), \
                patch.object(other, "_provider", return_value=waiting), \
                patch.object(other, "_activity", return_value="needs_attention"):
            def delayed(row):
                clock.return_value += 11
                other.pump()
                return "working"

            with patch.object(h, "_activity", side_effect=delayed):
                h.pump()
            self.assertEqual(self.port(query)["activity"]["state"], "needs_attention")

    def test_only_a_fresh_operator_precondition_can_refuse_just_the_request(self):
        origin = self.existing()
        h = self.install()
        self.start(0)
        start = h.db.execute("SELECT * FROM effects").fetchone()
        with self.assertRaisesRegex(ValueError, "changed reservation"):
            h._refuse_request(start, problem="private_check")
        h._record(start, "confirmed", origin=host._bytes(origin))

        def reserve(key):
            send = dict(op="send", id=key, session=start["handle"], text="hello")
            self.assertEqual(self.port(send), {"status": "unknown"})
            return send, h.db.execute("SELECT * FROM effects WHERE id=?", (key,)).fetchone()

        request, row = reserve("first")
        h._refuse_request(row, problem="private_check")
        with closing(host.Host(self.root, cli=self.cli)) as reopened:
            port = reopened.connect(reopened.generation)
            self.assertEqual(port(request), protocol.refused("precondition"))
            self.assertEqual(port(dict(op="receipt", request=request)), protocol.refused("precondition"))
            self.assertEqual(port(dict(request, text="changed")), protocol.refused("conflict"))
            self.assertEqual(reopened.audit()[-1]["problem"], "private_check")

        # A run mismatch also has no wire. It must still be a stale receipt.
        request, row = reserve("second")
        with patch.object(h, "_call", return_value=dict(origin, run_id=host._uuid(), activity="idle")), \
                patch.object(h, "_provider", return_value=dict(status="absent", active=True)):
            h.pump()
        self.assertEqual(self.port(dict(op="receipt", request=request)), protocol.refused("stale"))
        with self.assertRaisesRegex(ValueError, "changed reservation"):
            h._refuse_request(row, problem="private_check")

        # A deferred send returns to reserved with an already registered ticket.
        request, row = reserve("third")
        h._record(row, "unknown", wire=b"registered")
        h._record(dict(row, state="unknown"), "reserved", problem="owner_busy")
        current = h.db.execute("SELECT * FROM effects WHERE seq=?", (row["seq"],)).fetchone()
        for unsafe in (row, current):
            with self.assertRaisesRegex(ValueError, "changed reservation"):
                h._refuse_request(unsafe, problem="private_check")
        self.assertEqual(self.port(dict(op="receipt", request=request)), {"status": "unknown"})

    def test_terminal_commands_refused_before_reservation(self):
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed")
        for text in ("   /x", "!echo", "a\x1b[0m", " \t", "\r", "\rhello", "\x85hello"):
            response = self.port(dict(op="send", id="input", session=row["handle"], text=text))
            self.assertEqual(response, protocol.refused("text"))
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

    def test_each_poll_gets_a_new_deadline_and_the_original_action_keeps_its_timeout(self):
        h = self.install()
        self.start(0)
        self.start(1)
        first, _ = h.db.execute("SELECT * FROM effects ORDER BY seq")
        h._record(first, "unknown")
        observed = []

        def call(machine, args, data):
            observed.append((args[2], h._read_deadline is not None))
            if args[2] == "action":
                raise TimeoutError("stalled read")
            return {"status": "refused"}

        with patch.object(h, "_call", call):
            h.pump(read_timeout=10)
        self.assertEqual(observed, [("action", True), ("start", False)])
        self.assertIsNone(h._read_deadline)
        self.assertEqual([r["state"] for r in h.audit()], ["unknown", "refused"])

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


class Interrupts(unittest.TestCase):
    setUp = Operator.setUp
    fake = Operator.fake
    install = Operator.install
    start = Operator.start
    existing = Operator.existing

    HEADER = (b'# zerus-provider: {"id":"fixture.demo","name":"Fixture","api":"provider.session/1",'
              b'"targets":"2","interrupt":"1"}\n')
    WAIT = {"status": "waiting", "active": True}

    def prepare(self, *, grant=True, code=b""):
        self.origin = self.existing()
        if grant:
            self.review["targets"][0]["slots"][0]["interrupt"] = True
        header = self.HEADER.replace(b"fixture.demo", self.review["package"].encode())
        self.program.write_bytes(header + (code or b'def native_step(path, call): return {}'))
        self.review["sha256"] = host._hash(self.program.read_bytes())
        self.api = dict(api="session.owner/1", existingSession=True, interrupt=1, turn=1)
        self.transport.side_effect = lambda argv, data: (
            host._bytes(dict(sessionAuthority=self.api)) if argv[-1] == "--describe" else self.fake(argv, data))

    def setup_send(self, **kwargs):
        self.prepare(**kwargs)
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed", origin=host._bytes(self.origin))
        self.job = dict(op="send", id="job", session=row["handle"], text="please review")
        self.stop = dict(op="interrupt", id="stop", session=row["handle"], expected=self.job["id"])
        self.lookup = dict(op="receipt", request=self.stop)
        self.assertEqual(self.port(self.job), {"status": "unknown"})
        send = h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()
        h._record(send, "confirmed", name=self.origin["name"], origin=host._bytes(self.origin),
                  wire=host._bytes(dict(text="please review")), delivery="submitted")
        self.send = h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()
        self.current = dict(status="current", request=send["request"], turn="b"*64)
        return h

    def submitted(self, h):
        return dict(status="submitted", request=h.audit()[-1]["request"], owner=self.machine,
                    send=self.send["request"], turn=self.current["turn"])

    def test_strict_separate_slot_and_manifest_then_owner_capability_before_enrollment(self):
        for value in (b'1', b'null', b'true', b'"true"', b'"0"', b'"1","interrupt":"1"'):
            with self.assertRaises(ValueError):
                host.Host.session_envelope(self.HEADER.replace(b'"1"', value))
        for spec in (dict(interrupt=1), dict(interrupt=None), dict(interrupt=False),
                     dict(interrupt="1"), dict(agent="claude", interrupt=True)):
            self.review["targets"][0]["slots"][0] = dict(agent="codex", folder="/tmp") | spec
            with self.assertRaisesRegex(ValueError, "invalid launch slot"):
                self.install()
        self.review["targets"][0]["slots"][0].update(agent="codex", interrupt=True)
        with self.assertRaisesRegex(ValueError, "matching session header"):
            self.install()
        self.assertFalse(self.calls)
        self.prepare()
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as h:
            self.assertEqual(json.loads(h.db.execute("SELECT targets FROM installation").fetchone()[0])[0],
                             "session.owner/1+interrupt/1")
            for feature in ("turn", "interrupt"):
                for bad in (None, True, 2, "1"):
                    self.api[feature] = bad
                    with self.assertRaises(host.UnsupportedSettings):
                        h.enroll()
                    self.assertFalse(h.db.execute("SELECT attempted FROM owners").fetchone()[0])
                self.api[feature] = 1
            h.enroll()
            slots = json.loads(h.db.execute("SELECT approval FROM owners").fetchone()[0])["slots"]
            self.assertIs(slots[0]["interrupt"], True)
            self.assertNotIn("interrupt", slots[1])

    def test_legacy_manifest_and_unapproved_slot_never_charge_an_interrupt(self):
        h = self.install()
        attempt = dict(op="interrupt", id="stop", session="b"*32, expected="send")
        self.assertEqual(self.port(attempt), protocol.refused("permission"))
        self.assertFalse(h.audit())
        self.root = self.root.with_name("new")
        h = self.setup_send(grant=False)
        self.assertEqual(self.port(self.stop), protocol.refused("permission"))
        self.assertEqual(len(h.audit()), 2)

    def test_api_opt_in_is_checked_in_the_guest_before_both_dispatch_and_receipt(self):
        for level in ("None", "True", "2", "1"):
            self.root = self.root.with_name(level)
            code = ('API = {"session.interrupt":' + level + '}\n'
                    'def native_step(path, call):\n'
                    '    q = dict(op="interrupt", id="stop", session=path.read_text(), expected="job")\n'
                    '    return dict(before=call(dict(op="receipt", request=q)), stop=call(q))\n')
            h = self.setup_send(code=code.encode())
            h.state_dir.mkdir(mode=0o700)
            (h.state_dir / "checkpoint").write_text(self.stop["session"])
            with closing(host.channel.Worker(h, self.root, h.generation, self.program, False,
                                             session=True, state_dir=h.state_dir)) as worker:
                report = worker.step(h, [], native=True)
            if level == "1":
                self.assertEqual(report, dict(before={"status": "absent"}, stop={"status": "unknown"}))
            else:
                self.assertEqual(report, dict.fromkeys(("before", "stop"), protocol.refused("permission")))
                self.assertEqual(len(h.audit()), 2)

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_independent_guests_decide_when_to_interrupt_on_the_same_host(self):
        deadline = b"""
import json, time
API = {"session.interrupt": 1, "session.events": 1}
def native_step(path, call):
    if time.time() < json.loads(path.read_text())["deadline"]:
        return {"status": "in_time"}
    timer = call({"op": "snapshot"})["sessions"][0]
    return call(dict(op="interrupt", id="late", session=timer["handle"], expected=timer["active"]))
"""
        preview = b"""
import json
API = {"session.interrupt": 1}
def native_step(path, call):
    data = json.loads(path.read_text())
    if data["render"] == data["revision"]:
        return {"status": "current"}
    job = data["job"]
    receipt = call(dict(op="receipt", request=job))
    if receipt != {"status": "confirmed"}:
        return receipt
    return call(dict(op="interrupt", id="obsolete", session=job["session"], expected=job["id"]))
"""
        for package, code, initial, action in (
                ("fixture.timer", deadline, "in_time", "late"),
                ("fixture.preview", preview, "current", "obsolete")):
            with self.subTest(package=package):
                self.root = self.root.with_name(package)
                self.review["package"] = package
                h = self.setup_send(code=code)
                h.state_dir.mkdir(mode=0o700)
                path = h.state_dir / "checkpoint"
                path.write_bytes(host._bytes(dict(deadline=int(time.time()) + 600, render=1, revision=1)))
                self.assertEqual(h.step(), {"status": initial})
                self.assertEqual(len(h.audit()), 2)
                path.write_bytes(host._bytes(dict(deadline=0, render=1, revision=2, job=self.job)))
                self.assertEqual(h.step(), {"status": "unknown"})
                self.assertEqual(h.audit()[-1]["id"], action)
                with patch.object(h, "_provider", side_effect=[self.WAIT, self.current, self.submitted(h)]), \
                        patch.object(host.session_events, "pump"):
                    h.pump()
                self.assertEqual(h.step(), {"status": "confirmed"})
                self.assertEqual(len(h.audit()), 3)
                h.revoke()
                with self.assertRaisesRegex(ValueError, "inactive"):
                    h.step()

    def test_only_the_exact_submitted_send_is_eligible_for_one_operation(self):
        h = self.setup_send()
        for bad in (dict(session="a"*32), dict(expected="0"), dict(expected="later")):
            self.assertEqual(self.port(dict(self.stop, **bad)), protocol.refused("stale"))
        for key, value in (("generation", host._uuid()), ("program_digest", "e"*64), ("result", 0),
                           ("state", "unknown"), ("delivery", "unknown"), ("wire_digest", "d"*64),
                           ("body", b"[]"), ("origin", b"{"),
                           ("origin", host._bytes(dict(self.origin, conversation_id="")))):
            with h.db:
                h.db.execute("UPDATE effects SET " + key + "=? WHERE id='job'", (value,))
            self.assertEqual(self.port(self.stop), protocol.refused("stale"))
            with h.db:
                h.db.execute("UPDATE effects SET " + key + "=? WHERE id='job'", (self.send[key],))
        self.assertEqual(self.port(self.lookup), {"status": "absent"})
        self.assertEqual(len(h.audit()), 2)
        with h.db:
            h.db.execute("UPDATE installation SET budget=0")
        self.assertEqual(self.port(self.stop), protocol.refused("limit"))
        with h.db:
            h.db.execute("UPDATE installation SET budget=1")
        self.assertEqual(self.port(self.stop), {"status": "unknown"})
        self.assertEqual(self.port(self.stop), {"status": "unknown"})
        self.assertEqual(self.port(dict(self.stop, id="second")), protocol.refused("stale"))
        self.assertEqual(self.port(dict(self.stop, expected="other")), protocol.refused("conflict"))
        self.assertEqual(len(h.audit()), 3)
        self.assertEqual(h.db.execute("SELECT budget FROM installation").fetchone()[0], 0)

    def test_submission_is_one_event_and_leaves_result_and_handle_independent(self):
        h = self.setup_send()
        self.port(dict(op="events", after=0))
        self.port(self.stop)
        entry = h.db.execute("SELECT * FROM effects WHERE id='stop'").fetchone()
        def owner(machine, method, body):
            self.assertEqual(machine, self.machine)
            if method == "receipt":
                return self.WAIT
            if method == "turn":
                self.assertEqual(body, dict(h._lookup(machine, self.send), owner=machine,
                                            origin=self.origin, target=self.targets[0], slot=0))
                with h._lock():
                    self.assertFalse(h.db.in_transaction)
                return self.current
            self.assertEqual(method, "interrupt")
            expected = host._bytes(dict(send=self.send["request"], input_sha256=host._hash(self.send["body"]),
                                        turn=self.current["turn"]))
            self.assertEqual(body, dict(h._action(machine, entry), origin=self.origin, wire=expected.decode()))
            self.assertFalse(h.db.in_transaction)
            self.assertEqual(h.audit()[-1]["state"], "unknown")
            self.assertEqual(h.audit()[-1]["wire_digest"], host._hash(expected))
            return self.submitted(h)
        with patch.object(h, "_provider", side_effect=owner), patch.object(host.session_events, "pump"):
            h.pump()
        self.assertEqual(self.port(self.lookup), {"status": "confirmed"})
        self.assertEqual(self.port(self.stop), {"status": "confirmed"})
        self.assertEqual(self.port(dict(self.stop, id="second")), protocol.refused("stale"))
        self.assertEqual(self.port(dict(op="receipt", request=self.job)), {"status": "confirmed"})
        self.assertEqual(self.port(dict(op="snapshot"))["sessions"][0]["active"], "job")
        self.assertEqual(self.port(dict(op="events", after=0))["events"], [
            dict(seq=1, kind="interrupt", session=self.stop["session"], id="stop")])
        self.assertEqual(self.port(dict(self.job, id="later")), protocol.refused("busy"))
        with patch.object(h, "_provider", return_value=dict(status="confirmed", active=True, value=0)), \
                patch.object(host.session_events, "pump"):
            h.pump()
        self.assertEqual(self.port(dict(op="receipt", request=self.job)), dict(status="confirmed", result=0))
        self.assertEqual([e["kind"] for e in self.port(dict(op="events", after=0))["events"]],
                         ["interrupt", "result"])

    def test_lost_reply_allows_only_exact_lookup_and_blocks_rotation_until_settled(self):
        h = self.setup_send()
        self.port(self.stop)
        receipt = self.submitted(h)
        with patch.object(h, "_provider", side_effect=[self.WAIT, self.current, TimeoutError()]):
            h.pump()
        h.close()
        with closing(host.Host(self.root, cli=self.cli)) as h:
            self.port = h.connect(h.generation)
            answer = dict(status="confirmed", active=True, value=42)
            with patch.object(h, "_provider", side_effect=[answer, {"status": "absent"}]) as owner:
                h.pump()
            self.assertEqual([c.args[1] for c in owner.call_args_list], ["receipt", "action"])
            self.assertEqual(self.port(dict(self.job, id="later")), protocol.refused("busy"))
            self.program.write_text(self.program.read_text() + "\n# upgrade\n")
            self.assertEqual(host.session_update.upgrade(h, self.program, host._hash(self.program.read_bytes())),
                             "pending")
            for wrong in (dict(status="unknown"), dict(receipt, send=host._uuid()), dict(receipt, extra=1),
                          dict(receipt, owner=host._uuid()), dict(receipt, request=host._uuid()),
                          dict(receipt, turn="a"*64), dict(status="busy", owner=self.machine, request=receipt["request"])):
                with patch.object(h, "_provider", return_value=wrong) as owner:
                    h.pump()
                    entry = h.db.execute("SELECT * FROM effects WHERE id='stop'").fetchone()
                    owner.assert_called_once_with(self.machine, "action", h._lookup(self.machine, entry))
                self.assertEqual(self.port(self.lookup), {"status": "unknown"})
                self.assertEqual(host.session_update.resume(h), "pending")
            with patch.object(h, "_provider", return_value=receipt):
                h.pump()
            self.assertEqual(host.session_update.resume(h), "active")
            self.assertEqual(self.port(self.lookup), protocol.refused("inactive"))
            self.assertEqual(h.connect(h.generation)(self.lookup), {"status": "confirmed"})
            self.assertEqual(host.session_update.rollback(h, self.review["sha256"]), "active")
            self.assertEqual(h.connect(h.generation)(self.lookup), {"status": "confirmed"})
            self.program.write_bytes(b'def native_step(path, call): return {}')
            with self.assertRaisesRegex(host.channel.ProtocolError, "fresh installation"):
                host.session_update.upgrade(h, self.program, host._hash(self.program.read_bytes()))

    def test_result_or_revocation_during_observation_prevents_dispatch(self):
        for change in ("result", "revoke"):
            self.root = self.root.with_name(change)
            h = self.setup_send()
            self.port(self.stop)
            def settle(machine, method, body):
                if method == "receipt":
                    return self.WAIT
                self.assertEqual(method, "turn")
                with closing(host.Host(self.root, cli=self.cli)) as other:
                    if change == "result":
                        with other._lock():
                            other._record(self.send, "confirmed", result=9)
                    else:
                        other.revoke()
                return self.current
            with patch.object(h, "_provider", side_effect=settle):
                if change == "result":
                    h.pump()
                    self.assertEqual(self.port(self.lookup), protocol.refused("stale"))
                else:
                    with self.assertRaisesRegex(ValueError, "inactive"):
                        h.pump()
                    self.assertEqual(self.port(self.stop), protocol.refused("inactive"))
                self.assertIsNone(h.audit()[-1]["wire_digest"])

    def test_preflight_failure_and_busy_are_terminal_for_the_original_send(self):
        for failure in ("unproven", "timeout", "wrong", "busy", "refused"):
            self.root = self.root.with_name(failure)
            h = self.setup_send()
            self.port(self.stop)
            busy = dict(status="busy", request=h.audit()[-1]["request"], owner=self.machine)
            replies = {"unproven": [dict(status="unproven", request=self.send["request"])],
                       "timeout": [TimeoutError()], "wrong": [dict(self.current, request="another")],
                       "busy": [self.current, busy], "refused": [self.current, {"status": "refused"}]}[failure]
            with patch.object(h, "_provider", side_effect=[self.WAIT, *replies, self.WAIT]):
                h.pump()
                h.pump()
            self.assertEqual(self.port(self.lookup), protocol.refused("stale"))
            self.assertEqual(self.port(dict(self.stop, id="another")), protocol.refused("stale"))
            self.assertEqual(self.port(dict(op="receipt", request=self.job)), {"status": "confirmed"})

    def test_sixty_four_pending_jobs_cannot_hide_a_later_interrupt(self):
        self.prepare()
        self.program.write_bytes(self.program.read_bytes().replace(b'"targets":"2"', b'"targets":"16"'))
        self.review.update(limit=129, sha256=host._hash(self.program.read_bytes()), targets=[
            dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp", interrupt=True)]*4)
            for _ in range(16)])
        self.api["maxTargets"] = 16
        h = self.install()
        for i in range(64):
            self.port(dict(op="start", id=f"s{i}", target=self.targets[i//4]))
            start = h.db.execute("SELECT * FROM effects WHERE id=?", (f"s{i}",)).fetchone()
            origin = host._bytes(dict(self.origin, launch_id=start["request"], session_id=host._uuid()))
            h._record(start, "confirmed", origin=origin)
            self.port(dict(op="send", id=f"j{i}", session=start["handle"], text="job"))
            send = h.db.execute("SELECT * FROM effects WHERE id=?", (f"j{i}",)).fetchone()
            h._record(send, "confirmed", origin=origin, wire=b"job", delivery="submitted")
        stop = dict(op="interrupt", id="last", session=send["handle"], expected=send["id"])
        self.assertEqual(self.port(stop), {"status": "unknown"})
        turn = dict(status="current", request=send["request"], turn="e"*64)
        reply = dict(status="submitted", owner=self.machine, send=send["request"], turn=turn["turn"],
                     request=h.audit(after=128)[0]["request"])
        with patch.object(h, "_provider", side_effect=[self.WAIT]*64+[turn, reply]):
            h.pump()
        self.assertEqual(self.port(dict(op="receipt", request=stop)), {"status": "confirmed"})
