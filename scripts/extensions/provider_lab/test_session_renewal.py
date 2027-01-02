"""Deterministic owner outages, clock changes and restart at a renewal."""
from contextlib import closing
import fcntl
from hashlib import sha256
import json
import sys
import time
import unittest
from unittest.mock import patch

if sys.platform in ("linux", "darwin"):
    if __package__:
        from . import test_session_desktop as fixtures
    else:
        import test_session_desktop as fixtures
    manager = fixtures.manager


@unittest.skipUnless(sys.platform in ("linux", "darwin"), "desktop session operator")
class Renewal(unittest.TestCase):
    def setUp(self):
        for method in ("request", "path", "add", "change", "configure"):
            setattr(self, method, getattr(fixtures.Installed, method).__get__(self))
        fixtures.Installed.setUp(self)
        self.supported = True
        self.mode = None
        self.receipts = {}
        self.attempts = []
        self.preflights = []
        self.now = int(time.time())
        ticker = patch.object(time, "time", side_effect=lambda: self.now)
        ticker.start()
        self.addCleanup(ticker.stop)
        self.row = self.configure(self.add(), self.plan)
        self.old = self.row["session"]["expires"]
        self.now += 20 * 3600
        self.end = self.now + 86400

    def cli(self, host, argv, stdin):
        if argv[-1].endswith("--describe"):
            result = json.loads(fixtures.Installed.cli(self, host, argv, stdin))
            if self.supported:
                result["sessionAuthority"]["renew"] = True
            if getattr(self, "documents", False):
                result["sessionAuthority"]["documentBytes"] = 65536
            if hasattr(self, "interrupt_api"):
                result["sessionAuthority"].update(self.interrupt_api)
            return manager._bytes(result)
        if argv[-2] != "renew" and not argv[-1].endswith("renew --json"):
            return fixtures.Installed.cli(self, host, argv, stdin)
        body = json.loads(stdin)
        route = argv[-2] if argv[0] == "/usr/bin/ssh" else ""
        check = body.pop("check", False)
        self.assertEqual(set(body), {"approval", "grant", "request", "expires"})
        approval = body["approval"]
        proof = self.grants[host.generation, route]
        self.assertEqual(approval, dict(proof, expires=approval["expires"]))
        self.assertNotIn(approval["key"], str(argv))
        if check:
            self.preflights.append(body)
            self.assertEqual(host._status(), "active")
            if self.mode == "ineligible" and len(self.preflights) == 2:
                return b'{"status":"closed"}'
            if self.mode == "gone" and len(self.preflights) == 2:
                raise RuntimeError("origin")
            return manager._bytes(dict(status="eligible", grant=body["grant"], request=body["request"],
                                       expires=body["expires"]))
        self.assertIn(body, self.preflights)
        self.attempts.append(body)
        self.assertFalse(host.db.in_transaction)
        self.assertEqual(host._status(), "renewing")
        self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "renewing")
        if self.mode == "closed":
            return b'{"status":"closed"}'
        if self.mode == "disconnect" and len(self.attempts) >= 2:
            raise TimeoutError("offline")
        if self.mode == "disable":
            with host.db:
                host.db.execute("UPDATE installation SET state='closing'")
        if self.mode == "bad":
            return b'{"status":"renewed"}'
        self.assertEqual(self.receipts.setdefault(body["request"], body), body)
        if self.mode == "lost" and len(self.attempts) == 2:
            raise TimeoutError("lost reply")
        return manager._bytes(dict(status="renewed", grant=body["grant"], request=body["request"],
                                   expires=body["expires"]))

    def open(self):
        return closing(manager.Host(self.path(self.row["id"]), cli="/unused"))

    def extend(self, row=None, **changes):
        item = row or self.row
        req = dict(id=item["id"], generation=item["generation"], digest=item["digest"],
                   previous=item["session"]["expires"], expires=self.end)
        req.update(changes)
        req.update(previous=str(req["previous"]), expires=str(req["expires"]))
        return self.request("renew", **req)["providers"][0]

    def test_server_renewal_requires_owner_support_and_preserves_the_original_choice(self):
        ended, = self.change(self.row, "disable")
        self.assertEqual(self.change(ended, "remove"), [])
        target = dict(self.scope, computer="", agent="codex", model="org/fixture:7b",
                      server=dict(name="lab", root="https://models.example/api"))
        self.row = self.configure(self.add(), [target, self.local, self.local])
        self.now += 3600
        self.end = self.now + 86400
        api = dict(sessionAuthority=dict(api="session.owner/1", renew=True, observedModel=True))
        with patch.object(manager.Host, "_call", return_value=api), \
                self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.extend()
        self.assertFalse(self.preflights)
        self.assertFalse(self.attempts)
        self.assertEqual(self.request("list"), {"providers": [self.row]})
        active = self.extend()
        attempt, = self.attempts
        slot = attempt["approval"]["slots"][0]
        self.assertEqual((slot["server"], slot["model"]), (target["server"], target["model"]))
        self.assertEqual(active, dict(self.row, session=dict(self.row["session"], expires=self.end)))
        self.now = self.end
        self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "expired")

    def test_closed_owner_before_publication_leaves_the_team_running(self):
        self.mode = "ineligible"
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.extend()
        self.assertEqual(len(self.preflights), 2)
        self.assertFalse(self.attempts)
        self.assertEqual(self.request("list")["providers"], [self.row])

    def test_failed_attached_session_check_keeps_original_deadline(self):
        self.mode = "gone"
        with self.assertRaisesRegex(manager.Failure, "unavailable"):
            self.extend()
        self.assertFalse(self.attempts)
        with self.open() as host:
            self.assertFalse(host._has("renewals"))
        self.assertEqual(self.request("list")["providers"], [self.row])

    def test_interrupted_owners_resume_only_the_exact_decision(self):
        self.mode = "lost"
        partial = self.extend()
        self.assertEqual(partial["session"]["phase"], "renewing")
        self.assertFalse(partial["enabled"])
        self.assertEqual(partial["session"]["renewUntil"], self.end)
        self.assertEqual(len(self.receipts), 2)
        with self.open() as paused:
            with self.assertRaises(ValueError):
                paused.step()
        for row, changes in [(self.row, {}), (partial, {"expires": self.end - 1})]:
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.extend(row, **changes)
        self.assertEqual(len(self.attempts), 2)
        active = self.extend(partial)
        self.assertEqual(len(self.attempts), 3)
        self.assertEqual(self.attempts[1], self.attempts[2])
        self.assertEqual(len(self.receipts), 2)
        self.assertEqual(active, dict(self.row, session=dict(self.row["session"], expires=self.end)))
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.extend()
        self.assertEqual(len(self.attempts), 3)

    def test_document_access_requires_enable_and_renewal_consent_and_owner_support(self):
        ended, = self.change(self.row, "disable")
        self.change(ended, "remove")
        source = fixtures.WORKROOM.read_text().replace('"targets"', '"documentBytes":"65536","targets"', 1)
        ready, = self.request("add", source=source)["providers"]
        self.assertEqual(ready["session"]["documentBytes"], 65536)
        self.documents = True
        for kwargs in ({}, {"documentBytes": 65536}, {"documentBytes": "65535"}):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.configure(ready, self.plan, **kwargs)
        self.row = self.configure(ready, self.plan, documentBytes="65536")
        self.now += 3600
        self.end = self.now + 86400
        with self.assertRaisesRegex(manager.Failure, "invalid"):
            self.extend()
        self.documents = False
        with self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.extend(documentBytes="65536")
        self.assertFalse(self.attempts)
        self.documents = True
        self.assertEqual(self.extend(documentBytes="65536")["session"]["expires"], self.end)

    def test_interrupt_renewal_rechecks_consent_and_each_affected_owner(self):
        ended, = self.change(self.row, "disable")
        self.change(ended, "remove")
        source = fixtures.WORKROOM.read_text().replace('"targets"', '"interrupt":"1","targets"', 1)
        ready, = self.request("add", source=source)["providers"]
        self.assertEqual(ready["session"]["interrupt"], 1)
        self.interrupt_api = dict(interrupt=1, turn=1)
        self.row = self.configure(ready, self.plan, interrupt="1")
        self.now += 3600
        self.end = self.now + 86400
        for kwargs in ({}, {"interrupt": 1}, {"interrupt": "2"}):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.extend(**kwargs)
        for field in ("turn", "interrupt"):
            self.interrupt_api[field] = True
            with self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
                self.extend(interrupt="1")
            self.interrupt_api[field] = 1
            self.assertFalse(self.attempts)
            self.assertEqual(self.request("list")["providers"], [self.row])
        self.assertEqual(self.extend(interrupt="1")["session"]["expires"], self.end)
        slots = [slot for item in self.attempts for slot in item["approval"]["slots"]]
        self.assertEqual(len(slots), 3)
        for slot in slots:
            if slot["agent"] == "codex":
                self.assertIs(slot["interrupt"], True)
            else:
                self.assertNotIn("interrupt", slot)

    def test_custom_budget_survives_renewal_and_fences_old_history_past_128(self):
        ended, = self.change(self.row, "disable")
        self.change(ended, "remove")
        self.expected_limit = 132
        source = fixtures.WORKROOM.read_text().replace('"targets"', '"operationLimit":"132","targets"', 1)
        ready, = self.request("add", source=source)["providers"]
        self.row = self.configure(ready, self.plan, operationLimit="132")
        self.now += 3600
        self.end = self.now + 86400
        with self.open() as host:
            port = host.connect(host.generation)
            targets = port({"op": "targets"})["targets"]
            for n, target in enumerate(targets):
                self.assertEqual(port(dict(op="start", id=str(n), target=target)), {"status": "unknown"})
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed'")
            handle = host.db.execute("SELECT handle FROM effects WHERE seq=1").fetchone()[0]
            for n in range(3, 131):
                self.assertEqual(port(dict(op="send", id=str(n), session=handle, text="ok")),
                                 {"status": "unknown"})
                with host.db:
                    host.db.execute("UPDATE effects SET state='confirmed',result=1 WHERE id=?", (str(n),))
            with manager.desktop._store(self.root, False) as db:
                row = manager._records(db)[self.row["id"]]
                self.assertTrue(manager._reservations(db, host, row, advance=True))
                self.assertEqual(manager._progress(db, row)["spent"], 131)
        for args in ({}, {"operationLimit": "128"}, {"operationLimit": "133"}):
            with self.assertRaisesRegex(manager.Failure, "invalid"):
                self.extend(**args)
        self.assertFalse(self.preflights)
        self.mode = "lost"
        self.assertEqual(self.extend(operationLimit="132")["session"]["phase"], "renewing")
        pending, = self.request("list")["providers"]
        self.assertEqual(pending["session"]["phase"], "renewing")
        self.mode = None
        renewed = self.extend(pending, operationLimit="132")
        self.assertTrue(renewed["enabled"])
        self.assertTrue(all(a["approval"]["limit"] == 132 for a in self.attempts))
        with self.open() as host:
            port = host.connect(host.generation)
            self.assertEqual(port(dict(op="send", id="last", session=handle, text="ok")), {"status": "unknown"})
            with host.db:
                host.db.execute("UPDATE effects SET state='confirmed',result=1 WHERE id='last'")
            self.assertEqual(port(dict(op="send", id="extra", session=handle, text="ok"))["reason"], "limit")
            self.assertEqual(self.request("list")["providers"], [renewed])
            with host.db:
                host.db.execute("UPDATE effects SET body=? WHERE seq=130", (b"{}",))
        stopped, = self.request("list")["providers"]
        self.assertEqual(stopped["session"]["phase"], "closing")
        ended, = self.change(stopped, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")

    def test_renewal_never_replenishes_the_budget_or_changes_workers(self):
        with self.open() as first:
            port = first.connect(first.generation)
            targets = port({"op": "targets"})["targets"]
            for n, target in enumerate(targets):
                self.assertEqual(port(dict(op="start", id=str(n), target=target)), {"status": "unknown"})
            old_approval = [tuple(row) for row in manager._owners(first)]
            with first.db:
                first.db.execute("UPDATE effects SET state='confirmed'")
                manager.views.create_tickets(first.db)
                for token, status in (("offer", None), ("waiting", "unknown"), ("saved", "applied")):
                    first.db.execute("INSERT INTO view_tickets(token,activation,status) VALUES(?,?,?)",
                                     (token, first.generation, status))
            handle = first.db.execute("SELECT handle FROM effects WHERE seq=1").fetchone()[0]
            renewed = self.extend()
            self.assertTrue(renewed["enabled"])
            first._until = -1
            self.assertFalse(first.active(first.generation))
            self.assertEqual(first._status(), "active")
            with manager.desktop._store(self.root, False) as db:
                registered = manager._records(db)[self.row["id"]]
            with self.assertRaisesRegex(manager.Failure, "stale"):
                manager._verify(first, registered)
            self.now = self.old + 1
            self.assertEqual(self.request("list")["providers"], [renewed])
            self.assertEqual(dict(first.db.execute("SELECT token,status FROM view_tickets")),
                             dict(offer="stale", waiting="unknown", saved="applied"))
        with self.open() as second:
            self.assertEqual([tuple(row) for row in manager._owners(second)], old_approval)
            port = second.connect(second.generation)
            self.assertEqual(port({"op": "targets"})["targets"], targets)
            for n in range(125):
                self.assertEqual(port(dict(op="send", id=str(n+3), session=handle, text="ok")),
                                 {"status": "unknown"})
                with second.db:
                    second.db.execute("UPDATE effects SET state='confirmed',result=1 WHERE op='send'")
            self.assertEqual(port(dict(op="send", id="new", session=handle, text="ok"))["reason"], "limit")
        self.now = self.end - 1800
        self.end = self.now + 86400
        again = self.extend(renewed)
        self.assertTrue(again["enabled"])
        self.assertEqual(self.attempts[-1]["approval"]["expires"], renewed["session"]["expires"])
        # Reopen more than two days after the original enrollment.
        self.now = self.old + 90000
        self.assertEqual(self.request("list")["providers"], [again])
        with self.open() as third:
            self.assertEqual(third.db.execute("SELECT budget FROM installation").fetchone()[0], 0)
            self.assertEqual(third.db.execute("SELECT count(*) FROM renewals").fetchone()[0], 2)
        self.assertEqual(self.change(again, "disable")[0]["session"]["phase"], "ended")

    def test_terminal_measurement_survives_renewal_between_leases(self):
        with manager.local_tool(self.root, self.row["id"], self.row["digest"]) as tool:
            with self.assertRaisesRegex(manager.Failure, "busy"):
                self.extend()
            self.assertFalse(self.preflights)
            self.assertFalse(self.attempts)
            with tool._lock():
                self.assertTrue(tool.active(tool.generation))
        self.assertTrue(self.extend()["enabled"])

    def test_review_and_live_action_locks_preserve_an_active_deadline(self):
        key = sha256(self.row["id"].encode()).hexdigest()
        pin = self.row["generation"]
        for file in ("local-tool-" + pin + ".json", "local-action-" + key + ".json"):
            path = self.root / file
            with path.open("xb") as held:
                path.chmod(0o600)
                fcntl.flock(held, fcntl.LOCK_EX)
                with self.assertRaisesRegex(manager.Failure, "busy"):
                    self.extend()
            path.unlink()
            self.assertFalse(self.preflights)
            self.assertFalse(self.attempts)
            self.assertEqual(self.request("list")["providers"], [self.row])
        self.assertTrue(self.extend()["enabled"])

    def test_a_tool_entering_during_owner_checks_wins_before_the_fence(self):
        path = self.root / ("local-tool-" + self.row["generation"] + ".json")
        original = manager.Host._provider
        with path.open("xb") as held:
            path.chmod(0o600)

            def during_check(host, machine, method, data):
                reply = original(host, machine, method, data)
                if method == "renew" and data.get("check"):
                    fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return reply

            with patch.object(manager.Host, "_provider", during_check):
                with self.assertRaisesRegex(manager.Failure, "busy"):
                    self.extend()
            self.assertEqual(len(self.preflights), 2)
            self.assertFalse(self.attempts)
            self.assertEqual(self.request("list")["providers"], [self.row])
        self.assertTrue(self.extend()["enabled"])

    def test_deadline_substitution_and_missing_receipts_cannot_resume(self):
        self.extend()
        with self.open() as host:
            with host.db:
                host.db.execute("UPDATE renewals SET acknowledged='[]'")
            self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "unavailable")
            with host.db:
                host.db.execute("DELETE FROM renewals")
            self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "unavailable")

    def test_disable_wins_during_the_first_reply(self):
        self.mode = "disable"
        closing_row = self.extend()
        self.assertEqual(len(self.attempts), 1)
        self.assertEqual(closing_row["session"]["phase"], "closing")
        self.assertEqual(self.change(closing_row, "disable")[0]["session"]["phase"], "ended")

    def test_unavailable_owner_keeps_disable_available(self):
        self.mode = "disconnect"
        partial = self.extend()
        self.assertEqual(partial["session"]["phase"], "renewing")
        self.now = self.old + 1
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.extend(partial)
        closed, = self.request("list")["providers"]
        self.assertEqual(closed["session"]["phase"], "closing")
        self.now = self.old - 1
        self.assertEqual(self.request("list")["providers"], [closed])
        ended, = self.change(closed, "disable")
        self.assertEqual(ended["session"]["phase"], "ended")
        self.assertEqual(self.calls.count("revoke"), 2)
        self.assertEqual(self.change(ended, "remove"), [])

    def test_malformed_reply_does_not_count_as_success(self):
        self.mode = "bad"
        partial = self.extend()
        self.assertFalse(partial["enabled"])
        self.mode = "closed"
        self.assertEqual(self.extend(partial)["session"]["phase"], "closing")

    def test_unsupported_owner_and_stale_review_keep_the_original_deadline(self):
        for changes in (dict(previous=self.old-1), dict(expires=self.end+1),
                        dict(expires=self.old), dict(digest="4"*64)):
            with self.assertRaisesRegex(manager.Failure, "stale"):
                self.extend(**changes)
        self.supported = False
        with self.assertRaisesRegex(manager.Failure, "settings_unsupported"):
            self.extend()
        self.assertFalse(self.attempts)
        self.assertEqual(self.request("list")["providers"], [self.row])
        self.now = self.old
        self.assertEqual(self.request("list")["providers"][0]["session"]["phase"], "expired")
        with self.assertRaisesRegex(manager.Failure, "stale"):
            self.extend()
