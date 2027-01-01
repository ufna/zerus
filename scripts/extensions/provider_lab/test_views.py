"""Cross the actual process boundary for view binding and command recovery."""

from hashlib import sha256
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import lab, lifecycle, views
else:
    import lab
    import lifecycle
    import views


class ViewTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.open()
        self.addCleanup(lambda: self.host.close())
        self.program = Path(__file__).with_name("tide.py")
        self.review = lab.Review("sea.tide", sha256(self.program.read_bytes()).hexdigest(),
                                 "demo", (("one", "a"), ("two", "b")), (), 1, 1)
        self.token = self.sdk.install(self.review, self.program)
        self.page = dict(provider="sea.tide", surface="page", selection=None)
        self.tab = dict(self.page, surface="tab", selection="1" * 32)

    def open(self):
        self.host = lab.Lab(self.root / "host.db")
        self.sdk = lifecycle.Lifecycle(self.host, self.root / "private",
                                       isolate=os.environ.get("ZERUS_LAB_BWRAP") == "1")
        self.ui = views.Views(self.sdk, "demo", ["sea.tide"])

    def view(self, route):
        return self.ui.request(dict(route, op="view"))

    def click(self, route):
        return dict(route, token=self.view(route)["token"], op="command", id="next")

    def test_simulator_declines_groups_without_calling_the_guest(self):
        req = dict(op="groups", provider="sea.tide")
        with patch.object(self.sdk, "invoke") as invoke:
            self.assertEqual(self.ui.request(req), {"status": "unsupported"})
            for bad in (dict(req, provider="other.demo"), dict(req, selection=None), dict(req, token=self.token)):
                with self.assertRaises(views.ProtocolError):
                    self.ui.request(bad)
            invoke.assert_not_called()

    def test_picker_transmits_an_offered_value_once(self):
        response = self.view(self.page)
        picker = response["view"]["actions"][1]
        self.assertEqual(picker["choices"], [dict(label="West", value="0"), dict(label="East", value="1")])
        request = dict(self.page, op="command", token=response["token"], id="probe", value="1")
        for value in ("East", "01", "2"):
            self.assertEqual(self.ui.request(dict(request, value=value)), dict(status="refused"))
            self.assertEqual(self.ui.request(request), dict(status="stale"))
            self.assertEqual(self.ui.request(dict(self.page, op="outcome", token=request["token"])),
                             dict(status="refused"))
            request["token"] = self.view(self.page)["token"]
        self.assertEqual(self.ui.request(request), dict(status="applied"))
        self.assertEqual(self.ui.request(request), dict(status="stale"))
        self.assertEqual(self.view(self.page)["view"]["rows"][0]["value"], "East")

    def test_options_are_bounded_unambiguous_and_plain(self):
        first = dict(label="First", value="a")
        for choices in ([], [first, dict(first, label="Second")], [first, dict(first, value="b")],
                        [dict(first, label="bad\nname")], [dict(first, link="other")],
                        [dict(label=str(i), value=str(i)) for i in range(65)]):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(revision=1, title="Example", rows=[],
                                    actions=[dict(id="a", label="Use", input="Option", choices=choices)]))

    def test_document_is_an_exclusive_page_input_with_an_integer_byte_limit(self):
        action = dict(id="note", label="Import", input="Operator note")
        doc = dict(action, document={"maxBytes": 65536})
        page = dict(revision=1, title="Example", rows=[], actions=[doc])
        views.validate(page)
        views.validate(dict(page, actions=[dict(action, document={"maxBytes": 1})]))
        for descriptor in (None, {}, dict(maxBytes=1, path="a"), dict(maxBytes=1, initial=""),
                           *(dict(maxBytes=n) for n in (False, True, 0, -1, 65537, "123", 1.5))):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(page, actions=[dict(action, document=descriptor)]))
        for bad in (dict(id="note", label="Import", document=doc["document"]),
                    dict(doc, choices=[dict(label="A", value="a")]), dict(doc, edit=dict(max=4, initial=""))):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(page, actions=[bad]))
        with self.assertRaises(views.ProtocolError):
            views.validate(page, surface="tab")
        graph = dict(graph=[dict(id="a", label="A", after=[])],
                     graphEdit=dict(action="note", max=1, editable=["a"]))
        with self.assertRaises(views.ProtocolError):
            views.validate(dict(page, **graph))
        views.validate(dict(page, graph=graph["graph"], graphEdit=dict(graph["graphEdit"], action="save"),
                            actions=[doc, dict(action, id="save")]))

    def test_tide_binds_the_document_to_only_the_fresh_panel_offer(self):
        response = self.view(self.page)
        note = next(a for a in response["view"]["actions"] if a["id"] == "note")
        self.assertEqual(note["document"], {"maxBytes": 256})
        self.assertFalse(any("document" in a for a in self.view(self.tab)["view"]["actions"]))
        click = dict(self.page, op="command", token=response["token"], id="note")
        request = dict(click, document="🌊" * 64)
        for bad in (click, dict(click, value="note"), dict(request, value="note"), dict(request, path="x"),
                    dict(request, documentMax=256), dict(request, id="title"), dict(request, id="probe"),
                    dict(request, id="next"), dict(request, **self.tab), dict(request, document="🌊" * 64 + "a")):
            with self.assertRaises(views.ProtocolError):
                self.ui.request(bad)
        self.assertEqual(self.ui.request(request), dict(status="applied"))
        self.assertEqual(self.ui.request(request), dict(status="stale"))
        self.assertEqual(self.view(self.page)["view"]["rows"][-1], dict(label="Operator note", value="🌊" * 64))
        for change in (dict(document={"maxBytes": 255}), dict(document={"maxBytes": 257})):
            response = self.view(self.page)
            next(a for a in response["view"]["actions"] if a["id"] == "note").update(change)
            request = dict(click, token=response["token"], document="New note")
            with patch.object(self.sdk, "invoke", return_value=response["view"]) as invoke:
                self.assertEqual(self.ui.request(request), dict(status="stale"))
                invoke.assert_called_once_with(self.token, "view", dict(surface="page", selection=None))
            self.assertEqual(self.ui.request(request), dict(status="stale"))
        fresh = dict(request, token=self.view(self.page)["token"])
        self.sdk.remove(self.token)
        self.assertEqual(self.ui.request(fresh), dict(status="stale"))

    def test_document_controls_and_lost_reply_do_not_replay_or_dispatch(self):
        request = dict(self.page, op="command", token=self.view(self.page)["token"], id="note",
                       document="  Read\tprobe\r\n🌊  ")
        banned = [i for i in range(32) if i not in (9, 10, 13)] + list(range(127, 160))
        banned += [0x61C, 0x200B, 0x200F, 0x2028, 0x202E, 0x2060, 0x206F, 0xD800, 0xDFFF, 0xFEFF]
        with patch.object(self.sdk, "invoke") as invoke:
            for value in (None, "", 42, False, {}, [], "x" * 65537, *("a" + chr(i) + "b" for i in banned)):
                with self.assertRaises(views.ProtocolError):
                    self.ui.request(dict(request, document=value))
            invoke.assert_not_called()
        call = self.sdk.invoke

        def lost(token, method, event):
            report = call(token, method, event)
            if method == "command":
                self.assertEqual(event["document"], request["document"])
                self.assertNotIn("value", event)
                raise EOFError
            return report

        with patch.object(self.sdk, "invoke", lost), self.assertRaises(EOFError):
            self.ui.request(request)
        self.host.close()
        self.open()
        self.assertEqual(self.ui.request(request), dict(status="stale"))
        self.assertEqual(self.ui.request(dict(self.page, op="outcome", token=request["token"])), dict(status="applied"))
        self.assertEqual(self.view(self.page)["view"]["rows"][-1], dict(label="Operator note", value="Read probe 🌊"))
        self.assertFalse(list((self.root / "private").rglob("checkpoint")))
        blank = dict(request, token=self.view(self.page)["token"], document="\t \r\n")
        self.assertEqual(self.ui.request(blank), dict(status="refused"))
        self.assertEqual(self.ui.request(dict(self.page, op="outcome", token=blank["token"])), dict(status="refused"))

    def test_tide_prefills_the_current_title_and_uses_its_own_limit(self):
        response = self.view(self.page)
        action = response["view"]["actions"][-1]
        self.assertEqual(action["edit"], dict(initial="Machine health", max=48))
        value = "🌊" * 48
        req = dict(self.page, op="command", token=response["token"], id="title", value=value)
        for bad in (dict(req, editMax=480), *(dict(req, value=v) for v in
                     ("", None, " name", "name ", "a\nb", "a\u200bb", "a\u00adb", value + "x"))):
            with self.assertRaises(views.ProtocolError):
                self.ui.request(bad)
        self.assertEqual(self.ui.request(req), dict(status="applied"))
        self.assertEqual(self.ui.request(req), dict(status="stale"))
        self.assertEqual(self.ui.request(dict(self.page, op="outcome", token=req["token"])), dict(status="applied"))
        view = self.view(self.page)["view"]
        self.assertEqual(view["title"], value)
        self.assertEqual(view["actions"][-1]["edit"], dict(initial=value, max=48))

    def test_edit_descriptors_are_plain_bounded_and_exclusive_to_text(self):
        action = dict(id="name", label="Save", input="Name")
        edit = dict(initial="", max=1)
        field = dict(action, edit=edit)
        view = dict(revision=1, title="Example", rows=[], actions=[field])
        views.validate(view)
        for bad in (None, {}, dict(initial=""), dict(max=1), dict(edit, extra=1),
                    *(dict(edit, max=m) for m in (False, True, 0, 481, 1.5, "12")),
                    *(dict(edit, initial=v) for v in (1, None, " ", "xx", "\n", "\u200b", "\u00ad"))):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(view, actions=[dict(action, edit=bad)]))
        for changes in (dict(actions=[dict(id="name", label="Save", edit=edit)]),
                        dict(actions=[dict(field, choices=[dict(label="A", value="a")])]),
                        dict(graph=[dict(id="a", label="A", after=[])],
                             graphEdit=dict(action="name", max=1, editable=["a"]))):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(view, **changes))

    def test_edits_negotiate_individual_limits_without_extending_other_fields(self):
        program = self.root / "press.py"
        program.write_text("""
API = {"view": 1, "command": 1, "input.edit": 1}
def view(path, event):
    assert event["features"] == ["input.edit/1"]
    return dict(revision=1, title="Publish", rows=[], actions=[
        dict(id="title", label="Name", input="Title", edit=dict(initial="", max=32)),
        dict(id="body", label="Edit", input="Text", edit=dict(initial="🌊" * 480, max=480)),
        dict(id="add", label="Add", input="Tag")])
def command(path, event):
    assert event["features"] == ["input.edit/1"]
    assert "editMax" not in event and "edit" not in event
    assert event["id"] == "body" and event["value"] == "🌇" * 480
    return {"status": "applied"}
""")
        name = "press.editions"
        review = lab.Review(name, sha256(program.read_bytes()).hexdigest(),
                            "demo", (("one", "a"), ("two", "b")), (), 1, 1)
        self.sdk.install(review, program)
        viewer = views.Views(self.sdk, "demo", [name])
        page = dict(self.page, provider=name)
        token = viewer.request(dict(page, op="view"))["token"]
        req = dict(page, op="command", token=token)
        for key, size in (("title", 33), ("add", 97), ("body", 481)):
            with self.assertRaises(views.ProtocolError):
                viewer.request(dict(req, id=key, value="🌇" * size))
        click = dict(req, id="body", value="🌇" * 480)
        self.assertEqual(viewer.request(click), dict(status="applied"))
        self.assertEqual(viewer.request(click), dict(status="stale"))

    def test_a_changed_prefill_or_limit_alone_retires_the_ticket(self):
        for change in (dict(initial="New"), dict(max=47)):
            response = self.view(self.page)
            response["view"]["actions"][-1]["edit"].update(change)
            click = dict(self.page, op="command", id="title", value="West", token=response["token"])
            with patch.object(self.sdk, "invoke", return_value=response["view"]) as invoke:
                self.assertEqual(self.ui.request(click), dict(status="stale"))
                invoke.assert_called_once_with(self.token, "view", dict(surface="page", selection=None))
            self.assertEqual(self.ui.request(click), dict(status="stale"))

    def test_guest_cannot_offer_an_input_feature_without_exact_opt_in(self):
        program = self.root / "press.py"
        for field in ("edit", "choices", "document"):
            program.write_text(f"""
API = dict(view=1)
API["graph.edit"] = 1
API["input.{field}"] = True
def view(path, event):
    event["features"].append("input.{field}/1")
    extras = dict(edit=dict(initial="", max=32), choices=[dict(label="A", value="a")], document=dict(maxBytes=64))
    item = dict(id="title", label="Name", input="Title")
    item["{field}"] = extras["{field}"]
    return dict(revision=1, title="Publish", rows=[], actions=(item,))
""")
            name = "press." + field
            review = lab.Review(name, sha256(program.read_bytes()).hexdigest(),
                                "demo", (("one", "a"), ("two", "b")), (), 1, 1)
            self.sdk.install(review, program)
            viewer = views.Views(self.sdk, "demo", [name])
            with self.subTest(field=field), self.assertRaises((EOFError, views.ProtocolError)):
                viewer.request(dict(self.page, provider=name, op="view"))

    def test_graph_edit_is_an_offered_input_on_a_fresh_view(self):
        program = self.root / "press.py"
        program.write_text("""
API = {"view": 1, "command": 1, "graph.edit": 1}
def view(path, event):
    assert event["features"] == ["graph.edit/1"]
    return dict(revision=1, title="Publish", rows=[],
        graph=[dict(id=k, label=k, after=[]) for k in ("copy", "art", "print", "bind", "ship")],
        graphEdit=dict(action="wait", max=2, editable=["ship", "bind"],
            allowed=[dict(id="ship", choices=["bind", "print", "art"]),
                     dict(id="bind", choices=["print"])]),
        actions=[dict(id="wait", label="Save", input="Prerequisites")])
def command(path, event):
    assert event["features"] == ["graph.edit/1"]
    assert event["value"] in ("ship print bind", "bind")
    return {"status": "applied"}
""")
        name = "press.editions"
        review = lab.Review(name, sha256(program.read_bytes()).hexdigest(),
                            "demo", (("one", "a"), ("two", "b")), (), 1, 1)
        self.sdk.install(review, program)
        viewer = views.Views(self.sdk, "demo", [name])
        page = dict(self.page, provider=name)
        token = viewer.request(dict(page, op="view"))["token"]
        event = dict(page, op="command", token=token, id="wait")
        for value in ("copy", "ship copy", "ship bind print", "ship print print", "bind ship",
                      "ship  bind", "ship art print bind", "ship ship", "bind art", "ship bad"):
            with self.subTest(value=value), self.assertRaises(views.ProtocolError):
                viewer.request(dict(event, value=value))
        self.assertEqual(viewer.request(dict(event, value="ship print bind")), {"status": "applied"})
        self.assertEqual(viewer.request(dict(event, value="bind")), {"status": "stale"})
        event["token"] = viewer.request(dict(page, op="view"))["token"]
        self.assertEqual(viewer.request(dict(event, value="bind")), {"status": "applied"})

    def test_graph_edit_descriptor_is_bounded_and_unambiguous(self):
        nodes = [dict(id=str(n), label="Part", after=[]) for n in range(64)]
        nodes[2]["after"] = ["0"]
        action = dict(id="save", label="Save", input="Wait for")
        edit = dict(action="save", max=8, editable=["2"])
        view = dict(revision=1, title="Parts", rows=[], graph=nodes, actions=[action], graphEdit=edit)
        views.validate(view)
        readonly = dict(max=8, editable=[])
        views.validate(dict(view, actions=[], graphEdit=readonly))
        with self.assertRaises(views.ProtocolError):
            views.validate(dict(view, graphEdit=dict(readonly, allowed=[])))
        for changes in (dict(graph=nodes + [dict(nodes[0], id="64")]), dict(graph=nodes[::-1]),
                        dict(graph=[*nodes[:-1], dict(nodes[-1], id="123456789")]),
                        dict(actions=[dict(id="save", label="Save")])):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(view, **changes))
        for patch_fields in (dict(max=True), dict(max=9), dict(editable=["2", "2"]),
                             dict(editable=[]), dict(editable=["x"]), dict(action="missing"),
                             dict(allowed=[]), dict(allowed=[dict(id="3", choices=["0"])]),
                             *(dict(allowed=[dict(id="2", choices=c)]) for c in
                               ([], ["0", "0"], ["1"], ["0", "3"], ["0", "x"]))):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(view, graphEdit=dict(edit, **patch_fields)))

    def test_simulator_never_accepts_member_selections(self):
        context = dict(self.tab, selection="member." + "a"*32)
        with patch.object(self.sdk, "invoke") as invoke:
            for req in (dict(context, op="view"), dict(context, op="command", token=self.token, id="next"),
                        dict(context, op="outcome", token=self.token)):
                with self.assertRaises(views.ProtocolError):
                    self.ui.request(req)
            invoke.assert_not_called()

    def test_exact_binding_and_single_use(self):
        page, tab = self.click(self.page), self.click(self.tab)
        for wrong in (dict(page, **self.tab), dict(tab, selection="2"*32)):
            self.assertEqual(self.ui.request(wrong)["status"], "stale")
        for bad in (dict(page, id="run"), dict(page, value="anything"), dict(page, extra=True)):
            with self.assertRaises(views.ProtocolError):
                self.ui.request(bad)
        self.assertEqual(self.ui.request(page)["status"], "applied")
        self.assertEqual(self.ui.request(page)["status"], "stale")
        self.assertEqual(self.ui.request(tab)["status"], "stale")
        old = self.click(self.page)
        self.sdk.remove(self.token)
        self.sdk.install(self.review, self.program)
        self.assertEqual(self.ui.request(old)["status"], "stale")

    def test_lost_before_guest_commit_does_not_block_the_next_command(self):
        relay = Path(__file__).resolve().parents[3] / "examples/relay/relay.py"
        for program in (self.program, relay):
            with self.subTest(program=program.name):
                self.sdk.remove(self.token)
                review = lab.Review("sea.tide", sha256(program.read_bytes()).hexdigest(),
                                    "demo", (("one", "a"), ("two", "b")), (), 1, 1)
                self.token = self.sdk.install(review, program)
                click = self.click(self.page)
                other = self.click(self.tab)
                call = self.sdk.invoke

                def lost(token, method, event):
                    if method == "command":
                        raise EOFError
                    return call(token, method, event)

                with patch.object(self.sdk, "invoke", lost), self.assertRaises(EOFError):
                    self.ui.request(click)
                self.host.close()
                self.open()
                lookup = dict(self.page, op="outcome", token=click["token"])
                self.assertEqual(self.ui.request(other), {"status": "stale"})
                self.assertEqual(self.ui.request(lookup), {"status": "refused"})
                self.assertEqual(self.ui.request(other), {"status": "stale"})
                self.assertEqual(self.ui.request(click), {"status": "stale"})
                self.assertEqual(self.ui.request(self.click(self.page)), {"status": "applied"})
                self.assertEqual(self.ui.request(lookup), {"status": "refused"})

    def test_lost_after_commit_reopen_and_reconcile(self):
        click = self.click(self.tab)
        call = self.sdk.invoke

        def lost(token, method, event):
            reply = call(token, method, event)
            if method == "command":
                raise EOFError
            return reply

        with patch.object(self.sdk, "invoke", lost), self.assertRaises(EOFError):
            self.ui.request(click)
        self.host.close()
        self.open()
        snapshot = self.view(self.page)
        self.assertEqual(snapshot["view"]["rows"][0]["value"], "East")
        self.assertEqual(snapshot["unresolved"]["token"], click["token"])
        self.assertEqual(self.ui.request(self.click(self.page))["status"], "stale")
        with self.assertRaisesRegex(views.ProtocolError, "outstanding"):
            self.sdk.upgrade(self.token, self.program, self.review.digest, 1)
        result = dict(self.tab, op="outcome", token=click["token"])
        self.assertEqual(self.ui.request(result)["status"], "applied")
        self.assertEqual(self.ui.request(result)["status"], "applied")
        self.assertNotIn("unresolved", self.view(self.page))
        self.assertEqual(self.view(self.tab)["view"]["rows"][0]["value"], "East")

    def test_lost_before_admission_closes_original_offer(self):
        click = self.click(self.page)
        check = dict(self.page, op="outcome", token=click["token"])
        self.assertEqual(self.ui.request(check)["status"], "stale")
        self.assertEqual(self.ui.request(click)["status"], "stale")
        self.assertEqual(self.ui.request(dict(check, token="d"*32))["status"], "unknown")

    def test_long_open_offer_gets_a_new_receipt_slot(self):
        click = self.click(self.page)
        with self.host.db:
            self.host.db.executemany("INSERT INTO view_tickets VALUES(?,?,?,?,?,?,'applied')",
                                     ((lab.opaque(), self.token, "tab", lab.opaque(), "test", 0)
                                      for _ in range(256)))
        self.assertEqual(self.ui.request(click)["status"], "applied")
        self.assertEqual(self.ui.request(dict(self.page, op="outcome",
                                              token=click["token"]))["status"], "applied")
        self.assertEqual(self.host.row("SELECT count(*) FROM view_tickets")[0], 256)

    def test_unsupported_method_and_graph_bounds(self):
        with self.assertRaisesRegex(views.ProtocolError, "unsupported migrate/1"):
            self.sdk.upgrade(self.token, self.program, self.review.digest, 2)
        view = self.view(self.page)["view"]
        node = dict(id="x", label="First", after=[])
        views.validate(dict(view, graph=[node]))
        for patch_fields in (dict(graph=[]), dict(graph=[node]*13),
                             dict(graph=[dict(node, after=["y"]), dict(node, id="y", after=["x"])]),
                             dict(title="Bad\u202e"), dict(revision=True), dict(rows=view["rows"]*5)):
            with self.assertRaises(views.ProtocolError):
                views.validate(dict(view, **patch_fields))
