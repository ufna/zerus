"""Loan three existing scripted terminals to Workroom in a private Linux home.

Use the bundled CLI and its unit executable. The marked, test-only person
entry handles create and intake. The fixture registers the three terminals
in place of the desktop service, with ordinary folders and no scheduler.
The Teams CLI owns park, status and reclaim, and the provider CLI owns
admission, terminal delivery and results.

HGS_TEST_BIN=/path/to/hgs HGS_TEAMS_PERSON_BIN=/path/to/unit \
  ZERUS_LAB_BWRAP=1 ZERUS_TEST_BWRAP=1 python3 -B tests/test_workroom_roster.py
"""

from contextlib import closing
from hashlib import sha256
import json
import os
from pathlib import Path
import sqlite3
import sys
import time
import unittest
from unittest.mock import patch
import uuid

import teams_native_fixture as teams
import workroom_handover_fixture as trial
from bridge import Host, read
import workroom_transfer as transfer


CHECK = r'''
    import re
    claim = re.search(r"Check independently\. No file or team actions\. Verify (\d+) \+ (\d+) = (\d+)", item)
    assert claim
    a, b, total = map(int, claim.groups())
    assert a + b == total
'''


def uid():
    return str(uuid.uuid4())


class PrivatePerson(teams.TeamFixture):
    """Run only the person and CLI helpers in the provider fixture's private root."""

    def __init__(self, owner, team):
        self.team, self.nonce, self.root = team, uid(), owner.root
        home = self.root / "person"
        home.mkdir(mode=0o700)
        self.env = dict(owner.env, HOME=str(home))
        self.evidence = teams.Evidence(self.root / "evidence")
        marker = self.root / teams.ROOT_FILE
        with marker.open("x") as stream:
            stream.write(f"{teams.PERSON_MARKER}\n{self.nonce}\n")
        marker.chmod(0o600)


@unittest.skipUnless(sys.platform == "linux" and trial.sessions.test_pause.TMUX
                     and os.environ.get("ZERUS_TEST_BWRAP") == os.environ.get("ZERUS_LAB_BWRAP") == "1"
                     and teams.HGS and teams.PERSON, "requires private tmux, Bubblewrap and both test binaries")
class MemberTransfer(unittest.TestCase):
    def setUp(self):
        sessions = trial.sessions
        # Reuse the scripted correction for the second review. All three
        # agents must receive a self-contained assignment they can verify.
        probe = sessions.PROBE.replace(sessions.ANSWER, CHECK + trial.ANSWER)
        probe = probe.replace("    with (home / (", trial.FINISHED + "    with (home / (")
        self.sessions = sessions.SessionHost()
        self.addCleanup(self.sessions.doCleanups)
        with patch.object(sessions, "PROBE", probe):
            self.sessions.setUp()
        self.owner = self.sessions.fixture
        self.machine = self.sessions.machine
        self.cli = sessions.test_pause.HGS
        self.assertTrue(Path(teams.HGS).is_absolute() and Path(teams.PERSON).is_absolute())
        self.assertEqual(self.cli, Path(teams.HGS).resolve())
        self.root = self.owner.root / "transfer"
        self.team = uid()
        self.create()

    def create(self):
        person = self.person = PrivatePerson(self.owner, self.team)
        person.hgs("swarm", "initialize", stdin=json.dumps(dict(projects=[dict(
            id="teams-fixture", name="Teams fixture", color="#123456", sessions=[],
            folders=[dict(id="folder", machine=self.machine, path=str(self.owner.project), name="")])])))
        person.json("team", "preview", "on", "--json")
        template = "fixture-checks"
        bundle = dict(template=dict(id=template, name="Checks", description="Check the given claims.",
                      lead=dict(agent="codex"), roster=[dict(role="developer", count=2),
                                                      dict(role="reviewer", count=1)],
                      default_pipeline="direct", settings=dict(integration="none")),
                      roles=[dict(id=role, name=role.title(), agent=agent, prompt="Check claims.")
                             for role, agent in [("developer", "codex"), ("reviewer", "claude")]],
                      pipelines=[dict(id="direct", name="Direct", implementer="developer")])
        person.json("team", "template", "import", "--json", stdin=json.dumps(bundle))
        templates = person.json("team", "catalog", "show", "--json")["catalog"]["templates"]
        digest, = (item["digest"] for item in templates if item["id"] == template)
        reply = person.person_team_action(dict(kind="create", template=template, expected_template=digest,
            project="teams-fixture", name="Fixture checks", home=self.machine, goal="Check two sums.",
            integration_branch="zerus/team/fixture", base_commit="c" * 40,
            integration="none", delegations=teams.TeamFixture.DELEGATIONS_OFF), 0)
        self.assertTrue(reply["ok"])
        for i, text in enumerate(["Verify 19 + 23 = 42", "Verify 11 + 12 = 23"], 1):
            person.add_task(f"Sum {i}", text)

    def origin(self, name):
        return json.loads(self.owner.hgs("extension", "provider", "origin", name, "--json"))

    def bind(self):
        # Model only the team's service-owned registration of each worker.
        # Read all actual identities from the provider, never from a guest.
        db_path = self.owner.root / "state/teams/teams-v1.sqlite3"
        self.members = ["m1", "m2", "m3"]
        self.targets = []
        for member, agent in zip(self.members, ("codex", "codex", "claude"), strict=True):
            folder = self.owner.root / member
            folder.mkdir(mode=0o700)
            launch = uid()
            started = self.owner.hgs(agent, str(folder), "-n", member, "-d", "--new", "--launch-id", launch)
            name, = (line.removeprefix("hgs: started ") for line in started.splitlines()
                     if line.startswith("hgs: started "))
            self.owner.wait(lambda: self.owner.binding(name).get("conversation_id"))
            origin = self.origin(name)
            self.assertEqual(origin["launch_id"], launch)
            self.assertEqual(origin["machine_id"], self.machine)
            account = "native-" + agent
            self.targets.append(dict(machine=self.machine, slots=[dict(agent=agent, account=account,
                                     folder=str(folder), existing=origin)]))
            key = "launch_id:" + launch
            with closing(sqlite3.connect(db_path.as_uri() + "?mode=rw", uri=True)) as db, db:
                row = db.execute("""UPDATE members SET machine=?,session_id=?,state='"active"',
                       data=json_set(data,'$.state','active','$.session.machine',?,'$.session.session_id',?,
                                     '$.account',?,'$.worktree',?,'$.ownership_nonce',?)
                       WHERE team=? AND id=? AND session_id IS NULL AND json_extract(data,'$.agent')=?""",
                       (self.machine, key, self.machine, key, account, str(folder), uid(), self.team, member, agent))
                self.assertEqual(row.rowcount, 1)
                db.execute("""INSERT INTO member_handles(team,member,machine,session_id,launch,label_hint,created_ms)
                              VALUES(?,?,?,?,?,?,?)""",
                           (self.team, member, self.machine, origin["session_id"], launch, name, int(time.time() * 1000)))

    def denied(self, project, digest):
        body = dict(owner=self.machine, package=trial.plan.PACKAGE, project=project, generation=uid(),
                    key=uid(), sha256=digest, expires=int(time.time()) + 600, limit=8,
                    slots=[dict(self.targets[0]["slots"][0], target=uuid.uuid4().hex, slot=0)])
        self.owner.cli("authorize", body, error="occupied")

    def refused(self, command, revision, reason, **fields):
        body = dict(team=self.team, request_id=uid(), expected_revision=revision, **fields)
        run = self.person.hgs("team", command, "--json", stdin=json.dumps(body), ok=False)
        self.assertEqual(run.returncode, 1)
        self.assertIn(reason, json.loads(run.stdout or run.stderr)["error"]["message"])

    def check_closed(self, draft):
        with closing(Host(self.root / "operator", cli=self.cli)) as host:
            self.assertTrue(host.program_pinned())
            self.assertIsNone(host.active(host.generation))
            self.assertEqual([row["action"] for row in host.control()[-2:]], ["revoke", "remove"])
            rows = host.audit()
        self.assertEqual(len(rows), 11)
        self.assertEqual([row["request"] for row in rows], list(self.sessions.admissions))
        self.assertEqual([row["id"] for row in rows if row["result"] == 0], ["review-2-1"])
        self.assertEqual([row["id"] for row in rows[-2:]], ["verify-1-2", "verify-2-2"])
        origins = [t["slots"][0]["existing"] for t in self.targets]
        self.assertEqual([r["name"] for r in rows[:3]], [o["name"] for o in origins])
        self.assertTrue(all(row["state"] == "confirmed" for row in rows))
        self.assertTrue(all(row["delivery"] == "submitted" for row in rows[3:]))
        self.assertEqual([(r["name"], r["request"], r["wire_digest"]) for r in rows[3:]], self.sessions.sends)
        with self.sessions.private_inbox() as db:
            self.assertEqual(db.execute("SELECT project,digest,revoked FROM scopes").fetchall(),
                             [(draft["park"]["request_id"], draft["park"]["program"], 1)])
            records = db.execute("SELECT operation, request, outcome FROM admissions ORDER BY rowid LIMIT 12").fetchall()
        self.assertEqual([op for op, _, _ in records], ["attach"] * 3 + ["send"] * 8)
        self.assertEqual([r for _, r, _ in records], list(self.sessions.admissions))
        self.assertEqual([json.loads(r)["origin"] for _, _, r in records[:3]], origins)
        for _, request, encoded in records[3:]:
            lookup = self.sessions.lookups[request]
            self.assertEqual(json.loads(encoded)["status"], "submitted")
            self.assertEqual(self.owner.cli("action", lookup), json.loads(encoded))
            self.assertIs(self.owner.cli("receipt", lookup)["active"], False)
        self.sessions.wait_for_result("codex", count=3)
        self.sessions.wait_for_result("claude", count=5)

    def test_park_existing_members_correct_review_and_return_to_native_holds(self):
        self.bind()
        status = self.person.status()
        self.assertEqual(status["team"]["status"], "running")
        digest = sha256(trial.plan.PROGRAM.read_bytes()).hexdigest()
        self.denied(uid(), digest)
        request = dict(team=self.team, expected_revision=status["team"]["revision"], request_id=uid())
        self.assertTrue(self.person.json("team", "pause", "--json", stdin=json.dumps(request))["ok"])
        source = transfer.Owner(self.cli, self.team, None)
        original = source.read()
        approval = trial.plan.prepare(self.root, original, [1, 2], self.targets,
                                      members=self.members, expires=int(time.time()) + 600)
        draft = read(self.root / "draft")
        transfer_id = draft["park"]["request_id"]
        self.denied(transfer_id, digest)  # Pause is insufficient.

        def lost_after(operation, before=None):
            def lost(body):
                if before:
                    before()
                operation(body)
                raise TimeoutError("lost response")
            return lost

        # Exercise both interruption boundaries against the real native CLI.
        with patch.object(source, "park", lost_after(source.park)), self.assertRaisesRegex(TimeoutError, "lost response"):
            trial.operator.step(self.root, self.cli, source, approval=approval)
        self.assertFalse(self.sessions.admissions)
        trial.plan.check_source(draft, source.read())
        self.denied(uid(), digest)
        self.denied(transfer_id, "a" * 64)
        self.assertEqual(trial.operator.step(self.root, self.cli, source)["status"], "working")
        hold = trial.plan.hold_for(draft["park"])
        self.refused("resume", hold["revision"], "external transfer in progress")
        self.refused("reclaim-queue", hold["revision"], "End session grants", transfer=transfer_id, results=[])
        self.assertEqual(source.hold(), hold)
        lost = lost_after(source.reclaim, before=lambda: self.check_closed(draft))
        with patch.object(source, "reclaim", lost), self.assertRaisesRegex(TimeoutError, "lost response"):
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                self.assertEqual(trial.operator.step(self.root, self.cli, source)["status"], "working")
                time.sleep(.05)
        reply = trial.operator.step(self.root, self.cli, source)
        self.assertEqual(reply, dict(status="returned", results=2, transfer=transfer_id, revision=hold["revision"] + 1))
        self.assertEqual(trial.operator.step(self.root, self.cli, source), reply)
        after = source.read()
        self.assertIsNone(after["hold"])
        self.assertEqual(after["snapshot"]["team"]["status"], "paused")
        self.assertCountEqual([row["id"] for row in after["snapshot"]["queue"]], [1, 2])
        self.assertTrue(all(row.get("hold") is True and row["state"] == "pending"
                            for row in after["snapshot"]["queue"]))
        for field in ("roster", "tasks"):
            self.assertEqual(after["snapshot"][field], original["snapshot"][field])
        events = after["snapshot"]["journal"][len(original["snapshot"]["journal"]):]
        self.assertEqual([event["kind"] for event in events], ["park_queue", "reclaim_queue"])
        for _, receipt, _ in self.sessions.sends[-2:]:
            self.assertIn(receipt, events[-1]["text"])
        self.denied(transfer_id, digest)
        self.assertEqual(len((self.owner.root / "argv.jsonl").read_text().splitlines()), 3)
        for target in self.targets:
            origin = target["slots"][0]["existing"]
            self.assertEqual(self.origin(origin["name"]), origin)


if __name__ == "__main__":
    unittest.main()
