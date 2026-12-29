"""Exercise the proposed contract, including failures hidden by the happy path."""

from contextlib import closing
from dataclasses import replace
import json
from pathlib import Path
import tempfile
import unittest

if __package__:
    from . import lab, tide, trial
else:
    import lab
    import tide
    import trial


def receipt(request):
    return {"op": "receipt", "request": request}


class AdmissionTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.host = lab.Lab(self.root / "host")
        self.addCleanup(lambda: self.host.close())
        self.review = lab.Review("one.sample", "a" * 64, "orchard",
                                 (("west", "a"), ("east", "b")),
                                 tuple(lab.VERSIONS), 2, 20, 7200)
        self.gen = self.host.trust(self.review)
        self.call = self.host.connect(self.gen)
        self.a, self.b = self.call({"op": "targets"})["targets"]

    def restart(self):
        self.host.close()
        self.host = lab.Lab(self.root / "host")
        self.call = self.host.connect(self.gen)

    def start(self):
        return self.call(dict(op="start", id="start", target=self.a))["session"]

    def test_scoped_decision_and_versions(self):
        for name, version in (("role", (1, 0)), ("send", (2, 0)), ("send", (1, 1)),
                              ("receipt", (1, 0))):
            with self.assertRaises(ValueError):
                lab.negotiate({name: version})
        other = self.host.trust(replace(self.review, project="other"))
        foreign = self.host.connect(other)
        self.assertEqual(foreign(dict(op="start", target=self.a, id="a")), lab.refused("target"))
        session = self.start()
        self.assertEqual(foreign(dict(op="send", session=session, id="s", text="test")),
                         lab.refused("session"))
        self.assertEqual(foreign(receipt(dict(op="start", id="start", target=self.a))),
                         {"status": "absent"})
        for obj in (dict(op="start", id="bad", target=self.a, account="other"),
                    dict(op="send", id="s", text="a", session=session, generation=other),
                    dict(op="send", id="s", text="é" * 129, session=session),
                    dict(op="events", after=True), dict(op="events", after=-1),
                    dict(op="result", id="s", code=1), dict(op="trust")):
            self.assertEqual(self.call(obj), lab.refused("input"))
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 1)

    def test_receipt_is_not_an_effect_acknowledgement(self):
        gen = self.host.trust(replace(self.review, package="other.sample",
                                      operations=("targets", "start", "send")))
        call = self.host.connect(gen)
        target = call(dict(op="targets"))["targets"][0]
        session = call(dict(op="start", id="x", target=target))["session"]
        send = dict(op="send", id="s", text="example", session=session)
        self.assertEqual(call(send), {"status": "confirmed"})
        self.assertTrue(self.host.result(gen, session, "s", 77))
        self.assertEqual(call(send), {"status": "confirmed"})
        self.assertEqual(call(receipt(send)), lab.refused("scope"))
        self.assertEqual(call(dict(op="events", after=0)), lab.refused("scope"))
        self.assertEqual(call(dict(send, text="changed")), lab.refused("conflict"))

    def test_receipt_requires_one_complete_effect(self):
        start = dict(op="start", id="start", target=self.a)
        self.start()
        for invalid in (dict(op="receipt", id="start"), dict(receipt(start), id="start"),
                        receipt(None), receipt(receipt(start)), receipt(dict(op="targets")),
                        receipt(dict(op="start", id="start")), receipt(dict(start, extra=True)),
                        receipt(dict(start, target="bad"))):
            with self.subTest(invalid=invalid):
                self.assertEqual(self.call(invalid), lab.refused("input"))
        self.assertEqual(self.call(receipt(dict(start, id="absent"))), {"status": "absent"})
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 1)

    def test_receipt_checks_exact_input_after_restart(self):
        start = dict(op="start", id="start", target=self.a)
        session = self.call(start)["session"]
        send = dict(op="send", id="s", session=session, text="original")
        self.call(send)
        self.assertTrue(self.host.result(self.gen, session, "s", 77))
        self.call(dict(send, id="next"))
        interrupt = dict(op="interrupt", id="stop", session=session, expected="next")
        self.call(interrupt)
        self.restart()
        for changed in (dict(start, target=self.b), dict(send, text="changed"),
                        dict(send, session=self.b), dict(start, id="s"),
                        dict(interrupt, expected="s")):
            with self.subTest(changed=changed):
                self.assertEqual(self.call(receipt(changed)), lab.refused("conflict"))
        self.assertEqual(self.call(receipt(start))["session"], session)
        reordered = dict(reversed(list(send.items())))
        self.assertEqual(self.call(receipt(reordered)), {"status": "confirmed", "result": 77})
        self.assertEqual(self.call(receipt(interrupt)), {"status": "confirmed"})
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 4)

    def test_provider_recovers_pending_send_after_restart(self):
        path = self.root / "tide"
        tide.step(path, self.call)
        self.host.crash = "confirmed"
        with self.assertRaises(lab.Interrupted):
            tide.step(path, self.call)
        self.restart()
        seen = []

        def recover(request):
            seen.append(request)
            return self.call(request)

        self.assertEqual(tide.step(path, recover)["completed"], 0)
        self.assertEqual([req["op"] for req in seen], ["receipt"])
        pending = seen[0]["request"]
        self.assertTrue(self.host.result(self.gen, pending["session"], pending["id"], 1))
        self.assertEqual(tide.step(path, recover)["healthy"], 1)
        self.assertEqual(seen, [receipt(pending), receipt(pending)])
        self.assertEqual(self.host.row("SELECT count(*) FROM requests")[0], 2)

    def test_trust_survives_restart_and_elapsed_time_until_disabled(self):
        gen = self.host.trust(replace(self.review, package="other.sample", expires=None))
        target = self.host.connect(gen)(dict(op="targets"))["targets"][0]
        self.host.advance(90 * 86400)
        self.restart()
        call = self.host.connect(gen)
        request = dict(op="start", id="s", target=target)
        self.assertEqual(call(request)["status"], "confirmed")
        self.assertEqual(self.host.revoke(gen), "revoked")
        self.assertEqual(call(dict(request, id="t")), lab.refused("disabled"))

    def test_all_owners_share_one_hourly_budget(self):
        gen = self.host.trust(replace(self.review, package="other.sample", per_hour=1))
        call = self.host.connect(gen)
        a, b = call(dict(op="targets"))["targets"]
        first = dict(op="start", id="a", target=a)
        second = dict(op="start", id="b", target=b)
        with closing(lab.Lab(self.root / "host")) as other:
            remote = other.connect(gen)
            response = call(first)
            self.assertEqual(remote(first), response)
            self.assertEqual(remote(second), lab.refused("hourly"))
            self.host.advance(3599)
            self.assertEqual(remote(second), lab.refused("hourly"))
            self.host.advance(1)
            self.assertEqual(remote(second)["status"], "confirmed")
            self.assertEqual(call(dict(first, id="c")), lab.refused("parallel"))
            self.host.advance(3600)
            self.assertEqual(remote(first), lab.refused("disabled"))

    def test_revocation_persists_while_partitioned_and_fences_old_installations(self):
        session = self.start()
        self.host.partition("east")
        self.assertEqual(self.call(dict(op="start", id="east", target=self.b)),
                         lab.refused("target"))
        self.assertEqual(self.host.revoke(self.gen), "pending")
        self.restart()
        self.assertEqual(self.host.revoke(self.gen), "pending")
        request = dict(op="send", id="s", text="example", session=session)
        self.assertEqual(self.call(request), lab.refused("disabled"))
        with self.assertRaises(ValueError):
            self.host.trust(replace(self.review, digest="b" * 64))
        self.host.partition("east", offline=False)
        self.assertEqual(self.host.revoke(self.gen), "revoked")
        self.restart()
        self.assertEqual(self.call(request), lab.refused("disabled"))
        fresh = self.host.connect(self.host.trust(self.review))
        self.assertEqual(fresh(request), lab.refused("session"))
        self.assertEqual(fresh(receipt(dict(op="start", id="start", target=self.a))),
                         {"status": "absent"})

    def test_revocation_preserves_receipts_and_freezes_new_results(self):
        session = self.start()
        first = dict(op="send", id="first", session=session, text="one")
        pending = dict(first, id="pending", text="two")
        self.assertEqual(self.call(first), {"status": "confirmed"})
        self.assertTrue(self.host.result(self.gen, session, "first", 7))
        self.assertEqual(self.call(pending), {"status": "confirmed"})
        self.assertTrue(self.host.observe(self.gen, session, "pending", 1, "turn_started"))
        cursor = self.call({"op": "snapshot"})["cursor"]
        self.host.partition("west")
        self.assertEqual(self.host.revoke(self.gen), "pending")
        self.assertFalse(self.host.result(self.gen, session, "pending", 8))
        self.host.partition("west", offline=False)
        self.assertEqual(self.host.revoke(self.gen), "revoked")
        replacement = self.host.trust(self.review)
        self.restart()
        self.assertTrue(self.host.result(self.gen, session, "first", 7))
        self.assertFalse(self.host.result(self.gen, session, "first", 8))
        for code in (8, 9):
            self.assertFalse(self.host.result(self.gen, session, "pending", code))
        self.assertEqual(self.call(receipt(first)), lab.refused("disabled"))
        self.assertEqual(self.host.connect(replacement)(receipt(pending)), {"status": "absent"})
        rows = self.host.db.execute("SELECT id,status,result,late_result FROM requests "
                                    "WHERE gen=? AND op='send' ORDER BY id", (self.gen,))
        self.assertEqual(list(map(tuple, rows)), [("first", "confirmed", 7, None),
                                                 ("pending", "confirmed", None, 8)])
        self.assertEqual(self.host.row("SELECT active FROM sessions WHERE handle=?", session)[0],
                         "pending")
        self.assertIsNotNone(self.host.row("SELECT 1 FROM observations WHERE session=?", session))
        self.assertEqual(self.host.row("SELECT cursor FROM grants WHERE generation=?", self.gen)[0],
                         cursor)

    def test_result_rechecks_expiry_and_target_fence(self):
        for case in ("expiry", "fence"):
            with self.subTest(case=case):
                review = replace(self.review, package=case + ".sample", expires=self.host.now + 1)
                gen = self.host.trust(review)
                call = self.host.connect(gen)
                target = call({"op": "targets"})["targets"][0]
                session = call(dict(op="start", id="a", target=target))["session"]
                call(dict(op="send", id="b", session=session, text="sample"))
                if case == "expiry":
                    self.host.advance(1)
                else:
                    with self.host.db:
                        self.host.db.execute("UPDATE targets SET fenced=1 WHERE gen=?", (gen,))
                self.assertFalse(self.host.result(gen, session, "b", 7))
                self.assertEqual(self.host.row("SELECT cursor FROM grants WHERE generation=?",
                                               gen)[0], 2)

    def test_existing_request_rows_survive_the_late_result_upgrade(self):
        session = self.start()
        send = dict(op="send", id="first", session=session, text="sample")
        self.call(send)
        self.assertTrue(self.host.result(self.gen, session, "first", 7))
        self.host.db.executescript("""
            ALTER TABLE requests RENAME TO prior;
            CREATE TABLE requests (
              gen TEXT, id TEXT, input TEXT, op TEXT, session TEXT, at INTEGER,
              status TEXT, result INTEGER, cancelled INTEGER DEFAULT 0, PRIMARY KEY(gen, id)
            );
            INSERT INTO requests SELECT gen,id,input,op,session,at,status,result,cancelled FROM prior;
            DROP TABLE prior;
        """)
        self.restart()
        self.assertEqual(self.call(receipt(send)), {"status": "confirmed", "result": 7})
        self.assertEqual(self.call(dict(send, id="second")), {"status": "confirmed"})
        self.assertEqual(self.host.revoke(self.gen), "revoked")
        self.assertFalse(self.host.result(self.gen, session, "second", 9))
        self.assertEqual(self.host.row("SELECT late_result FROM requests WHERE id='second'")[0], 9)

    def test_old_attempt_cannot_advance_replacement(self):
        session = self.start()
        send = dict(op="send", id="first", session=session, text="message")
        self.call(send)
        self.assertEqual(self.call(dict(send, id="next")), lab.refused("busy"))
        interrupt = dict(op="interrupt", id="stop", session=session, expected="first")
        self.assertEqual(self.call(interrupt)["status"], "confirmed")
        self.assertTrue(self.call(receipt(send))["cancelled"])
        self.assertFalse(self.host.result(self.gen, session, "first", 1))
        self.call(dict(send, id="next"))
        self.assertEqual(self.call(dict(interrupt, id="late")), lab.refused("stale"))
        self.assertFalse(self.host.result(self.gen, self.a, "next", 1))
        self.assertTrue(self.host.result(self.gen, session, "next", 1))
        self.assertTrue(self.host.result(self.gen, session, "next", 1))
        self.assertFalse(self.host.result(self.gen, session, "next", 2))
        self.assertTrue(self.host.exit(self.gen, session))
        self.assertEqual(self.call(dict(send, id="other")), lab.refused("session"))

    def test_gap_requires_snapshot_and_separate_result_recovery(self):
        session = self.start()
        for i in range(10):
            rid = f"send-{i}"
            self.call(dict(op="send", id=rid, text="message", session=session))
            self.assertTrue(self.host.result(self.gen, session, rid, 1))
        self.restart()
        self.assertEqual(self.call(dict(op="events", after=0)), {"gap": True})
        snapshot = self.call(dict(op="snapshot"))
        self.assertEqual(snapshot["sessions"], [dict(handle=session, active=None)])
        first_send = dict(op="send", id="send-0", text="message", session=session)
        self.assertEqual(self.call(receipt(first_send))["result"], 1)
        cursor = snapshot["cursor"]
        for i in range(4):
            rid = f"more-{i}"
            self.call(dict(op="send", id=rid, text="message", session=session))
            self.assertTrue(self.host.result(self.gen, session, rid, 1))
        first = self.call(dict(op="events", after=cursor))
        self.assertEqual(len(first["events"]), lab.PAGE)
        self.host.exit(self.gen, session)
        second = self.call(dict(op="events", after=first["cursor"]))
        joined = first["events"] + second["events"]
        self.assertEqual([e["seq"] for e in joined], list(range(cursor + 1, cursor + 10)))
        self.assertEqual(joined[-1]["kind"], "exit")

    def test_start_is_not_usable_after_an_uncertain_reservation(self):
        self.host.crash = "reserved"
        req = dict(op="start", target=self.a, id="new")
        with self.assertRaises(lab.Interrupted):
            self.call(req)
        self.restart()
        self.assertEqual(self.call(req), {"status": "unknown"})
        self.assertEqual(self.call(dict(op="snapshot"))["sessions"], [])

    def test_crash_boundaries_do_not_repeat_effects(self):
        for phase in ("reserved", "executed", "confirmed"):
            gen = self.host.trust(replace(self.review, project=phase))
            call = self.host.connect(gen)
            target = call(dict(op="targets"))["targets"][0]
            session = call(dict(op="start", id="s", target=target))["session"]
            message = dict(op="send", id="m", text="message", session=session)
            self.host.crash = phase
            with self.assertRaises(lab.Interrupted):
                call(message)
            self.restart()
            call = self.host.connect(gen)
            status = "confirmed" if phase == "confirmed" else "unknown"
            self.assertEqual(call(receipt(message)), {"status": status})
            self.assertEqual(call(receipt(dict(message, text="changed"))), lab.refused("conflict"))
            self.assertEqual(call(message), {"status": status})
            self.assertEqual(call(dict(message, id="different")),
                             lab.refused("busy" if phase == "confirmed" else "unsettled"))
            events = call(dict(op="events", after=0))["events"]
            self.assertEqual(sum(e["kind"] == "send" for e in events), int(phase != "reserved"))

    def test_providers_finish_without_new_decisions(self):
        (self.root / "independent").mkdir()
        summary, trace = trial.trial(self.root / "independent")
        self.assertTrue(summary["synthetic"])
        self.assertEqual(summary["trustDecisions"], 2)
        self.assertEqual(summary["effects"], 100)
        self.assertEqual(sum(row.get("id") == "start-1" for row in trace), 2)
        self.assertNotIn("text", json.dumps(trace))


if __name__ == "__main__":
    unittest.main()
