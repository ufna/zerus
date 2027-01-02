"""Document payloads stay outside terminal input and the tick's reservation index."""
from contextlib import closing
import json
import unittest
from unittest.mock import patch

if __package__:
    from . import channel, session_host as host, test_session_host as fixtures
else:
    import channel
    import session_host as host
    import test_session_host as fixtures


HEADER = (b'# zerus-provider: {"id":"fixture.demo","name":"Fixture","api":"provider.session/1",'
          b'"targets":"2","documentBytes":"65536"}\n')
FULL = '水\n' * 16384


class Documents(unittest.TestCase):
    setUp = fixtures.Operator.setUp
    fake = fixtures.Operator.fake
    install = fixtures.Operator.install
    start = fixtures.Operator.start
    existing = fixtures.Operator.existing

    def prepare(self):
        self.program.write_bytes(HEADER + self.program.read_bytes())
        self.review["sha256"] = host._hash(self.program.read_bytes())

    def bind(self):
        self.prepare()
        self.origin = self.existing()
        self.transport.side_effect = lambda argv, data: (
            b'{"sessionAuthority":{"api":"session.owner/1","existingSession":true,"documentBytes":65536}}'
            if argv[-1] == "--describe" else self.fake(argv, data))
        h = self.install()
        self.start(0)
        row = h.db.execute("SELECT * FROM effects").fetchone()
        h._record(row, "confirmed", origin=host._bytes(self.origin))
        self.send = dict(op="send", session=row["handle"], id="job", text="Review",
                         document=FULL, resultDocumentBytes=65536)
        return h

    def test_strict_opt_in_for_both_sides(self):
        for size in (b'65536', b'null', b'"65535"', b'"065536"', b'"65536","documentBytes":"65536"'):
            with self.assertRaises(ValueError):
                host.Host.session_envelope(HEADER.replace(b'"65536"', size))
        self.prepare()
        with closing(host.Host.prepare(self.root, self.program, self.review, cli=self.cli)) as h:
            with self.assertRaises(host.UnsupportedSettings):
                h.enroll()
            self.assertFalse(h.db.execute("SELECT attempted FROM owners").fetchone()[0])

    def test_legacy_installation_refuses_before_charging(self):
        h = self.install()
        for option in (dict(document="x"), dict(resultDocumentBytes=65536)):
            request = dict(op="send", session="a"*32, id="job", text="Review", **option)
            self.assertEqual(self.port(request)["reason"], "invalid")
        self.assertEqual(h.audit(), [])

    def test_invalid_payloads_and_lookup_conflict(self):
        h = self.bind()
        for changes in (dict(resultDocumentBytes=1), dict(resultDocumentBytes=True), dict(documentSha256="a"*64),
                        dict(resultTextBytes=384), dict(document=None), dict(document=""), dict(document=FULL+"a"),
                        dict(document="\ufeffx"), dict(document="a\x00"), dict(document="a\ud800")):
            self.assertEqual(self.port(dict(self.send, **changes))["reason"], "invalid")
        self.assertEqual(len(h.audit()), 1)
        self.port(self.send)
        for changes in (dict(text="different"), dict(document=FULL.rstrip()), dict(document=FULL.replace("水", "字"))):
            lookup = dict(op="receipt", request=dict(self.send, **changes))
            self.assertEqual(self.port(lookup)["reason"], "conflict")
        self.assertEqual(len(h.audit()), 2)
        self.assertNotIn("水", json.dumps(h.audit(), ensure_ascii=False))

    def test_document_damage_stops_delivery(self):
        h = self.bind()
        self.port(self.send)
        row = h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()
        self.assertLess(len(row["body"]), 300)
        self.assertEqual(json.loads(row["body"])["documentSha256"], host._hash(FULL.encode()))
        with h.db:
            h.db.execute("UPDATE session_documents SET assignment='changed'")
        with patch.object(h, "_call", return_value=dict(self.origin, activity="idle")), \
                patch.object(h, "_origin", return_value=self.origin), patch.object(h, "_provider") as call:
            with self.assertRaisesRegex(RuntimeError, "invalid assignment"):
                h._send(row, self.machine, {})
            call.assert_not_called()

    def test_bad_reply_never_publishes_an_answer_or_a_second_delivery(self):
        h = self.bind()
        self.port(dict(op="events", after=0))
        self.port(self.send)

        def job():
            return h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()

        h._record(job(), "confirmed", delivery="submitted", origin=host._bytes(self.origin))
        proof = dict(status="confirmed", active=True, value=0, document=FULL,
                     document_sha256=host._hash(FULL.encode()))
        for change in (dict(document_sha256="b"*64), dict(document=FULL+"x"), dict(text="two answers")):
            with patch.object(h, "_provider", return_value=dict(proof, **change)):
                self.assertIsNone(h._collect(job(), self.machine))
                self.assertIsNone(job()["result"])
        with patch.object(h, "_provider", return_value=proof):
            self.assertEqual(h._collect(job(), self.machine), "confirmed")
        self.assertEqual([e["kind"] for e in self.port(dict(op="events", after=0))["events"]], ["send", "result"])
        lookup = dict(op="receipt", request=self.send)
        self.assertEqual(self.port(lookup), dict(status="confirmed", result=0, resultDocument=FULL,
                                               resultDocumentSha256=proof["document_sha256"]))
        with h.db:
            h.db.execute("UPDATE effects SET result_text=NULL WHERE id='job'")
        self.assertEqual(self.port(lookup), {"status": "unknown"})
        with h.db:
            h.db.execute("UPDATE effects SET result_text=? WHERE id='job'", (proof["document_sha256"],))
            h.db.execute("UPDATE session_documents SET answer='changed'")
        self.assertEqual(self.port(lookup), {"status": "unknown"})
        h.revoke()
        self.assertEqual(self.port(lookup)["reason"], "inactive")
        h.remove()
        self.assertIsNone(h.db.execute("SELECT * FROM session_documents").fetchone())

    def test_omitted_answer_needs_its_original_reservation(self):
        h = self.bind()
        self.port(self.send)
        row = h.db.execute("SELECT * FROM effects WHERE id='job'").fetchone()
        h._record(row, "confirmed", result=1)
        lookup = dict(op="receipt", request=self.send)
        self.assertEqual(self.port(lookup), dict(status="confirmed", result=1))
        with h.db:
            h.db.execute("DELETE FROM session_documents")
        self.assertEqual(self.port(lookup), {"status": "unknown"})

    def test_owner_option_mismatch_cannot_starve_another_session(self):
        h = self.bind()
        self.port(self.send)
        self.start(1)
        for mismatch in (dict(document_sha256="b"*64), dict(result_document_bytes=1)):
            reply = dict(ticket=host._uuid(), document_sha256=host._hash(FULL.encode()), result_document_bytes=65536)
            reply.update(mismatch)
            with patch.object(h, "_call", return_value=dict(self.origin, activity="idle")), \
                    patch.object(h, "_origin", return_value=self.origin), \
                    patch.object(h, "_provider", return_value=reply) as provider, patch.object(h, "_launch") as launch:
                h.pump()
                launch.assert_called_once()
                self.assertEqual([call.args[1] for call in provider.call_args_list], ["expect"])
                self.assertEqual(h.db.execute("SELECT state FROM effects WHERE id='job'").fetchone()[0], "reserved")

    def test_document_exemption_cannot_grow_other_frames(self):
        frame = dict(step="x", call=dict(op="send", document="\\"*65536))
        channel._frame(frame, channel._session_limit(frame))
        for bad in (dict(step="x", done=frame["call"]), dict(frame, other="y"),
                    dict(frame, call=dict(frame["call"], text="x"*4096))):
            with self.assertRaises(channel.ProtocolError):
                channel._frame(bad, channel._session_limit(bad))
