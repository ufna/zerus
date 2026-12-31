"""Exercise the reviewed transfer with synthetic Teams and session owners."""

from contextlib import closing, nullcontext
from copy import deepcopy
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

from test_queue_proof import Fixture, uid

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[2]), *sys.path]):
    from examples.workroom import workroom
    import workroom_bridge as bridge
    import workroom_plan as plan
    import workroom_transfer as transfer


class Worker:
    """Run the same module in process when the optional sandbox is unavailable."""

    def invoke(self, host, method, event):
        return getattr(workroom, method)(host.state_dir / "checkpoint", event)

    def step(self, host, events, *, native):
        return workroom.native_step(host.state_dir / "checkpoint", host.connect(host.generation))

    @staticmethod
    def open(host, *, read_only=False):
        host.state_dir.mkdir(mode=0o700, exist_ok=True)
        return nullcontext(Worker())


class Source:
    def __init__(self):
        team = dict(id=uid(), home=uid(), project="example", revision=7, status="paused",
                    settings=dict(queue=True, integration="none"))
        self.snapshot = dict(team=team, team_id=team["id"], project=team["project"],
                             tasks=[], queue=[], journal=[dict(text="Private event")], roster=[])
        for node, text, deps in ((20, "Count rows", []), (10, "Report the count", [20])):
            ref = dict(project=team["project"], uuid=uid())
            self.snapshot["queue"].append(dict(id=node, task=ref, source="sent", admitted=True,
                role="developer", state="pending", deps=[dict(kind="hard", node=n) for n in deps]))
            self.snapshot["tasks"].append(dict(**ref, text=text, stage="todo", writable=True, target=dict(kind="any"),
                history_revision=bridge.digest(text.encode()), team=dict(team=team["id"], home=team["home"]),
                log=[dict(text="Private comment")], log_total=1))
        self.reservation = None
        self.parks, self.returns = [], []

    def read(self):
        return deepcopy(dict(snapshot=self.snapshot, hold=self.reservation))

    def hold(self):
        return deepcopy(self.reservation)

    def park(self, request):
        self.parks.append(request)
        self.snapshot["team"]["revision"] += 1
        self.snapshot["journal"].append(dict(kind="park_queue", request_id=request["request_id"]))
        self.reservation = dict(revision=self.snapshot["team"]["revision"], program=request["program"],
                                transfer=request["request_id"], items=deepcopy(request["items"]))

    def reclaim(self, request):
        self.returns.append(request)
        self.reservation = None


class Transfer(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name).resolve()
        self.root, self.cli, self.folder = base / "loan", base / "unused-cli", base / "work"
        self.folder.mkdir()
        self.source = Source()
        machine = uid()
        self.targets = [dict(machine=machine, slots=[dict(agent="codex", folder=str(self.folder))])
                        for _ in range(3)]
        self.expires = int(time.time()) + 600
        self.origins, self.sends, self.revokes = {}, {}, []
        self.answer = 1
        self.enterContext(patch.object(bridge.Host, "_run", side_effect=AssertionError("unexpected CLI")))
        self.transport = self.enterContext(patch.object(bridge.Host, "_call", side_effect=self.owner))
        if sys.platform != "linux" or os.environ.get("ZERUS_LAB_BWRAP") != "1":
            self.enterContext(patch.object(bridge.Host, "_worker", Worker.open))
        self.approval = self.prepare(self.root)
        self.draft = bridge.read(self.root / "draft")

    def prepare(self, root, nodes=(20, 10), *, members=None):
        return plan.prepare(root, self.source.read(), nodes, self.targets, expires=self.expires, members=members)

    def roster(self):
        snapshot = self.source.snapshot
        snapshot["team"]["lead"] = "lead"
        home = snapshot["team"]["home"]
        snapshot["roster"] = [dict(id="lead", role="lead")]
        self.members = ["m1", "m2", "m3"]
        for i, member in enumerate(self.members):
            folder = self.folder / member
            folder.mkdir()
            origin = dict(machine_id=home, name="codex/team/" + member, launch_id=uid(),
                          session_id=uid(), run_id=uid(), conversation_id=uid(), fingerprint="a"*64)
            self.targets[i] = dict(machine=home, slots=[dict(agent="codex", account="native-codex",
                                   folder=str(folder), existing=origin)])
            snapshot["roster"].append(dict(id=member, role="reviewer" if i == 2 else "developer",
                state="active", person_stopped=False, open_work=0, ownership_nonce=uid(),
                agent="codex", account="native-codex", worktree=str(folder),
                session=dict(machine=home, session_id="launch_id:" + origin["launch_id"])))
        self.attachments, self.actions, self.submitted = {}, [], {}
        self.root = self.root.parent / "members"

    def member_transfer(self):
        self.roster()
        self.approval = self.prepare(self.root, members=self.members)
        self.draft = bridge.read(self.root / "draft")

    def member_owner(self, args, data):
        body = json.loads(data)
        op = args[2]
        self.assertEqual(self.source.hold(), plan.hold_for(self.draft["park"]))
        if op == "authorize":
            self.assertEqual(body["project"], self.draft["park"]["request_id"])
            self.assertEqual(body["sha256"], self.draft["park"]["program"])
            for dest, slot in zip(self.targets, body["slots"], strict=True):
                self.assertEqual(slot["existing"], dest["slots"][0]["existing"])
                self.attachments[slot["target"]] = slot["existing"]
        if op == "start":
            origin = self.attachments[body["target"]]
            self.assertNotIn(origin["name"], self.origins)
            self.origins[origin["name"]] = origin
            return dict(status="attached", owner=origin["machine_id"], request=body["request"], origin=origin)
        if op == "send":
            self.assertEqual(body["origin"], self.attachments[body["target"]])
        if op == "action":
            self.assertTrue(self.revokes)
            self.actions.append(body["request"])
            return self.submitted[body["request"]]

    def owner(self, machine, args, data=None, *, plain=False):
        if "members" in self.draft and args[:2] == ["extension", "provider"]:
            if args[2] == "--describe":
                return {"sessionAuthority": {"api": "session.owner/1", "existingSession": True}}
            if args[2] in ("authorize", "start", "send", "action"):
                result = self.member_owner(args, data)
                if result:
                    return result
        reply = Fixture._call(self, machine, args, data, plain=plain)
        if "members" in self.draft and args[:3] == ["extension", "provider", "authorize"]:
            reply["pinned"] = True
        if args[0] == "inspect":
            reply["cwd"] = str(self.folder)
            if "members" in self.draft:
                reply.update(cwd=str(self.folder / args[1].split("/")[-1]), account_id="native-codex")
        elif args[:3] == ["extension", "provider", "send"]:
            body = json.loads(data)
            self.assertNotIn(body["request"], self.sends)
            self.sends[body["request"]] = json.loads(body["wire"])["text"]
            if "members" in self.draft:
                self.submitted[body["request"]] = reply
        elif args[:3] == ["extension", "provider", "revoke"]:
            self.revokes.append(machine)
        return reply

    def step(self, **args):
        return bridge.step(self.root, self.cli, self.source, **args)

    def finish(self):
        for _ in range(48):
            result = self.step(approval=self.approval)
            if result["status"] != "working":
                return result
        self.fail("Transfer did not settle")

    def test_explicit_member_review_binds_the_park_and_releases_before_return(self):
        self.roster()
        targets = self.root.parent / "targets"
        targets.write_bytes(bridge.encode(self.targets))
        team = self.source.snapshot["team"]
        argv = ["tool", "--hgs", str(self.cli), "prepare", str(self.root), "--team", team["id"],
                "--nodes", "20", "10", "--targets", str(targets), "--members", *self.members]
        with patch.object(sys, "argv", argv), patch.object(transfer.Owner, "read", self.source.read):
            reply = transfer.main(transfer.arguments())
        self.approval = reply["digest"]
        self.draft = bridge.read(self.root / "draft")
        self.assertEqual(self.draft["members"], reply["members"])
        self.assertEqual(reply["review"]["project"], reply["transfer"])
        self.assertEqual(self.draft["snapshot"], self.source.snapshot)
        self.assertFalse(self.source.parks)
        self.transport.assert_not_called()
        reclaim = self.source.reclaim

        def fenced(request):
            self.assertEqual(self.revokes, [team["home"]])
            with closing(bridge.Host(self.root / "operator", cli=self.cli)) as host:
                self.assertEqual(host._status(), "removed")
                names = [target["slots"][0]["existing"]["name"] for target in self.targets]
                self.assertEqual([row["name"] for row in host.audit()[:3]], names)
            reclaim(request)

        with patch.object(self.source, "reclaim", fenced):
            self.assertEqual(self.finish()["status"], "returned")
        self.assertEqual(len(self.origins), 3)
        self.assertEqual(len(self.sends), 6)
        self.assertEqual(self.actions, list(self.sends))
        self.assertTrue(all(plan.CHECK in text for text in self.sends.values()))
        self.assertNotIn("codex/team/", json.dumps(self.sends))
        self.assertNotIn("codex/team/", (self.root / "proof").read_text())
        self.transport.side_effect = AssertionError("owner contacted after handback")
        self.assertEqual(self.step()["status"], "returned")
        self.assertEqual(len(self.source.returns), 1)

    def test_exact_roster_and_member_scope_required(self):
        self.roster()
        snapshot, root = self.source.snapshot, self.root
        lead, worker, second, reviewer = snapshot["roster"]
        slot = self.targets[1]["slots"][0]
        for members in (None, [], ["m1", "m1", "m3"], ["m1", "lead", "m3"], ["m2", "m1", "m3"]):
            with self.subTest(members=members), self.assertRaises(ValueError):
                self.prepare(root, members=members)
        for obj, change in [(lead, dict(session=worker["session"])), (worker, dict(open_work=1)),
                            (worker, dict(state="paused")), (second, dict(person_stopped=True)),
                            (second, dict(ownership_nonce="")), (second, dict(session=None)),
                            (second, dict(agent="claude")), (worker, dict(role="tester")),
                            (reviewer, dict(role="developer")), (slot, dict(account="other")),
                            (slot["existing"], dict(name="codex/team/m1")),
                            (slot, dict(folder=str(self.folder))), (slot["existing"], dict(launch_id=uid())),
                            (self.targets[1], dict(slots=[dict(account="native-codex", agent="codex",
                                                              folder=slot["folder"])])),
                            (self.targets[1], dict(machine=uid())), (snapshot["team"], dict(status="running")),
                            (snapshot["tasks"][1], dict(text="A" * 60))]:
            with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                self.prepare(root, members=self.members)
        self.prepare(root, members=self.members)
        draft = bridge.read(root / "draft")
        for obj, change in [(draft["review"], dict(project=uid())), (draft["park"], dict(program="a"*64)),
                            (draft, dict(members=[])), (draft["case"]["jobs"][0], dict(text="Count rows"))]:
            with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                body = bridge.encode(draft)
                (root / "draft").write_bytes(body)
                self.step(approval=bridge.digest(body))
        self.assertFalse(self.source.parks)
        self.transport.assert_not_called()

    def test_owner_without_a_program_pin_is_revoked_before_any_attachment(self):
        self.member_transfer()

        def ordinary(machine, args, data=None, *, plain=False):
            reply = self.owner(machine, args, data, plain=plain)
            if args[:3] == ["extension", "provider", "authorize"]:
                del reply["pinned"]
            return reply

        self.transport.side_effect = ordinary
        with self.assertRaisesRegex(ValueError, "did not pin"):
            self.step(approval=self.approval)
        self.assertEqual(self.revokes, [self.source.snapshot["team"]["home"]])
        self.assertFalse(self.origins)
        self.assertFalse(self.sends)
        self.assertFalse(self.source.returns)
        self.assertEqual(self.step(discard=True)["status"], "discarded")
        self.assertEqual([r["results"] for r in self.source.returns], [[]])

    def test_changed_member_after_park_or_before_send_stops_without_a_replacement(self):
        self.member_transfer()
        member = self.source.snapshot["roster"][1]
        park = self.source.park

        def changed(request):
            park(request)
            member["state"] = "paused"

        with patch.object(self.source, "park", changed), self.assertRaisesRegex(ValueError, "Source changed"):
            self.step(approval=self.approval)
        self.transport.assert_not_called()
        member["state"] = "active"
        for _ in range(3):
            self.assertEqual(self.step()["status"], "working")
        self.assertEqual(len(self.origins), 3)
        member["session"]["session_id"] = "launch_id:" + uid()
        with self.assertRaisesRegex(ValueError, "Source changed"):
            self.step()
        self.assertFalse(self.sends)
        self.assertEqual(self.step(discard=True)["status"], "discarded")
        self.assertEqual(len(self.revokes), 1)
        self.assertEqual(self.source.returns[0]["results"], [])

    def test_member_discard_reconciles_lost_send_after_revoke_without_new_admissions(self):
        self.member_transfer()

        def lose(machine, args, data=None, *, plain=False):
            reply = self.owner(machine, args, data, plain=plain)
            if args[:3] == ["extension", "provider", "send"]:
                raise TimeoutError
            return reply

        self.transport.side_effect = lose
        for _ in range(4):
            self.step(approval=self.approval)
        request, = self.sends
        self.transport.side_effect = self.owner
        with patch.object(bridge.Host, "pump", side_effect=AssertionError("pumped after discard")):
            for change in (dict(status="unknown"), dict(digest="a" * 64), dict(run_id=uid())):
                with patch.dict(self.submitted[request], change), self.assertRaisesRegex(ValueError, "delivery"):
                    self.step(discard=True)
                self.assertEqual(self.revokes, [self.source.snapshot["team"]["home"]])
                self.assertEqual(self.source.returns, [])
                self.assertFalse((self.root / "discard-return").exists())
            reply = self.step()
        self.assertEqual(reply["status"], "held-for-review")
        self.assertEqual(reply["uncertain"], [request])
        self.assertEqual(self.actions, [request] * 4)
        self.assertEqual(list(self.sends), [request])
        self.assertEqual([r["results"] for r in self.source.returns], [[]])
        self.transport.side_effect = AssertionError("late owner call")
        self.assertEqual(self.step(discard=True), reply)

    def test_owner_confirmed_sender_exit_allows_only_empty_discard_for_an_unknown_admission(self):
        self.member_transfer()
        for _ in range(4):
            self.step(approval=self.approval)
        request, = self.sends
        self.submitted[request] = dict(status="unknown", inactive=True)
        with self.assertRaisesRegex(ValueError, "delivery"):
            self.finish()
        self.assertTrue((self.root / "proof").is_file())
        self.assertFalse(self.source.returns)
        for reply in (dict(status="unknown"), dict(status="unknown", inactive=1),
                      dict(status="unknown", inactive=True, extra=True)):
            self.submitted[request] = reply
            with self.assertRaisesRegex(ValueError, "delivery"):
                self.step(discard=True)
            self.assertFalse(self.source.returns)
        self.submitted[request] = dict(status="unknown", inactive=True)
        response = self.step()
        self.assertEqual(response["status"], "held-for-review")
        self.assertEqual(response["uncertain"], [request])
        self.assertEqual([r["results"] for r in self.source.returns], [[]])
        self.assertEqual(self.step(), response)

    def test_exact_projection_and_final_receipts_survive_closure(self):
        draft = self.draft
        self.assertEqual(self.approval, bridge.digest(bridge.encode(draft)))
        self.assertEqual(draft["snapshot"], self.source.snapshot)
        self.assertIsNone(draft["history"])
        self.assertEqual(plan.instructions(draft["case"]), ["Count rows", "[1] Report the count"])
        self.assertEqual(draft["case"]["nonce"], draft["park"]["request_id"])
        review = draft["review"]
        self.assertEqual((review["limit"], review["per_hour"]), (13, 13))
        st = self.folder.stat()
        for target in review["targets"]:
            self.assertEqual(target["slots"][0]["expected_directory"], [st.st_dev, st.st_ino])
        self.transport.assert_not_called()
        result = self.finish()
        self.assertEqual(result, dict(status="returned", transfer=draft["case"]["nonce"], results=2, revision=9))
        self.assertEqual(self.source.parks, [draft["park"]])
        self.assertEqual(len(self.origins), 3)
        self.assertEqual(len(self.sends), 6)
        self.assertNotIn("Private", json.dumps(self.sends))
        request, = self.source.returns
        self.assertEqual(request["expected_revision"], 8)
        self.assertEqual(request["request_id"], str(uuid.uuid5(uuid.UUID(result["transfer"]), "return")))
        self.assertEqual([(r["node"], r["receipt"]) for r in request["results"]],
                         list(zip([20, 10], list(self.sends)[-2:])))
        self.assertEqual([r["note"] for r in request["results"]], ["Workroom #1 verified", "Workroom #2 verified"])
        self.assertEqual(transfer.status(self.root), result)
        closed = self.root / "closed"
        closed.write_bytes(bridge.encode(dict(result, results=3)))
        with self.assertRaises(ValueError):
            transfer.status(self.root)
        closed.write_bytes(bridge.encode(result))
        self.transport.side_effect = AssertionError("owner contacted after closure")
        self.assertEqual(self.step(), result)
        self.assertEqual(len(self.source.returns), 1)
        with self.assertRaises(ValueError):
            self.step(discard=True)
        proof = bridge.read(self.root / "proof")
        proof["evidence"]["completed"][0]["receipt"] = next(iter(self.sends))
        (self.root / "proof").write_bytes(bridge.encode(proof))
        with self.assertRaises(ValueError):
            self.step()

    def test_reject_incomplete_history_prior_work_and_unsafe_instructions(self):
        snapshot = self.source.snapshot
        row, task = snapshot["queue"][0], snapshot["tasks"][0]
        for obj, change in [(row, dict(admitted=1)), (row, dict(assignee="x")), (row, dict(hold=True)),
                            (row, dict(deps=[dict(kind="soft", node=10)])),
                            (task, dict(history_next="more")), (task, dict(log_total=2)),
                            (task, dict(target={"kind": "here"})), (task, dict(start_confirmed=True)),
                            (task, dict(review_assignment={"owner": "person"})),
                            (task, dict(cancelled_at=0)), (task, dict(execution={"id": uid()})),
                            (task, dict(log=[dict(attachments=["file"])])),
                            (task, dict(text="[1] injected")), (task, dict(text="α" * 61)),
                            (snapshot["team"], dict(status="running")),
                            (snapshot["team"]["settings"], dict(integration="merge"))]:
            with self.subTest(change=change), patch.dict(obj, change), self.assertRaises(ValueError):
                self.prepare(self.root.parent / "invalid")
        for nodes in ([], [10], [10, 20], [20, 20], [True]):
            with self.subTest(nodes=nodes), self.assertRaises(ValueError):
                self.prepare(self.root.parent / "invalid", nodes)
        self.transport.assert_not_called()

    def test_room_for_the_park_event_and_home_directory(self):
        root = self.root.parent / "boundary"
        for log in ([{}] * 512, [{"text": "a" * (442 * 1024)}]):
            with patch.dict(self.source.snapshot, journal=log), self.assertRaises(ValueError):
                self.prepare(root)
            self.assertFalse(root.exists())
        with patch.dict(self.targets[1], alias="peer", machine=self.source.snapshot["team"]["home"]), \
                self.assertRaises(ValueError):
            self.prepare(root)

    def test_private_directory_and_working_folder_must_be_separate(self):
        slot = self.targets[1]["slots"][0]
        other = self.root.parent / "other"
        other.mkdir()
        for change in (dict(folder=str(self.root.parent)), dict(expected_directory=[1, 2]),
                       dict(folder=str(other))):
            with patch.dict(slot, change), self.assertRaises(ValueError):
                self.prepare(self.root.parent / "invalid")

    def test_remote_approval_requires_same_pinned_folder_per_owner(self):
        remote = uid()
        for target in self.targets[1:]:
            target.update(machine=remote, alias="peer")
            target["slots"][0]["folder"] = "/srv/example"
        root = self.root.parent / "remote"
        with self.assertRaises(ValueError):
            self.prepare(root)
        for target in self.targets[1:]:
            target["slots"][0]["expected_directory"] = [5, 6]
        with patch.dict(self.targets[-1]["slots"][0], expected_directory=[5, 7]), self.assertRaises(ValueError):
            self.prepare(root)
        self.prepare(root)
        self.assertEqual(bridge.read(root / "draft")["review"]["targets"][1:], self.targets[1:])
        self.transport.assert_not_called()

    def test_exact_approval_and_unchanged_source_required_before_park(self):
        for options in ({}, dict(approval="a"*64), dict(discard=True)):
            with self.assertRaises(ValueError):
                self.step(**options)
        for section in ("snapshot", "case", "review"):
            draft = deepcopy(self.draft)
            draft[section]["extra"] = True
            (self.root / "draft").write_bytes(bridge.encode(draft))
            with self.assertRaises(ValueError):
                self.step(approval=self.approval)
        (self.root / "draft").write_bytes(bridge.encode(self.draft))
        self.source.snapshot["journal"].append(dict(text="late edit"))
        with self.assertRaises(ValueError):
            self.step(approval=self.approval)
        self.assertEqual(self.source.parks, [])
        self.transport.assert_not_called()

    def test_lost_park_and_return_recover_only_original_requests(self):
        def lose_after(operation):
            def lost(request):
                operation(request)
                raise TimeoutError
            return lost

        with patch.object(self.source, "park", lose_after(self.source.park)), self.assertRaises(TimeoutError):
            self.step(approval=self.approval)
        self.transport.assert_not_called()
        with patch.object(self.source, "reclaim", lose_after(self.source.reclaim)), self.assertRaises(TimeoutError):
            self.finish()
        self.transport.side_effect = AssertionError("ownership already closed")
        with self.assertRaises(ValueError):
            self.step(discard=True)
        self.assertEqual(self.step()["status"], "returned")
        self.assertEqual(self.source.parks, [self.draft["park"]])
        first, retry = self.source.returns
        self.assertEqual(first, retry)

    def test_positive_return_finishes_while_discard_is_being_recorded(self):
        with patch.object(self.source, "reclaim", side_effect=TimeoutError), self.assertRaises(TimeoutError):
            self.finish()
        original = bridge.read(self.root / "return")
        observed = self.source.hold()
        with patch.object(self.source, "hold", side_effect=[observed, None]), \
                patch.object(self.source, "reclaimed", create=True, return_value=True) as lookup:
            response = self.step(discard=True)
            lookup.assert_called_once_with(original["request_id"])
        self.assertEqual(self.source.returns, [original])
        self.assertEqual(response["status"], "returned")
        self.assertEqual(response, self.step())
        self.assertFalse((self.root / "discard-return").exists())

    def test_predecessor_vote_must_be_present_before_the_dependent_send(self):
        rows = [dict(id="review-1-1", state="confirmed", result=None, request=uid()),
                dict(id="work-2-1", state="reserved", result=None, request=uid(), seq=6, generation=uid())]
        case = self.draft["case"]
        with self.assertRaisesRegex(ValueError, "Outstanding"):
            bridge._prerequisites(self.root, case, rows, admitting=True)
        rows[0]["result"] = 1
        rows[-1]["state"] = "confirmed"
        with self.assertRaises(ValueError):
            bridge._prerequisites(self.root, case, rows)
        rows[-1]["state"] = "reserved"
        bridge._prerequisites(self.root, case, rows, admitting=True)
        rows[-1]["state"] = "confirmed"
        bridge._prerequisites(self.root, case, rows)
        rows[0]["request"] = uid()
        with self.assertRaises(ValueError):
            bridge._prerequisites(self.root, case, rows)

    def test_ambiguous_delivery_is_retained_even_after_owner_revoke(self):
        for state, delivery, result in [("refused", "submitted", None), ("confirmed", "unknown", 1)]:
            self.assertFalse(bridge._settled(dict(op="send", state=state, delivery=delivery, result=result)))

    def test_lost_add_response_is_looked_up_without_resubmission(self):
        request = bridge.SessionViews.request
        seen = []

        def lost(display, event):
            reply = request(display, event)
            seen.append(event)
            if event["op"] == "command":
                raise TimeoutError
            return reply

        with patch.object(bridge.SessionViews, "request", lost), self.assertRaises(TimeoutError):
            self.step(approval=self.approval)
        self.assertEqual(self.origins, {})
        self.assertEqual(seen[-1]["id"], "add")
        self.assertEqual(self.finish()["status"], "returned")
        self.assertEqual(len(self.sends), 6)

    def test_different_hold_allows_neither_enrollment_nor_return(self):
        park = self.source.park

        def substitute(request):
            park(request)
            self.source.reservation["transfer"] = uid()

        with patch.object(self.source, "park", substitute), self.assertRaises(ValueError):
            self.step(approval=self.approval)
        with self.assertRaises(ValueError):
            self.step(discard=True)
        self.assertFalse(self.source.returns)
        self.transport.assert_not_called()

    def test_missing_generation_after_enrollment_never_proves_safe_discard(self):
        with patch.object(bridge.Host, "step", side_effect=InterruptedError), self.assertRaises(InterruptedError):
            self.step(approval=self.approval)
        generation = self.root / "generation"
        saved = self.root / "saved-generation"
        generation.rename(saved)
        with self.assertRaises(ValueError):
            self.step(discard=True)
        self.assertFalse(self.source.returns)
        self.assertFalse(self.revokes)
        saved.rename(generation)
        self.assertEqual(self.step()["status"], "discarded")
        self.assertEqual(self.revokes, [self.targets[0]["machine"]])

    def test_edit_before_pump_prevents_start_and_discard_returns_no_credit(self):
        step = bridge.Host.step

        def mutate(host):
            result = step(host)
            self.source.snapshot["tasks"][0]["log"].append({"text": "late edit"})
            return result

        with patch.object(bridge.Host, "step", mutate), self.assertRaises(ValueError):
            self.step(approval=self.approval)
        self.assertEqual(self.origins, {})
        discard = self.step(discard=True)
        self.assertEqual(discard["status"], "discarded")
        self.assertEqual(self.step(), discard)
        self.assertEqual(self.revokes, [self.targets[0]["machine"]])
        self.assertEqual([r["results"] for r in self.source.returns], [[]])

    def test_lost_before_reservation_stops_without_a_second_start(self):
        # Workroom saves the intent before the operator reserves it. Simulate
        # losing that call and its reply with no corresponding ledger row.
        with patch.object(bridge.Host, "_reserve", return_value={"status": "unknown"}) as reserve:
            self.assertEqual(self.step(approval=self.approval)["status"], "working")
            for _ in range(2):
                with self.assertRaisesRegex(ValueError, "Missing operator receipt"):
                    self.step()
            reserve.assert_called_once()
        self.assertEqual(self.step(discard=True)["status"], "discarded")
        self.assertFalse(self.origins)
        self.assertEqual(self.source.returns[0]["results"], [])

    def test_a_known_pending_effect_cannot_mask_a_missing_receipt(self):
        self.step(approval=self.approval)
        blocked = dict(status="blocked", idle=False, pending=["start-1", "missing"])
        for state in ("confirmed", "reserved"):
            rows = [dict(id="start-1", state=state)]
            with self.subTest(state=state), patch.object(bridge.Host, "step", return_value=blocked), \
                    patch.object(bridge.Host, "audit", return_value=rows), \
                    patch.object(bridge.Host, "pump", side_effect=AssertionError("unexpected pump")), \
                    self.assertRaisesRegex(ValueError, "Missing operator receipt"):
                self.step()

    def test_receipt_only_poll_does_not_read_the_whole_team(self):
        self.assertEqual(self.step(approval=self.approval)["status"], "working")
        # A step with no new reservation can collect an existing receipt.
        with patch.object(bridge.Host, "step", return_value={"idle": False}), \
                patch.object(self.source, "read", side_effect=AssertionError("full team scan")):
            self.assertEqual(self.step()["status"], "working")
        self.assertEqual(self.finish()["status"], "returned")

    def test_interrupted_removal_retries_only_the_fence(self):
        def lose(machine, args, data=None, *, plain=False):
            result = self.owner(machine, args, data, plain=plain)
            if self.revokes:
                raise TimeoutError
            return result

        self.transport.side_effect = lose
        with self.assertRaises(TimeoutError):
            self.finish()
        self.assertTrue((self.root / "proof").is_file())
        self.assertFalse(self.source.returns)
        self.transport.side_effect = self.owner
        with patch.object(bridge.Host, "step", side_effect=AssertionError("guest restarted")):
            self.assertEqual(self.step()["status"], "returned")
        self.assertEqual(len(self.revokes), 2)

    def test_uncertain_send_is_retained_and_never_credited_on_discard(self):
        def lose(machine, args, data=None, *, plain=False):
            result = self.owner(machine, args, data, plain=plain)
            if args[:3] == ["extension", "provider", "send"]:
                raise TimeoutError
            return result

        self.transport.side_effect = lose
        for _ in range(16):
            self.step(approval=self.approval)
            if self.sends:
                break
        self.assertEqual(len(self.sends), 1)
        self.transport.side_effect = self.owner
        result = self.step(discard=True)
        self.assertEqual(result["status"], "held-for-review")
        self.assertEqual(result["uncertain"], list(self.sends))
        self.assertEqual(self.step(discard=True), result)
        self.assertEqual([r["results"] for r in self.source.returns], [[]])
        with closing(bridge.Host(self.root / "operator", cli=self.cli)) as host:
            self.assertIsNone(host.active(host.generation))
            self.assertEqual(host.audit()[-1]["state"], "unknown")


if __name__ == "__main__":
    unittest.main()
