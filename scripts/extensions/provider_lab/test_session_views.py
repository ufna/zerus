"""An ordinary-session installation owns the state displayed in the desktop."""
from contextlib import ExitStack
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


class Installation(unittest.TestCase):
    source = PROGRAM
    targets = slots = 1

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.machine = str(uuid.uuid4())
        self.program = self.root / "example.py"
        self.program.write_text(self.source)
        def fake(args, data):
            if args[-1] == "version":
                return b"hgs"
            if args[-1] == "--describe":
                return session_host._bytes(dict(sessionAuthority=dict(
                    api="session.owner/1", existingSession=True, existingAgents=["codex", "claude", "kimi"])))
            if args[-2] == "authorize":
                grant = dict(owner=self.machine, key=json.loads(data)["key"], grant=str(uuid.uuid4()))
                return session_host._bytes(grant)
            if args[-2] == "revoke":
                return b'{"status":"revoked"}'
            raise AssertionError("no other effects")
        runner = patch.object(session_host.Host, "_run", side_effect=fake)
        runner.start()
        self.addCleanup(runner.stop)
        self.digest = sha256(self.program.read_bytes()).hexdigest()
        target = dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp")] * self.slots)
        self.review = dict(package="fixture.panels", project=str(uuid.uuid4()), sha256=self.digest,
                           expires=int(time.time()) + 600, limit=self.targets * self.slots,
                           targets=[target] * self.targets)
        self.host = session_host.Host.install(self.root / "app", self.program, self.review, cli="/opt/example/hgs")
        self.addCleanup(self.host.close)
        self.service = session_views.SessionViews([self.host])
        self.page = dict(provider="fixture.panels", surface="page", selection=None)
        self.tab = dict(self.page, surface="tab", selection="2"*32)
        self.groups = dict(provider="fixture.panels", op="groups")


@unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
class Panels(Installation):

    def offer(self, context):
        snapshot = self.service.request(dict(context, op="view"))
        return dict(context, op="command", id="edit", token=snapshot["token"])

    def test_unsupported_groups_leave_offers_usable(self):
        offer = self.offer(self.page)
        empty = {"generation": self.host.generation, "groups": []}
        self.assertEqual(self.service.request(self.groups), empty)
        with patch.object(session_views._Display, "invoke") as invoke:
            self.assertEqual(self.service.request(self.groups), empty)
            self.assertEqual(self.service.request(dict(self.groups, notices="1")), empty)
            invoke.assert_not_called()
        self.assertEqual(self.service.request(offer), {"status": "applied"})
        self.host.revoke()
        self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})

    def test_register_waits_for_a_cycle_and_observes_revocation_before_open(self):
        with ExitStack() as lease:
            lease.enter_context(self.host._lock())

            def finish_cycle(_seconds):
                lease.close()
                self.host.revoke()

            with patch.object(session_host, "time", wraps=time) as clock:
                clock.sleep.side_effect = finish_cycle
                with self.assertRaisesRegex(channel.ProtocolError, "inactive installation"):
                    session_views.SessionViews([self.host])
                clock.sleep.assert_called_once()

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

    def test_lookup_only_requires_the_reviewed_admission_even_after_rollback(self):
        key = uuid.uuid4().hex
        with patch.object(channel.Worker, "invoke", side_effect=AssertionError):
            for guest in (None, "", uuid.uuid4().hex):
                with self.assertRaises(ValueError):
                    self.host.notify(key, "sample", lookup_guest=guest)
        self.assertFalse(self.host._has("notifications"))
        with patch.object(channel.Worker, "invoke", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.host.notify(key, "sample")
        guest, = self.host.db.execute("SELECT guest FROM notifications WHERE request=?", (key,)).fetchone()
        with patch.object(channel.Worker, "invoke", side_effect=AssertionError):
            for request, value, pin in ((key, "sample", uuid.uuid4().hex), (key, "other", guest),
                                        (uuid.uuid4().hex, "sample", guest)):
                with self.assertRaises(ValueError):
                    self.host.notify(request, value, lookup_guest=pin)
        self.assertTrue(self.host.unsettled())
        with patch.object(channel.Worker, "invoke", return_value={"status": "absent"}) as calls:
            for _ in range(2):
                self.assertEqual(self.host.notify(key, "sample", lookup_guest=guest), {"status": "refused"})
            calls.assert_called_once_with(self.host, "outcome", {"request": guest})
        self.assertFalse(self.host.unsettled())
        with self.host.db:
            self.host.db.execute("DELETE FROM notifications WHERE request=?", (key,))
        with patch.object(channel.Worker, "invoke", side_effect=AssertionError), self.assertRaises(ValueError):
            self.host.notify(key, "sample", lookup_guest=guest)
        self.assertFalse(self.host.unsettled())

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
            other = self.offer(self.tab)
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
            self.assertEqual(self.service.request(other), {"status": "stale"})
            expected = "applied" if committed else "refused"
            outcome = dict(self.page, op="outcome", token=req["token"])
            for _ in range(2):
                self.assertEqual(self.service.request(outcome), {"status": expected})
            self.assertEqual(self.service.request(other), {"status": "stale"})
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


@unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
class ReadOnlyGroups(Installation):
    source = '''
import errno
from pathlib import Path
def probe(path):
    try:
        path.write_text("changed")
    except OSError as error:
        assert error.errno == errno.EROFS
    else:
        raise AssertionError("writable group checkpoint")
probe(Path("checkpoint"))
API = {"groups": 1}
def groups(path, event):
    probe(path)
    probe(path.with_name("sidecar"))
    if event:
        assert event == {"features": ["notices/1"]}
        return {"groups": [], "notices": ["Probe overdue"]}
    return {"groups": []}
'''

    def test_notice_hint_reaches_only_exact_opt_ins_on_the_read_only_mount(self):
        query = dict(self.groups, notices="1")
        self.assertEqual(self.service.request(query), dict(generation=self.host.generation, groups=[]))
        for version in (True, "1", 1.0, 2, 1):
            self.program.write_text(self.source + f"\nAPI['notices'] = {version!r}")
            digest = sha256(self.program.read_bytes()).hexdigest()
            self.assertEqual(session_update.upgrade(self.host, self.program, digest), "active")
            service = session_views.SessionViews([self.host])
            legacy = dict(generation=self.host.generation, groups=[])
            with self.subTest(version=version), patch.object(session_host.Host, "connect") as port, \
                    patch.object(session_host.Host, "_run") as cli:
                self.assertEqual(service.request(self.groups), legacy)
                expected = dict(legacy, notices=["Probe overdue"]) if type(version) is int and version == 1 else legacy
                self.assertEqual(service.request(query), expected)
                port.assert_not_called()
                cli.assert_not_called()
                self.assertFalse(self.host._has("view_tickets"))
        self.assertFalse(self.host.audit())

    def test_import_and_method_cannot_initialize_or_modify_state(self):
        state = self.host.state_dir
        empty = dict(generation=self.host.generation, groups=[])
        self.assertEqual(self.service.request(self.groups), empty)
        self.assertFalse(state.exists())
        state.mkdir()
        checkpoint = state / "checkpoint"
        checkpoint.write_text("saved")
        self.assertEqual(self.service.request(self.groups), empty)
        self.assertEqual(checkpoint.read_text(), "saved")
        self.assertEqual(list(state.iterdir()), [checkpoint])
        self.program.write_text(self.source.replace('API = {"groups": 1}', 'API = {}'))
        digest = sha256(self.program.read_bytes()).hexdigest()
        self.assertEqual(session_update.upgrade(self.host, self.program, digest), "active")
        service = session_views.SessionViews([self.host])
        self.assertEqual(service.request(self.groups), dict(generation=self.host.generation, groups=[]))
        self.assertEqual((self.host.state_dir / "checkpoint").read_text(), "saved")


class Groups(Installation):
    targets = slots = 8
    source = PROGRAM + '''
API["groups"] = 1
def groups(path, event):
    assert event == {}
    state = _load(path)
    return {k: state[k] for k in ("groups", "memberTabs") if k in state}
'''

    def start(self, n=0):
        target = list(self.host.targets)[n // self.slots]
        port = self.host.connect(self.host.generation)
        effect = dict(op="start", id=str(n), target=target)
        self.assertEqual(port(effect), {"status": "unknown"})
        row = self.host.db.execute("SELECT * FROM effects WHERE id=?", (str(n),)).fetchone()
        origin = dict(machine_id=self.machine, launch_id=row["request"], run_id=str(uuid.uuid4()),
                      conversation_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()),
                      name=f"codex/private/{n}", fingerprint="a"*64)
        owner = [dict(status="started", name=origin["name"], request=row["request"], owner=self.machine,
                      run_id=origin["run_id"], session_id=origin["session_id"]),
                 dict(origin, cwd="/tmp", agent="codex", activity="idle"), origin]
        with patch.object(self.host, "_call", side_effect=owner):
            self.host.pump()
            self.host.pump()
        handle = port(dict(op="receipt", request=effect))["session"]
        return dict(handle=handle, label=f"Member {n}", primary=False), origin

    def project(self, report, *, notices=False):
        with patch.object(session_views._Display, "invoke", return_value=report) as invoke:
            hint = {"notices": "1"} if notices else {}
            result = self.service.request(dict(self.groups, **hint))
            invoke.assert_called_once_with(self.host.generation, "groups", hint)
            return result

    def test_notices_are_optional_distinct_from_clear_and_cannot_grant_a_tab(self):
        empty = dict(generation=self.host.generation, groups=[])
        self.assertEqual(self.project(dict(groups=[]), notices=True), empty)
        self.assertEqual(self.project(dict(groups=[], notices=[]), notices=True), dict(empty, notices=[]))
        member, _ = self.start()
        group = dict(id="g", label="Project", members=[member])
        report = dict(groups=[group], memberTabs=1)
        expected = self.project(report)
        labels = ["Review pending", "Проверка"]
        self.assertEqual(self.project(dict(report, notices=labels), notices=True),
                         dict(expected, notices=labels))
        with self.assertRaises(channel.ProtocolError):
            self.project(dict(report, notices=labels))
        with self.assertRaises(channel.ProtocolError):
            forged = dict(group, members=[dict(member, handle=uuid.uuid4().hex)])
            self.project(dict(groups=[forged], notices=labels), notices=True)

    def test_notice_report_is_all_or_nothing(self):
        bad = [None, "x", {}, [None], [["x"]], [{"label": "x"}], ["x", "x"], list("123456789")]
        bad.extend(["ok", label] for label in ("", " pad", "x ", "a\x00b", "a\u202eb", "a\ud800b", "🌱"*97))
        for labels in bad:
            with self.subTest(labels=labels), self.assertRaises(channel.ProtocolError):
                self.project(dict(groups=[], notices=labels), notices=True)
        for report in (dict(notices=[]), dict(groups=[], notices=[], action="start")):
            with self.assertRaises(channel.ProtocolError):
                self.project(report, notices=True)

    def attached_pair(self, agent, conversation):
        chosen = dict(machine_id=self.machine, launch_id=str(uuid.uuid4()), session_id=str(uuid.uuid4()),
                      run_id=str(uuid.uuid4()), conversation_id=conversation, fingerprint="f"*64,
                      name=f"{agent}/project/chosen")
        target = dict(machine=self.machine, slots=[dict(agent="codex", folder="/tmp"),
                                                  dict(agent=agent, folder="/tmp", existing=chosen)])
        self.host = session_host.Host.install(self.root / "attached", self.program,
                                              dict(self.review, targets=[target]), cli=self.host.cli)
        self.addCleanup(self.host.close)
        self.service = session_views.SessionViews([self.host])
        first, _ = self.start()
        port = self.host.connect(self.host.generation)
        effect = dict(op="start", id="chosen", target=next(iter(self.host.targets)))
        self.assertEqual(port(effect), {"status": "unknown"})
        admission = self.host.audit()[1]["request"]
        receipt = dict(status="attached", owner=self.machine, request=admission, origin=chosen)
        with patch.object(self.host, "_provider", return_value=receipt):
            self.host.pump()
        handle = port(effect)["session"]
        member = dict(handle=handle, label="Existing", primary=True)
        report = dict(groups=[dict(id="pair", label="Pair", members=[first, member])], memberTabs=1)
        return chosen, admission, handle, report

    def test_attachment_projects_the_original_launch_only_with_the_full_approved_origin(self):
        chosen, admission, handle, report = self.attached_pair("claude", str(uuid.uuid4()))
        projected = self.project(report)["groups"][0]["members"][1]
        self.assertEqual(projected["launch"], chosen["launch_id"])
        self.assertNotEqual(projected["launch"], admission)
        self.assertRegex(projected["selection"], r"^member\.[0-9a-f]{32}$")
        for secret in (chosen["name"], chosen["fingerprint"], chosen["session_id"], handle):
            self.assertNotIn(secret, json.dumps(projected))
        for key in chosen:
            changed = dict(chosen, **{key: admission})
            with self.host.db:
                self.host.db.execute("UPDATE effects SET origin=? WHERE handle=?", (session_host._bytes(changed), handle))
            with self.subTest(key=key), self.assertRaises(channel.ProtocolError):
                self.project(report)

    def test_mixed_group_preserves_kimi_id_and_retires_stale_tab(self):
        chosen, _, handle, report = self.attached_pair("kimi", "session_" + str(uuid.uuid4()))
        snapshot = self.project(dict(report, notices=["Ready"]), notices=True)
        self.assertEqual(snapshot["notices"], ["Ready"])
        first, attached = snapshot["groups"][0]["members"]
        self.assertEqual(attached["conversation"], chosen["conversation_id"])
        self.assertNotEqual(first["selection"], attached["selection"])
        tab = dict(self.tab, selection=attached["selection"])
        view = dict(revision=1, title="Example", rows=[], actions=[dict(id="edit", label="Edit")])
        group, = report["groups"]
        changed = dict(report, groups=[dict(group, members=group["members"][:1])])
        with patch.object(session_views._Display, "invoke", side_effect=[report, view, changed]) as invoke:
            offer = self.service.request(dict(tab, op="view"))
            self.assertEqual(invoke.call_args.args[2]["member"], handle)
            command = dict(tab, op="command", id="edit", token=offer["token"])
            self.assertEqual(self.service.request(command), {"status": "stale"})
            self.assertEqual([call.args[1] for call in invoke.call_args_list], ["groups", "view", "groups"])
        slot = next(iter(self.host.targets.values()))["slots"][1]
        with patch.dict(slot, agent="claude"), self.assertRaises(channel.ProtocolError):
            session_views._member_origin(self.host, handle)

    def test_selections_bind_the_start_and_group_but_not_its_presentation(self):
        a, origin = self.start()
        b, _ = self.start(1)
        group = dict(id="g", label="Project", members=[a, b])
        report = dict(groups=[group], memberTabs=1)
        projection = self.project(report)
        self.assertEqual(set(projection), {"generation", "groups"})
        first, second = projection["groups"][0]["members"]
        selection = first["selection"]
        self.assertRegex(selection, r"^member\.[0-9a-f]{32}$")
        self.assertNotEqual(second["selection"], selection)
        for member in (a, b):
            self.assertNotIn(member["handle"], json.dumps(projection))

        def select(item):
            return self.project(dict(groups=[item], memberTabs=1))["groups"][0]["members"][0]["selection"]
        self.assertEqual(select(dict(group, label="Renamed", members=[dict(a, primary=True)])), selection)
        self.assertNotEqual(select(dict(group, id="moved")), selection)
        with self.host.db:
            self.host.db.execute("UPDATE effects SET origin=? WHERE handle=?",
                                 (session_host._bytes(dict(origin, run_id=str(uuid.uuid4()))), a["handle"]))
        self.assertNotEqual(select(group), selection)
        for value in (True, False, 0, 2, 1.0, "1", None):
            with self.subTest(value=value), self.assertRaises(channel.ProtocolError):
                self.project(dict(report, memberTabs=value))

    def test_forged_and_stale_tabs_never_admit_member_commands(self):
        a, _ = self.start()
        b, _ = self.start(1)
        group = dict(id="g", label="Project", members=[a, b])
        report = dict(groups=[group], memberTabs=1)
        first, second = self.project(report)["groups"][0]["members"]
        tab = dict(self.tab, selection=first["selection"])
        view = dict(revision=1, title="Example", rows=[], actions=[dict(id="edit", label="Edit")])
        for bad in (dict(tab, surface="page"), dict(tab, member=a["handle"]),
                    dict(tab, selection="member." + "A"*32), dict(tab, selection="member." + "a"*31)):
            with patch.object(session_views._Display, "invoke") as invoke:
                with self.assertRaises(channel.ProtocolError):
                    self.service.request(dict(bad, op="view"))
                invoke.assert_not_called()
        with patch.object(session_views._Display, "invoke", return_value=report) as invoke:
            with self.assertRaises(channel.ProtocolError):
                self.service.request(dict(tab, op="view", selection="member." + a["handle"]))
            invoke.assert_called_once_with(self.host.generation, "groups", {})

        def offer():
            with patch.object(session_views._Display, "invoke", side_effect=[report, view]):
                snapshot = self.service.request(dict(tab, op="view"))
            return dict(tab, op="command", id="edit", token=snapshot["token"])

        for changed in (dict(groups=[]), dict(groups=[group]), dict(report, groups=[dict(group, id="moved")]),
                        dict(report, groups=[dict(group, members=[b])])):
            req = offer()
            with patch.object(session_views._Display, "invoke", return_value=changed) as invoke:
                for selection in (second["selection"], tab["selection"][7:]):
                    self.assertEqual(self.service.request(dict(req, selection=selection)), {"status": "stale"})
                invoke.assert_not_called()
                self.assertEqual(self.service.request(req), {"status": "stale"})
                invoke.assert_called_once_with(self.host.generation, "groups", {})
            with patch.object(session_views._Display, "invoke", return_value=report) as invoke:
                self.assertEqual(self.service.request(req), {"status": "stale"})
                invoke.assert_not_called()
        req = offer()
        with patch.object(session_views._Display, "invoke", side_effect=[report, view, dict(groups=[])]) as invoke:
            self.assertEqual(self.service.request(req), {"status": "stale"})
            self.assertEqual([call.args[1] for call in invoke.call_args_list], ["groups", "view", "groups"])
        req = offer()
        with patch.object(session_views._Display, "invoke", side_effect=[report, dict(view, revision=2)]):
            self.assertEqual(self.service.request(req), {"status": "stale"})
        with patch.object(session_views._Display, "invoke") as invoke:
            self.assertEqual(self.service.request(req), {"status": "stale"})
            invoke.assert_not_called()
        self.assertFalse(self.host.unsettled())

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_member_event_and_lost_command_recovery_through_removal_and_upgrade(self):
        a, _ = self.start()
        group = dict(id="g", label="Project", members=[a])
        self.host.state_dir.mkdir()
        checkpoint = self.host.state_dir / "checkpoint"
        checkpoint.write_text(json.dumps(dict(groups=[group], memberTabs=1)))
        selection = self.service.request(self.groups)["groups"][0]["members"][0]["selection"]
        tab = dict(self.tab, selection=selection)
        observed = []
        invoke = channel.Worker.invoke

        def lose(worker, owner, method, event):
            observed.append((method, event))
            result = invoke(worker, owner, method, event)
            if method == "command":
                raise TimeoutError
            return result

        with patch.object(channel.Worker, "invoke", lose):
            snapshot = self.service.request(dict(tab, op="view"))
            key = snapshot["token"]
            command = dict(tab, op="command", token=key, id="edit")
            with self.assertRaises(TimeoutError):
                self.service.request(command)
            context = dict(surface="tab", selection=selection[7:], member=a["handle"])
            self.assertEqual(observed, [("groups", {}), ("view", context),
                                        ("groups", {}), ("view", context), ("groups", {}),
                                        ("command", dict(context, revision=3, request=key, id="edit"))])
            self.assertTrue(self.host.unsettled())
            state = json.loads(checkpoint.read_text())
            checkpoint.write_text(json.dumps(dict(state, groups=[])))
            pending = self.service.request(dict(self.page, op="view"))["unresolved"]
            self.assertEqual(pending, dict(surface="tab", selection=selection, token=key))
            outcome = dict(tab, op="outcome", token=key)
            observed.clear()
            self.assertEqual(self.service.request(dict(outcome, selection=selection[7:])), {"status": "unknown"})
            self.assertEqual(self.service.request(outcome), {"status": "applied"})
            self.assertEqual(observed, [("outcome", {"request": key})])
        self.assertFalse(self.host.unsettled())
        checkpoint.write_text(json.dumps(state))
        self.program.write_text(self.source + "\n# compatible update")
        digest = sha256(self.program.read_bytes()).hexdigest()
        self.assertEqual(session_update.upgrade(self.host, self.program, digest), "active")
        service = session_views.SessionViews([self.host])
        with patch.object(channel.Worker, "invoke") as guest:
            self.assertEqual(service.request(outcome), {"status": "applied"})
            self.assertEqual(service.request(command), {"status": "stale"})
            guest.assert_not_called()
        self.assertNotEqual(service.request(self.groups)["groups"][0]["members"][0]["selection"], selection)
        with self.assertRaises(channel.ProtocolError):
            service.request(dict(tab, op="view"))

    @unittest.skipUnless(os.environ.get("ZERUS_LAB_BWRAP") == "1", "opt-in Linux mounts")
    def test_isolated_guest_order_and_handles_across_upgrade_and_rollback(self):
        first, a = self.start()
        second, b = self.start(1)
        group = dict(id="g", label="Project", members=[second, dict(first, primary=True)])
        self.host.state_dir.mkdir()
        (self.host.state_dir / "checkpoint").write_text(json.dumps({"groups": [group]}))
        expected = dict(group, members=[
            dict(label="Member 1", primary=False, machine=self.machine, launch=b["launch_id"],
                 run=b["run_id"], conversation=b["conversation_id"]),
            dict(label="Member 0", primary=True, machine=self.machine, launch=a["launch_id"],
                 run=a["run_id"], conversation=a["conversation_id"])])
        self.program.write_text(self.source + "\n# compatible update")
        digest = sha256(self.program.read_bytes()).hexdigest()
        for transition in ("install", "upgrade", "rollback"):
            if transition == "upgrade":
                self.assertEqual(session_update.upgrade(self.host, self.program, digest), "active")
            elif transition == "rollback":
                self.assertEqual(session_update.rollback(self.host, self.digest), "active")
            if transition != "install":
                self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})
                self.service = session_views.SessionViews([self.host])
            with self.subTest(transition=transition), patch.object(session_host.Host, "_run") as cli, \
                    patch.object(session_host.Host, "connect") as port:
                self.assertEqual(self.service.request(self.groups),
                                 dict(generation=self.host.generation, groups=[expected]))
                cli.assert_not_called()
                port.assert_not_called()
                self.assertFalse(self.host._has("view_tickets"))
        self.assertEqual([r["op"] for r in self.host.audit()], ["start", "start"])

    def test_valid_boundaries_and_whole_report_limits(self):
        self.assertEqual(self.project({"groups": []}), dict(generation=self.host.generation, groups=[]))
        label = "🌱" * 64
        members = [dict(self.start(n)[0], label=label) for n in range(64)]
        groups = [dict(id=str(n), label=label, members=members[n:n+4]) for n in range(0, 64, 4)]
        result = self.project(dict(groups=groups, memberTabs=1))
        notices = ["🌱" * 95 + str(i) for i in range(8)]
        combined = self.project(dict(groups=groups, memberTabs=1, notices=notices), notices=True)
        self.assertEqual(combined, dict(result, notices=notices))
        self.assertLess(len(json.dumps(combined, ensure_ascii=False).encode()), channel.VIEW_BYTES)
        self.assertEqual([g["id"] for g in result["groups"]], [g["id"] for g in groups])
        self.assertEqual(sum(len(g["members"]) for g in result["groups"]), 64)
        self.assertLess(len(json.dumps(result, ensure_ascii=False).encode()), channel.VIEW_BYTES)
        with self.assertRaises(channel.ProtocolError):
            self.project({"groups": [dict(id=str(n), label=label, members=[members[n]]) for n in range(17)]})
        extra = dict(members[0], handle=uuid.uuid4().hex)
        with patch.object(session_views, "_member_origin", return_value={}), self.assertRaises(channel.ProtocolError):
            self.project({"groups": [dict(groups[0], members=members), dict(groups[1], members=[extra])]})

    def test_invalid_claims_reject_the_whole_projection(self):
        a, _ = self.start()
        b, _ = self.start(1)
        group = dict(id="g", label="Project", members=[a])
        invalid = [None, {}, {"groups": {}}, dict(groups=[], token="x")]
        invalid.extend(dict(groups=[bad]) for bad in (
            None, {}, dict(group, id="BAD"), dict(group, path="/tmp"), dict(group, members=[]),
            dict(group, members=[a, a]), dict(group, members=[dict(a, primary=True), dict(b, primary=True)])))
        invalid.extend([dict(groups=[group, dict(group, members=[b])]),
                        dict(groups=[group, dict(group, id="second")])])
        for label in ("", " padded", "x ", "a\x00b", "a\u202eb", "a\ud800b", "🌱"*65, 12):
            invalid.append(dict(groups=[dict(group, label=label)]))
            invalid.append(dict(groups=[dict(group, members=[dict(a, label=label)])]))
        for bad in (None, {}, dict(a, machine=self.machine), dict(a, primary=1), dict(a, primary=None),
                    dict(a, handle="A"*32), dict(a, handle="f"*31), dict(a, handle="f"*32)):
            invalid.append(dict(groups=[dict(group, members=[b, bad])]))
        for report in invalid:
            with self.subTest(report=report), self.assertRaises(channel.ProtocolError):
                self.project(report)

    def test_only_confirmed_bound_start_can_resolve_a_handle(self):
        member, origin = self.start()
        report = {"groups": [dict(id="g", label="Project", members=[member])]}
        damaged = [None, b"{", b"[]", b"{}", b'{"a":1,"a":2}']
        for key in ("machine_id", "launch_id", "run_id", "conversation_id"):
            damaged.append(session_host._bytes(dict(origin, **{key: str(uuid.UUID(int=0))})))
        damaged.extend(session_host._bytes(dict(origin, **change)) for change in (
            dict(machine_id=str(uuid.uuid4())), dict(launch_id=str(uuid.uuid4())),
            dict(run_id=uuid.uuid4().hex), dict(conversation_id=42),
            dict(conversation_id="session_" + origin["conversation_id"])))
        for raw in damaged:
            with self.host.db:
                self.host.db.execute("UPDATE effects SET origin=?", (raw,))
            with self.subTest(raw=raw), self.assertRaises(channel.ProtocolError):
                self.project(report)
        for op, state in (("start", "unknown"), ("start", "refused"), ("send", "confirmed")):
            with self.host.db:
                self.host.db.execute("UPDATE effects SET op=?,state=?,origin=?",
                                     (op, state, session_host._bytes(origin)))
            with self.subTest(op=op, state=state), self.assertRaises(channel.ProtocolError):
                self.project(report)

    def test_bad_request_and_busy_installation_never_reach_guest(self):
        with patch.object(session_views._Display, "invoke") as invoke:
            for value in (None, 1, True, 1.0, [], {}, "01", "2", "1 "):
                with self.subTest(value=value), self.assertRaises(channel.ProtocolError):
                    self.service.request(dict(self.groups, notices=value))
            for req in (dict(self.groups, selection=None), dict(self.groups, provider="other.demo"),
                        dict(self.groups, event={}), dict(self.groups, handle=uuid.uuid4().hex),
                        dict(self.groups, notices="1", features=[])):
                with self.assertRaises(channel.ProtocolError):
                    self.service.request(req)
            with self.host._lock():
                self.assertEqual(self.service.request(self.groups),
                                 {"status": "busy", "generation": self.host.generation})
                self.assertEqual(self.service.request(dict(self.groups, notices="1")),
                                 {"status": "busy", "generation": self.host.generation})
                with self.host.db:
                    self.host.db.execute("UPDATE installation SET state='closing'")
                self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})
                self.assertEqual(self.service.request(dict(self.groups, notices="1")), {"status": "unavailable"})
            self.host.revoke()
            self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})
            invoke.assert_not_called()

    def test_handles_do_not_cross_installations_or_resolve_ambiguous_starts(self):
        member, _ = self.start()
        report = {"groups": [dict(id="g", label="Project", members=[member])]}
        other = session_host.Host.install(self.root / "other", self.program,
                                          dict(self.review, package="other.demo"), cli=self.host.cli)
        self.addCleanup(other.close)
        self.service = session_views.SessionViews([self.host, other])
        with patch.object(session_views._Display, "invoke", return_value=report), \
                self.assertRaises(channel.ProtocolError):
            self.service.request(dict(self.groups, provider="other.demo"))
        self.start(1)
        with self.host.db:
            self.host.db.execute("DROP INDEX one_start")
            self.host.db.execute("UPDATE effects SET handle=?", (member["handle"],))
        with self.assertRaises(channel.ProtocolError):
            self.project(report)

    def test_pending_upgrade_blocks_reads_until_cancelled(self):
        port = self.host.connect(self.host.generation)
        port(dict(op="start", id="pending", target=next(iter(self.host.targets))))
        self.program.write_text(self.source + "\n# compatible update")
        digest = sha256(self.program.read_bytes()).hexdigest()
        self.assertEqual(session_update.upgrade(self.host, self.program, digest), "pending")
        with patch.object(session_views._Display, "invoke") as invoke:
            self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})
            invoke.assert_not_called()
        self.assertEqual(session_update.cancel(self.host), "active")
        self.assertEqual(self.project({"groups": []}), dict(generation=self.host.generation, groups=[]))

    def test_recheck_revocation_before_returning_groups(self):
        def closing(*args):
            # Revocation can fence the installation before obtaining the lease.
            with self.host.db:
                self.host.db.execute("UPDATE installation SET state='closing'")
            return {"groups": []}
        with patch.object(session_views._Display, "invoke", closing):
            self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})

    def test_expiry_and_transient_errors_are_not_cached_as_unsupported(self):
        with patch.object(session_views._Display, "invoke", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.service.request(self.groups)
        self.assertEqual(self.project({"groups": []}), dict(generation=self.host.generation, groups=[]))
        with self.host.db:
            self.host.db.execute("UPDATE installation SET expires=0")
        for _ in range(2):
            self.assertEqual(self.service.request(self.groups), {"status": "unavailable"})
