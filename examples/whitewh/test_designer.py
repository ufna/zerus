"""WhiteWh graph projection and draft-only import through the display protocol."""
from functools import partial
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import designer as d
import whitewh
from test_whitewh import Operator
from scripts.extensions.provider_lab import protocol, session_host, session_views, views


PROGRAM = sha256(d.PROGRAM.read_bytes()).hexdigest()


def changes(data, *items):
    return dict(format=d.FORMAT, changes=list(items),
                **{k: data[k] for k in ("project", "generation", "program", "revision")})


def edit(task, **changes):
    before = {k: task[k] for k in ("title", "minutes", "deps")}
    return dict(id=task["id"], phase=task["phase"], before=before, after=dict(before, **changes))


class Fixture:
    """The provider's ordinary view/command callbacks against a fresh test file."""

    def __init__(self, path):
        self.path = path
        self.scope = dict(program=PROGRAM, generation=str(uuid.uuid4()), project=str(uuid.uuid4()))
        self.sent = []
        self.owner = Operator()

    def request(self, req):
        assert all(req[k] == v for k, v in d.PAGE.items())
        if req["op"] == "view":
            view = whitewh.view(self.path, dict(d.PAGE, sourceOperator=1))
            views.validate(view)
            self.revision = view["revision"]
            self.token = uuid.uuid4().hex
            return dict(view=view, token=self.token)
        assert req["token"] == self.token
        if req["op"] == "outcome":
            return whitewh.outcome(self.path, dict(request=self.token))
        assert req["op"] == "command"
        self.sent.append(req["id"])
        return whitewh.command(self.path, dict(req, request=self.token, revision=self.revision, sourceOperator=1))

    def click(self, action, value=None):
        token = self.request(dict(d.PAGE, op="view"))["token"]
        req = dict(d.PAGE, op="command", token=token, id=action)
        if value is not None:
            req["value"] = str(value)
        assert self.request(req) == {"status": "applied"}

    def until(self, state):
        for _ in range(100):
            self.owner.reset()
            if whitewh.native_step(self.path, self.owner)["status"] == state:
                return
        raise AssertionError(state)

    def export(self):
        return d.Pages(self.request).snapshot(self.scope)

    def apply(self, proposal):
        d.apply_edits(d.Pages(self.request), self.scope, proposal, d.validate(proposal))


class Designer(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.fixture = Fixture(Path(tmp.name).resolve() / "checkpoint")
        self.click = self.fixture.click

    def test_long_brief_and_preview_preserve_instructions_and_limit_after_edits(self):
        import configure
        import test_brief
        assignment = test_brief.task(text="a"*96, criteria="b"*96, details="Z"*479+"!")
        data = test_brief.plan(assignment)
        program = configure.render(4, plan=data)
        with patch.dict(globals(), whitewh=test_brief.Brief().provider(program)):
            f = self.fixture
            f.scope["program"] = sha256(program).hexdigest()
            snapshot = f.export()
            card, = snapshot["tasks"]
            self.assertEqual((card["capacity"], card["reserved"], card["details"]), (288, 96, assignment["details"]))
            with self.assertRaisesRegex(d.Refused, "budget"):
                f.apply(changes(snapshot, edit(card, title="語"*65)))
            f.apply(changes(f.export(), edit(card, title="Ж"*96)))
            self.click("open", 1)
            self.click("preview")
            for kind in ("work", "review", "test", "lead"):
                shown = f.request(dict(d.PAGE, op="view"))["view"]
                text = "".join(r["value"] for r in shown["rows"] if r["label"].startswith("Message"))
                self.assertTrue(text.startswith(kind.title()))
                self.assertIn("Ж"*96, text)
                self.assertIn(assignment["details"], text)
                self.assertIn("Report 1 pass", text)
                self.click("pass")

    def test_pinned_dependent_brief_and_timings_survive_index_upgrade(self):
        import configure
        import test_brief
        row = test_brief.task(deps=[1], details="X" * 479 + "!", criteria="Preserve cents")
        plan = test_brief.plan(test_brief.task(text="Prepare", pipeline="none"), row)
        program = configure.render(4, plan=plan)
        provider = test_brief.Brief().provider(program)
        f = self.fixture
        f.scope["program"] = sha256(program).hexdigest()
        validate = partial(protocol.valid_request, text_bytes=provider.MESSAGE_BYTES)
        with patch.dict(globals(), whitewh=provider), patch.object(protocol, "valid_request", validate):
            self.click("approve")
            for _ in range(10):
                f.owner.reset()
                if "work-2-1" in provider.native_step(f.path, f.owner)["pending"]:
                    break
            self.assertEqual(f.owner.replies["work-2-1"]["result"], 1)
            notice = dict(request=uuid.uuid4().hex, value=f"commit work-2-1 {'a'*64} {'b'*64}")
            self.assertEqual(provider.notify(f.path, notice), {"status": "applied"})
            f.until("done")
            for version in (801, 802):
                if version == 802:
                    provider.migrate(f.path, {"from": 1, "to": 2})
                with provider.reader(f.path) as db:
                    self.assertEqual(provider.checkpoint_version(db), version)
                snapshot = f.export()
                d.include_timing(snapshot, f.path, program)
                card = snapshot["tasks"][1]
                self.assertEqual((card["deps"], card["details"], card["acceptance"]),
                                 ([1], row["details"], row["criteria"]))
                self.assertEqual([span["kind"] for span in card["timing"]["spans"]],
                                 ["work", "review", "test", "lead"])
                with self.assertRaisesRegex(d.Refused, "draft"):
                    f.apply(changes(snapshot, edit(card, title="Replace")))

    def test_completed_work_retries_and_waiting_for_evidence_are_distinct(self):
        f = self.fixture
        self.click("add", "Verify a release")
        self.click("open", 1)
        self.click("pipeline", "release")
        self.click("home")
        self.click("approve")
        f.owner.votes["review-1-1"] = 4
        f.until("build")
        with whitewh.store(f.path) as db:
            ticket = whitewh.team(db)["gate"]["ticket"]
            db.execute("UPDATE stage_run SET started=100, ended=115 WHERE kind='work' AND ordinal=1")
            db.execute("UPDATE stage_run SET started=115, ended=120 WHERE kind='work' AND ordinal=2")
            db.execute("UPDATE stage_run SET started=120, ended=128 WHERE kind='review'")
        snapshot = f.export()
        d.include_timing(snapshot, f.path, d.PROGRAM.read_bytes())
        value = snapshot["tasks"][0]["timing"]
        self.assertEqual((value["work"], value["checks"], value["rework"]), (20, 16, 15))
        self.assertEqual((value["gates"], value["pending"]), (0, 1))
        self.assertIsNone(value["spans"][-1]["seconds"])
        self.assertEqual(value["spans"][-1]["slot"], 0)
        self.assertNotIn(ticket, d.canonical(snapshot))
        self.assertNotIn("request", d.canonical(value))
        self.assertIn(b"Measured builds", d.render(snapshot))
        self.assertNotIn(b"/*CHECKS", d.render(snapshot))
        self.click("open", 1)
        self.click("history")
        self.assertIn("20s against", str(whitewh.view(f.path, d.PAGE)))
        with self.assertRaises(d.Refused):
            d.include_timing(snapshot, f.path, d.PROGRAM.read_bytes())

    def test_paged_roster_projects_all_slots_and_assignments(self):
        from test_roster import provider
        import configure
        for count in (3, 10, 16):
            with patch.dict(globals(), whitewh=provider(count)):
                fixture = Fixture(self.fixture.path.with_name(f"checkpoint-{count}"))
                fixture.scope["program"] = sha256(configure.render(count)).hexdigest()
                for n in range(1, count):
                    fixture.click("add", f"Task {n}")
                plan = fixture.export()
                roles = [role["label"] for role in plan["roles"]]
                self.assertEqual(len(roles), count)
                self.assertEqual([task["owner"] for task in plan["tasks"]], roles[1:-1] + [roles[1]])

    def test_graph_spans_pages_phases_and_returned_attempts(self):
        self.click("designer")
        self.click("goal", "Publish a reference")
        self.click("members")
        self.click("role", "2 Author")
        self.click("home")
        self.click("add", "Prepare draft")
        self.click("approve")
        f = self.fixture
        f.owner.votes["review-1-1"] = 4
        f.until("done")
        self.click("phases")
        self.click("extend", "Examples")
        for i in range(2, 12):
            self.click("add", f"[{i-1}] Example {i}")
        self.click("add", "[1,2,3,4,5,6,7,8] Publish")
        data = f.export()
        self.assertEqual(len(data["tasks"]), 12)
        self.assertEqual(data["goal"], "Publish a reference")
        first, last = data["tasks"][0], data["tasks"][-1]
        self.assertEqual((first["owner"], first["attempt"], first["state"]), ("Author", 2, "Accepted"))
        self.assertIn("failing tests", first["history"][1]["value"])
        self.assertEqual((last["deps"], last["phase"]), (list(range(1, 9)), 2))
        proposal = changes(data, edit(last, title="Publish examples", deps=[1, 7, 9, 10, 11], minutes=42))
        f.sent.clear()
        f.apply(proposal)
        self.assertFalse({"approve", "pause", "resume", "retry", "suggest", "accept"}.intersection(f.sent))
        with self.assertRaisesRegex(d.Refused, "Stale"):
            f.apply(proposal)
        after = f.export()["tasks"]
        self.assertEqual(after[:-1], data["tasks"][:-1])
        self.assertEqual(after[-1], dict(last, **proposal["changes"][0]["after"]))

    def test_all_64_tasks_and_embedded_markup(self):
        for n in range(1, 65):
            self.click("add", f"[1,{n-1}] Item {n}" if n > 2 else "</script><img src=x>")
        data = self.fixture.export()
        self.assertEqual(data["tasks"][-1]["deps"], [1, 63])
        html = d.render(data)
        self.assertNotIn(b"<img src=x>", html)
        self.assertIn(b"Content-Security-Policy", html)
        self.assertNotIn(b"innerHTML", html)
        self.assertNotIn(b"request_id", html)

    def test_bilingual_guide_is_inline_and_independent_of_task_text(self):
        title = "Private assignment /*GUIDEBOOK_JS*/ </script>"
        self.click("add", title)
        html = d.render(self.fixture.export()).decode()
        shell, data = html.split('<script type="application/json" id="data">')
        data, script = data.split("</script>", 1)
        self.assertEqual(json.loads(data)["tasks"][0]["title"], title)
        self.assertIn('<dialog id="guide" aria-labelledby="guideTitle">', shell)
        self.assertIn((d.HERE / "guidebook.css").read_text(), shell)
        guide = (d.HERE / "guidebook.js").read_text()
        self.assertIn(guide, script)
        self.assertIn("Field guide", guide)
        self.assertIn("Руководство", guide)
        for token in ("/*GUIDEBOOK", "Private assignment", "<script src=", "<link "):
            self.assertNotIn(token, shell + script)

    def test_untrusted_changes_and_bad_scope_are_rejected(self):
        self.click("add", "One")
        self.click("add", "Two")
        f = self.fixture
        data = f.export()
        change = edit(data["tasks"][1], deps=[1])
        proposal = changes(data, change)
        for key in ("generation", "project"):
            with self.assertRaises(d.Refused):
                f.apply(dict(proposal, **{key: str(uuid.uuid4())}))
        for invalid in (dict(change, action="approve"), dict(change, phase=True), dict(change, id=1),
                        dict(change, after=dict(change["after"], minutes=False)),
                        dict(change, after=dict(change["after"], title="\u202ehello")),
                        dict(change, after=dict(change["after"], deps=[1, 1]))):
            with self.assertRaises(ValueError):
                f.apply(changes(data, invalid))
        with self.assertRaises(d.Refused):
            d.apply_edits(d.Pages(f.request), f.scope, proposal, "a" * 64)
        self.assertEqual(d.Pages(f.request).revision, data["revision"])
        self.assertEqual(f.export()["tasks"], data["tasks"])

    def test_preflight_validates_entire_batch_before_editing(self):
        self.click("add", "First")
        self.click("open", 1)
        self.click("criteria", "Check the output on disk")
        self.click("home")
        self.click("phases")
        self.click("extend", "Next")
        self.click("add", "Second")
        self.click("phases")
        self.click("select", 1)
        self.click("add", "Third")
        f = self.fixture
        data = f.export()
        first, _, third = data["tasks"]
        for invalid in (edit(third, deps=[2]), edit(first, title="A"*96)):
            with self.assertRaises(d.Refused):
                d.preflight(data, [invalid])
        invalid = edit(third, title="Changed")
        invalid["before"]["title"] = "Pretend"
        with self.assertRaisesRegex(d.Refused, "Original task"):
            f.apply(changes(data, edit(first, title="Do not apply"), invalid))
        self.assertEqual(f.export()["tasks"], data["tasks"])
        self.click("approve")
        released = f.export()
        with self.assertRaisesRegex(d.Refused, "draft"):
            f.apply(changes(released, edit(released["tasks"][0], title="No")))

    def test_lost_reply_looks_up_original_and_intervening_writer_stops_navigation(self):
        f = self.fixture
        def request(req):
            result = f.request(req)
            if req["op"] == "command":
                return {"status": "unknown"}
            return result
        pages = d.Pages(request)
        pages.click("phases")
        self.assertEqual(f.sent, ["phases"])
        self.click("select", 1)
        with self.assertRaises(d.Refused):
            pages.click("approve")
        def race(req):
            result = f.request(req)
            if req["op"] == "command":
                f.click("select", 1)
            return result
        with self.assertRaisesRegex(d.Refused, "Concurrent"):
            d.Pages(race).click("phases")

    @unittest.skipUnless(sys.platform == "linux" and os.environ.get("ZERUS_TEST_BWRAP") == "1",
                         "isolated SessionViews and bubblewrap")
    def test_offline_cli_and_isolated_display(self):
        root = self.fixture.path.parent.resolve()
        operator = root / "operator"
        output = root / "plan.html"
        change_file = root / "changes.json"
        def native(args, data):
            if args[-1] == "version":
                return b"hgs"
            if args[-1] == "--describe":
                return b'{"sessionAuthority":{"api":"session.owner/1"}}'
            if args[-2] == "authorize":
                approved = json.loads(data)
                return json.dumps(dict(owner=approved["owner"], key=approved["key"],
                                       grant=str(uuid.uuid4()))).encode()
            self.fail("unexpected native request")

        def cli(*args, expected=0):
            proc = subprocess.run([sys.executable, "-IB", d.HERE / "designer.py", *args],
                                  timeout=45, capture_output=True, text=True)
            self.assertEqual(proc.returncode, expected, proc.stderr)
            return proc.stdout

        machine = str(uuid.uuid4())
        target = dict(machine=machine, slots=[dict(agent="codex", folder=str(root))])
        review = dict(package=d.PAGE["provider"], project=str(uuid.uuid4()), sha256=PROGRAM,
                      expires=int(time.time()) + 600, limit=128, targets=[target] * 4)
        with patch.object(session_host.Host, "_run", side_effect=native):
            host = session_host.Host.install(operator, d.PROGRAM, review, cli="/usr/bin/false")
        self.addCleanup(host.close)
        scope = d.identity(host, PROGRAM)
        host.close()
        cli("export", "--operator", operator, "--output", output, "--measurements")
        self.assertEqual(output.stat().st_mode & 0o777, 0o600)
        data = json.loads(output.read_text().split('id="data">')[1].split("</script>")[0])
        self.assertEqual(data["measurements"], {"items": [], "truncated": False})
        entries = [dict(id=i, phase=1, before=None, after=dict(
            title=f"Example {i}", deps=[1] if i > 1 else [], minutes=30)) for i in (1, 2)]
        proposed = changes(data, *entries)
        change_file.write_text(json.dumps(proposed))
        approval = cli("review", "--changes", change_file).split()[-1]
        command = ("apply", "--operator", operator, "--changes", change_file, "--approve")
        cli(*command, "a"*64, expected=2)
        cli(*command, approval)
        cli(*command, approval, expected=2)
        reopened = session_host.Host(operator, cli="/usr/bin/false")
        self.addCleanup(reopened.close)
        result = d.Pages(session_views.SessionViews([reopened]).request).snapshot(scope)
        self.assertEqual(result["tasks"][1]["deps"], [1])
        self.assertEqual(result["tasks"][0]["minutes"], 30)
        self.assertEqual(reopened.audit(), [])
        self.assertTrue(any(row["action"] == "command" for row in reopened.control()))


if __name__ == "__main__":
    unittest.main()
