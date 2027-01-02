"""The installed port, with deterministic owner observations and real SQLite journals."""

import json
import time
import unittest
from unittest.mock import patch

if __package__:
    from . import session_events as feed, session_host as host, test_session_host as fixtures
else:
    import session_events as feed
    import session_host as host
    import test_session_host as fixtures


class Stream(unittest.TestCase):
    setUp = fixtures.Operator.setUp
    fake = fixtures.Operator.fake
    install = fixtures.Operator.install
    start = fixtures.Operator.start
    existing = fixtures.Operator.existing

    def events(self, after=0):
        return self.port(dict(op="events", after=after))

    def snapshot(self):
        return self.port(dict(op="snapshot"))

    def bind(self):
        self.origin = self.existing()
        h = self.install()
        self.assertFalse(feed.enabled(h))
        self.assertEqual(self.events(), {"cursor": 0, "events": [], "gap": False})
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed", origin=host._bytes(self.origin))
        self.handle = row["handle"]
        self.h = h
        return h

    def poll(self, page, authority=None):
        h = self.h
        with h.db:
            h.db.execute("UPDATE event_sources SET checked=0")
        api = dict(api="session.owner/1", events=1) if authority is None else authority
        with patch.object(h, "_call", return_value={"sessionAuthority": api}), \
                patch.object(h, "_event_page", side_effect=[page]) as owner:
            feed.pump(h, time.monotonic() + 1)
        return owner

    def test_redacted_ordered_replay_without_receipt_authority(self):
        h = self.bind()
        baseline = self.poll(dict(cursor=630, gap=False, events=[]))
        self.assertIsNone(baseline.call_args.args[2]["after"])
        send = dict(op="send", id="work", session=self.handle, text="private")
        self.port(send)
        row = h.db.execute("SELECT * FROM effects WHERE id='work'").fetchone()
        h._record(row, "confirmed", delivery="submitted")
        self.assertEqual(self.snapshot()["sessions"][0]["active"], "work")
        page = dict(cursor=800, gap=False, events=[
            dict(seq=651, kind="turn_started"), dict(seq=771, kind="attention"),
            dict(seq=778, kind="attention_cleared"), dict(seq=798, kind="turn_ended")])
        query = self.poll(page).call_args.args[2]
        self.assertEqual(query["after"], 630)
        self.assertEqual(query["origin"], self.origin)
        self.assertEqual(query["owner"], self.machine)
        self.assertEqual(query["target"], self.targets[0])
        self.assertNotIn("result", self.port(dict(op="receipt", request=send)))
        self.assertEqual(self.snapshot()["sessions"][0]["active"], "work")
        row = h.db.execute("SELECT * FROM effects WHERE id='work'").fetchone()
        h._record(row, "confirmed", result=0)
        answer = self.events()
        self.assertEqual(answer, self.events())
        self.assertEqual([r["kind"] for r in answer["events"]], [
            "start", "send", "turn_started", "attention", "attention_cleared", "turn_ended", "result"])
        self.assertEqual([r["seq"] for r in answer["events"]], list(range(1, 8)))
        self.assertIsNone(self.snapshot()["sessions"][0]["active"])
        self.assertEqual(self.events(7), dict(cursor=7, events=[], gap=False))
        self.assertEqual([e["id"] for e in answer["events"]], ["0", "work"] + [None]*4 + ["work"])
        for secret in ("private", self.origin["name"], self.machine, self.origin["run_id"], query["key"]):
            self.assertNotIn(secret, json.dumps([answer, self.snapshot()]))
        h.close()
        new = host.Host(self.root, cli=self.cli)
        self.addCleanup(new.close)
        self.assertEqual(new.db.execute("SELECT cursor FROM event_sources").fetchone()[0], 800)
        self.port = new.connect(new.generation)
        self.assertEqual(self.events(), answer)
        self.assertEqual(new.db.execute("SELECT budget FROM installation").fetchone()[0], 4)
        new.revoke()
        self.assertEqual(self.events()["reason"], "inactive")
        self.assertEqual(self.snapshot()["reason"], "inactive")

    def test_native_gap_failed_and_untrusted_pages(self):
        self.bind()
        self.assertFalse(self.poll(None, {"api": "session.owner/1", "events": True}).called)
        self.assertEqual(self.snapshot()["sessions"][0]["source"], "unsupported")
        self.poll(dict(cursor=81, gap=False, events=[]))
        for page in [TimeoutError(), dict(cursor=100, gap=False, events=[dict(seq=83, kind="prompt")]),
                     dict(cursor=2, gap=False, events=[]), dict(cursor=99, gap=False, events=[
                         dict(seq=91, kind="attention"), dict(seq=91, kind="turn_ended")]),
                     dict(cursor=88, gap=1, events=[]), dict(cursor=88, gap=False, events=[
                         dict(seq=87, kind="turn_started", body="private")])]:
            self.assertEqual(self.poll(page).call_args.args[2]["after"], 81)
            self.assertEqual(self.snapshot()["sessions"][0]["source"], "unavailable")
            self.assertEqual(self.events(1)["events"], [])
        self.poll(dict(cursor=1200, gap=True, events=[]))
        self.assertEqual(self.events(1), {"gap": True})
        snap = self.snapshot()
        self.assertEqual(self.poll(dict(cursor=1201, gap=False, events=[
            dict(seq=1201, kind="turn_started")])).call_args.args[2]["after"], 1200)
        self.assertEqual(self.events(snap["cursor"])["events"][0]["kind"], "turn_started")
        self.assertEqual(self.snapshot()["sessions"][0]["last"], "turn_started")

    def test_bounded_pages_and_retention(self):
        h = self.bind()
        with h.db:
            feed._write(h.db, [("refused", self.handle, "x"*64)]*(feed.WINDOW + 2))
        self.assertEqual(h.db.execute("SELECT count(*) FROM session_events").fetchone()[0], feed.WINDOW)
        self.assertEqual(self.events(2), {"gap": True})
        self.assertEqual(self.events(9999), {"gap": True})
        page = self.events(3)
        self.assertEqual(len(page["events"]), feed.PAGE)
        self.assertEqual(self.events(page["cursor"])["events"][0]["seq"], 4+feed.PAGE)
        host.channel._frame(page)
        self.assertEqual(self.events(self.snapshot()["cursor"])["events"], [])
        for bad in (-1, 2**63, 1.0, False, None, "1"):
            self.assertEqual(self.events(bad)["reason"], "invalid")
        self.assertEqual(self.port(dict(op="snapshot", session=self.handle))["reason"], "invalid")

    def test_late_baseline_after_first_message_reports_a_gap(self):
        h = self.bind()
        self.port(dict(op="send", id="work", session=self.handle, text="probe"))
        row = h.db.execute("SELECT * FROM effects WHERE id='work'").fetchone()
        self.poll(TimeoutError())
        h._record(row, "unknown")
        # A first Codex result can promote the handle before polling recovers.
        h._record(dict(row, state="unknown"), "confirmed", result=1)
        cursor = self.snapshot()["cursor"]
        self.poll(dict(cursor=90, events=[], gap=False))
        self.assertEqual(self.events(cursor), {"gap": True})
        fresh = self.snapshot()["cursor"]
        self.poll(dict(cursor=91, events=[], gap=False))
        self.assertEqual(self.events(fresh), dict(events=[], cursor=fresh, gap=False))

    def test_provisional_exit_needs_exact_run_and_never_completes_the_job(self):
        h = self.bind()
        provisional = dict(self.origin, conversation_id="")
        with h.db:
            h.db.execute("UPDATE effects SET origin=?", (host._bytes(provisional),))
        self.poll(dict(cursor=4, events=[], gap=False))
        self.port(dict(op="send", id="work", session=self.handle, text="first"))
        for field in ("run_id", "session_id", "launch_id", None):
            with h.db:
                h.db.execute("UPDATE event_sources SET checked=0")
            observed = dict(self.origin, agent="codex", process_state="exited")
            if field:
                observed[field] = "changed"
            with patch.object(h, "_call", return_value=observed):
                feed.pump(h, time.monotonic() + 1)
            self.assertEqual(self.snapshot()["sessions"][0]["active"], "work")
            self.assertEqual([e["kind"] for e in self.events(1)["events"]], [] if field else ["exit"])

    def test_poll_cannot_outrun_revocation(self):
        h = self.bind()
        self.poll(dict(cursor=20, gap=False, events=[]))
        with h.db:
            h.db.execute("UPDATE event_sources SET checked=0")
        def late(*_):
            h.revoke()
            return dict(cursor=31, gap=False, events=[dict(seq=30, kind="turn_started")])
        with patch.object(h, "_event_page", side_effect=late):
            feed.pump(h, time.monotonic()+1)
        self.assertEqual(h.db.execute("SELECT cursor FROM event_sources").fetchone()[0], 20)
        self.assertEqual(h.db.execute("SELECT cursor FROM event_stream").fetchone()[0], 1)
