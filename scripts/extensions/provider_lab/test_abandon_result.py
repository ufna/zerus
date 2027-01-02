"""Trusted result closure over disposable stores and scripted session owners."""

from contextlib import closing
import json
import unittest
from unittest.mock import call, patch

if __package__:
    from . import protocol, session_host as host, test_session_host as fixtures
else:
    import protocol
    import session_host as host
    import test_session_host as fixtures


WAITING = dict(status="waiting", active=True)
ACK = dict(status="abandoned", active=False)


class AbandonResult(unittest.TestCase):
    def submit(self, *, first=False):
        f = self.fixture = fixtures.Operator()
        self.addCleanup(f.doCleanups)
        f.setUp()
        if first:
            h = f.install()
            snap, api, origin = f.fresh(h)
            with patch.object(h, "_call", side_effect=[snap, api, origin]):
                h.pump()
            checks = [snap, api]
        else:
            origin = f.existing()
            h = f.install()
            f.start(0)
            attached = dict(status="attached", owner=f.machine, request=h.audit()[0]["request"], origin=origin)
            with patch.object(h, "_provider", return_value=attached):
                h.pump()
            checks = [dict(origin, activity="idle"), origin]

        self.job = dict(op="send", id="sample", text="Count matching parts", session=f.start(0)["session"])
        self.assertEqual(f.port(self.job), {"status": "unknown"})

        def send(machine, op, data):
            if op == "first":
                return origin
            if op == "expect":
                return dict(ticket=host._uuid())
            self.assertEqual(op, "send")
            return dict(origin, request_id=data["request"], status="submitted", transport="terminal",
                        digest=host._hash(data["wire"].encode()))

        with patch.object(h, "_call", side_effect=checks), patch.object(h, "_provider", side_effect=send):
            h.pump()
        row = h.audit()[1]
        self.assertEqual((row["state"], row["delivery"]), ("confirmed", "submitted"))
        self.pins = (row["id"], row["request"], row["digest"], row["generation"])
        self.lookup = dict(h._owner(f.machine), request=row["request"], input_sha256=row["digest"])
        self.origin = origin
        return h

    def retired(self, h):
        port = h.connect(h.generation)
        self.assertEqual(h.abandon_result(*self.pins), {"status": "abandoned"})
        for request in (self.job, dict(op="receipt", request=self.job)):
            self.assertEqual(port(request), protocol.refused("abandoned"))
        self.assertEqual(port(dict(self.job, text="changed")), protocol.refused("conflict"))
        self.assertEqual(port(dict(self.job, id="next")), protocol.refused("session"))
        start, send = h.audit()
        self.assertEqual(start["state"], "confirmed")
        self.assertEqual((send["state"], send["delivery"], send["problem"], send["result"]),
                         ("refused", "submitted", "result_abandoned", None))
        self.assertEqual(h.db.execute("SELECT budget FROM installation").fetchone()[0],
                         self.fixture.review["limit"] - 2)

    def test_explicit_close_only_for_the_reviewed_request_and_handle(self):
        h = self.submit()
        f = self.fixture
        self.assertEqual(f.port(dict(op="abandon_result", id="sample")), protocol.refused("invalid"))
        with patch.object(h, "_provider", side_effect=[WAITING, ACK]) as owner:
            self.retired(h)
            h.pump()
        self.assertEqual(owner.call_args_list, [call(f.machine, op, self.lookup) for op in ("receipt", "abandon")])
        decision = h.control()[-1]
        self.assertEqual((decision["action"], decision["outcome"], decision["request"], decision["input_digest"]),
                         ("abandon_result", "approved", *self.pins[1:3]))
        self.assertEqual(f.start(0)["session"], self.job["session"])
        self.assertEqual(f.start(1), {"status": "unknown"})

    def test_interruption_after_owner_commit_pump_retires_first_without_promoting_late_answer(self):
        h = self.submit(first=True)
        with patch.object(h, "_provider", side_effect=[WAITING, KeyboardInterrupt()]), \
                self.assertRaises(KeyboardInterrupt):
            h.abandon_result(*self.pins)
        h.close()
        with closing(host.Host(h.root, cli=h.cli)) as reopened, \
                patch.object(reopened, "_provider", return_value=dict(ACK, late=1)) as owner:
            reopened.pump()
            reopened.pump()
            self.retired(reopened)
            owner.assert_called_once_with(self.fixture.machine, "receipt", self.lookup)
            origin, = reopened.db.execute("SELECT origin FROM effects WHERE op='start'").fetchone()
            self.assertEqual(json.loads(origin), self.origin)

    def test_result_wins_race_through_normal_publication_hook_and_promotes_first(self):
        h = self.submit(first=True)
        after = dict(self.origin, conversation_id=host._uuid(), fingerprint="b"*64)
        answer = dict(status="confirmed", active=True, value=0, origin=after)
        with patch.object(h, "_provider", side_effect=[WAITING, OSError("settled"), answer]) as owner, \
                patch.object(h, "_record", wraps=h._record) as record:
            for _ in range(2):
                self.assertEqual(h.abandon_result(*self.pins), {"status": "confirmed"})
            record.assert_called_once()
            self.assertEqual(record.call_args.kwargs["result"], 0)
            self.assertEqual([c.args[1] for c in owner.call_args_list], ["receipt", "abandon", "receipt"])
        self.assertEqual(self.fixture.port(self.job), {"status": "confirmed", "result": 0})
        origin, = h.db.execute("SELECT origin FROM effects WHERE op='start'").fetchone()
        self.assertEqual(json.loads(origin), after)
        self.assertEqual(self.fixture.port(dict(self.job, id="next")), {"status": "unknown"})

    def test_lost_ack_recovers_by_receipt_only(self):
        h = self.submit()
        with patch.object(h, "_provider", side_effect=[WAITING, TimeoutError(), dict(ACK, late=None)]) as owner:
            self.retired(h)
            self.assertEqual([c.args[1] for c in owner.call_args_list], ["receipt", "abandon", "receipt"])

    def test_already_answered_owner_requires_only_a_read(self):
        h = self.submit()
        answer = dict(status="confirmed", active=True, value=2**32-1)
        with patch.object(h, "_provider", return_value=answer) as owner:
            self.assertEqual(h.abandon_result(*self.pins), {"status": "confirmed"})
            owner.assert_called_once_with(self.fixture.machine, "receipt", self.lookup)
        self.assertEqual(self.fixture.port(self.job), {"status": "confirmed", "result": answer["value"]})
        self.assertEqual([record["action"] for record in h.control()], ["install"])

    def test_bad_evidence_never_closes_a_result_or_exposes_a_late_answer(self):
        h = self.submit()
        for proof in (None, {}, dict(WAITING, active=1), dict(WAITING, extra=True),
                      dict(status="closed", active=False, late=1), ACK, dict(ACK, late=True),
                      dict(ACK, late=-1), dict(ACK, late=2**32), dict(ACK, late=1, value=1),
                      dict(status="confirmed", active=True, value=1, late=1)):
            with self.subTest(proof=proof), patch.object(h, "_provider", return_value=proof) as owner:
                with self.assertRaises(ValueError):
                    h.abandon_result(*self.pins)
                owner.assert_called_once_with(self.fixture.machine, "receipt", self.lookup)
        with patch.object(h, "_provider", side_effect=[WAITING, dict(ACK, active=0), WAITING,
                                                      dict(ACK, late=False), WAITING]) as owner:
            with self.assertRaises(ValueError):
                h.abandon_result(*self.pins)
            h.pump()
            h.pump()
            self.assertEqual([c.args[1] for c in owner.call_args_list].count("abandon"), 1)
        self.assertEqual(self.fixture.port(self.job), {"status": "confirmed"})
        self.assertEqual(self.fixture.port(dict(self.job, id="again")), protocol.refused("busy"))
        with patch.object(h, "_provider", side_effect=[WAITING, ACK]):
            self.retired(h)

    def test_wrong_pins_pending_input_update_or_unknown_delivery_cannot_contact_owner(self):
        h = self.submit()
        with patch.object(h, "_provider") as owner:
            for i, wrong in enumerate(("0", host._uuid(), "0"*64, host._uuid())):
                with self.subTest(i=i), self.assertRaises(ValueError):
                    h.abandon_result(*self.pins[:i], wrong, *self.pins[i+1:])
            for guard in (patch.object(h, "unsettled", return_value=True),
                          patch.object(host.session_update, "pending", return_value=True)):
                with guard, self.assertRaises(ValueError):
                    h.abandon_result(*self.pins)
            for field, value in (("generation", host._uuid()), ("program_digest", "1"*64), ("handle", "f"*32),
                                 ("wire_digest", "1"*64), ("delivery", "unknown"), ("state", "unknown")):
                with self.subTest(field=field), self.assertRaises(ValueError), h.db:
                    h.db.execute(f"UPDATE effects SET {field}=? WHERE op='send'", (value,))
                    h.abandon_result(*self.pins)
            owner.assert_not_called()
        with h.db:
            h.db.execute("UPDATE effects SET state='unknown', delivery=NULL WHERE op='send'")
        row = h.db.execute("SELECT * FROM effects WHERE op='send'").fetchone()
        with patch.object(h, "_provider", return_value=dict(ACK, late=None)):
            h._collect(row, self.fixture.machine)
        self.assertEqual(self.fixture.port(self.job), {"status": "unknown"})
        self.assertIsNone(h.audit()[1]["delivery"])

    def test_concurrent_revoke_fences_closure_after_waiting_proof(self):
        h = self.submit()

        def fence(machine, op, data):
            self.assertEqual(op, "receipt")
            with h.db:
                h.db.execute("UPDATE installation SET state='closing'")
            return WAITING

        with patch.object(h, "_provider", side_effect=fence) as owner, self.assertRaises(ValueError):
            h.abandon_result(*self.pins)
        owner.assert_called_once()
        self.assertEqual(h.audit()[1]["state"], "confirmed")
        self.assertEqual(self.fixture.port(self.job), protocol.refused("inactive"))


if __name__ == "__main__":
    unittest.main()
