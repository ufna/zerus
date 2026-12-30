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
