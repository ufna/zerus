"""Exercise a change of scheduler with the original session/1 roster.

The entry point has only scripted terminals in a private profile. The same
trial function accepts prepared operator targets for supervised local QA.
"""
from contextlib import closing
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
from unittest.mock import patch
import uuid

import handover_fixture as harness
from handover_fixture import sessions
import scheduler_release as release
from test_provider_workflow import FINISHED
from scripts.extensions.provider_lab.channel import ProtocolError
from scripts.extensions.provider_lab.session_host import Host
from scripts.extensions.provider_lab.session_views import SessionViews
from scripts.extensions.provider_lab import session_update


PACKAGE = "example.relay-team"
GROUPS = dict(provider=PACKAGE, op="groups")
ORDER = [1, 2, 3, 5, 6, 4, 7, 8]
RESULTS = [19, 23, 49, 36, 102, 30, 107, 161]


def roster(host, title, stale=()):
    request = SessionViews([host]).request
    report = request(GROUPS)
    assert report["generation"] == host.generation
    group, = report["groups"]
    members = group["members"]
    assert len(members) == 2 and len({m["launch"] for m in members}) == 2
    tabs = {m.pop("selection") for m in members}
    assert len(tabs) == 2 and tabs.isdisjoint(stale)

    def view(selection):
        surface = "tab" if selection else "page"
        return request(dict(op="view", provider=PACKAGE, selection=selection, surface=surface))

    for selection in [None, *tabs]:
        assert view(selection)["view"]["title"] == title
    for old in stale:
        try:
            view(old)
        except ProtocolError:
            continue
        raise AssertionError("Retired member selection resolved on a successor")
    return members, tabs


def staged_crash(host, successor, rollback):
    # The last send is delivered, with no result in the operator ledger.
    # Stage in a real separate process, lose its reply, and recover only
    # through the original installation. No CLI is needed to stage.
    child = """
import os, signal, sys
sys.path.insert(0,sys.argv[1])
from scripts.extensions.provider_lab.session_host import Host
from scripts.extensions.provider_lab import session_update
_, repo, root, path, digest, op = sys.argv
issuer = Host(root, cli='/unavailable')
if op == 'rollback':
    result = session_update.rollback(issuer, digest)
else:
    result = session_update.upgrade(issuer, path, digest, schema=1)
assert result == 'pending'
os.kill(os.getpid(), signal.SIGKILL)
"""
    path, digest = successor
    command = [sys.executable, "-IB", "-c", child, harness.REPO, host.root, path, digest,
               "rollback" if rollback else "upgrade"]
    assert subprocess.run(command, timeout=20).returncode == -signal.SIGKILL
    assert session_update.pending(host)
    try:
        host.step()
    except ValueError as exc:
        assert str(exc) == "updating"
    else:
        raise AssertionError("Staged program did not stop old scheduler")
    port = host.connect(host.generation)
    probe = dict(op="start", id="extra", target=next(iter(host.targets)))
    assert port(probe) == dict(status="refused", reason="updating")


def drive(host, boundary, deadline, interval):
    while time.monotonic() < deadline:
        status = host.step()
        assert status["status"] in ("waiting", "done"), status
        if status["status"] == "done":
            assert boundary is None and status["completed"] == len(RESULTS)
            return
        host.pump()
        effects = host.audit(limit=10)
        assert not any(e["state"] == "refused" for e in effects), "Session operation refused"
        if boundary and status["pending"] == boundary and effects:
            last = effects[-1]
            if last["id"] == boundary and last["delivery"] == "submitted":
                assert last["state"] == "confirmed" and last["result"] is None
                return
        time.sleep(interval)
    raise RuntimeError("Team did not reach the requested boundary")


def transfer(root, cli, next_program, rollback, deadline, interval, approved):
    with closing(Host(root, cli=cli)) as old:
        registry = SessionViews([old])
        original = old.generation
        saved = release.verify(old, approved, draining=True)
        effects = old.audit(limit=10)
        staged_crash(old, next_program, rollback)
        assert registry.request(GROUPS) == {"status": "unavailable"}
        with closing(Host(root, cli=cli)) as new:
            while time.monotonic() < deadline:
                new.pump()
                if session_update.resume(new) == "active":
                    break
                time.sleep(interval)
            else:
                raise RuntimeError("Original result still outstanding")
            assert new.generation != original and new.targets == old.targets
            assert new.active(new.generation) == dict(digest=next_program[1])
            assert release.verify(new, approved) == saved
            after = new.audit(limit=10)
            assert effects[:-1] == after[:-1] and after[-1]["result"] == RESULTS[len(after)-3]
            assert dict(after[-1], result=None) == effects[-1]
            assert old.connect(original)({"op": "targets"}) == dict(status="refused", reason="inactive")
            assert registry.request(GROUPS) == {"status": "unavailable"}
            print("Recovered", after[-1]["id"], "after SIGKILL. Original receipt, stale generation fenced.",
                  flush=True)


def trial(root, cli, targets, interval=.06, timeout=100):
    deadline = time.monotonic() + timeout
    first, last = release.build(root / "first.py", "first"), release.build(root / "last.py", "last")
    approved = {"first": first[1], "last": last[1]}
    assert first[1] != last[1]
    review = dict(package=PACKAGE, project=str(uuid.uuid4()), sha256=first[1],
                  expires=int(time.time()) + 900, limit=10, per_hour=10, targets=targets)
    directory = root / "operator"
    Host.install(directory, first[0], review, cli=cli).close()
    generations, tabs, roster_ids = [], set(), None
    for index, (boundary, title) in enumerate([("job-3", "First ready"), ("job-6", "Last ready"),
                                               (None, "First ready")]):
        with closing(Host(directory, cli=cli)) as host:
            generations.append(host.generation)
            drive(host, boundary, deadline, interval)
            members, selections = roster(host, title, tabs)
            if roster_ids is None:
                roster_ids = members
            assert members == roster_ids
            tabs.update(selections)
            checkpoint = json.loads(release.verify(host, approved, draining=boundary is not None))
            rows = host.audit(limit=10)
            assert len(rows) == [5, 7, 10][index]
            assert [r["id"] for r in rows] == ["start-1", "start-2"] + [
                f"job-{n}" for n in ORDER[:len(rows)-2]]
            print(title, [r["id"] for r in rows[2:]], "two original members", flush=True)
        if boundary:
            transfer(directory, cli, last if not index else first, bool(index), deadline, interval, approved)

    with closing(Host(directory, cli=cli)) as host:
        actions = [item for item in host.control(limit=10) if item["action"] != "stage"]
        assert [a["action"] for a in actions] == ["install", "upgrade", "rollback"]
        assert [a["generation"] for a in actions] == generations and len(set(generations)) == 3
        assert [a["parent"] for a in actions] == [None, *generations[:-1]]
        assert [a["budget"] for a in actions] == [10, 5, 3]
        assert all(a["expires"] == review["expires"] and a["project"] == review["project"]
                   and a["package"] == PACKAGE for a in actions)
        assert host.db.execute("SELECT budget FROM installation").fetchone()[0] == 0
        assert len({r["request"] for r in rows}) == 10
        assert all(r["state"] == "confirmed" and r["problem"] is None for r in rows)
        assert [r["result"] for r in rows[2:]] == RESULTS
        assert all(r["delivery"] == "submitted" for r in rows[2:])
        assert len(checkpoint["history"]) == 10
        port = host.connect(host.generation)
        for i, (row, item) in enumerate(zip(rows, checkpoint["history"])):
            phase = 0 if i < 5 else 1 if i < 7 else 2
            assert row["generation"] == generations[phase]
            assert row["program_digest"] == (last if phase == 1 else first)[1]
            assert item["policy"] == ("last" if phase == 1 else "first")
            assert row["id"] == item["request"]["id"]
            assert port(dict(op="receipt", request=item["request"])) == item["reply"]
            if i >= 2:
                assert row["name"] == rows[i % 2]["name"]
                assert row["machine"] == rows[i % 2]["machine"]
        assert host.step()["status"] == "done" and host.audit(limit=10) == rows
    print("PASS first → last → first. Eight results", RESULTS, "on two launches. No budget left.", flush=True)


ANSWER = '''
    if agent == "codex" and not deferred_start:
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    verb, left, conjunction, right = item.split()
    assert verb == "Add" and conjunction == "and"
    value = int(left) + int(right)
'''


def scripted():
    fixture = sessions.SessionHost()
    probe = sessions.PROBE.replace(sessions.ANSWER, ANSWER)
    probe = probe.replace("    with (home / (", FINISHED.replace('if agent == "codex":', 'if not deferred_start:')
                          + "    with (home / (")
    try:
        with patch.object(sessions, "PROBE", probe):
            fixture.setUp()
        root, cli = fixture.fixture.root, sessions.test_pause.HGS
        # Neither conversation exists at launch. Both must be proven by
        # the machine before the first roster is projected.
        (root / "deferred-start").touch()
        slot = dict(agent="codex", account="native-codex", folder=str(fixture.fixture.project))
        target = dict(machine=fixture.machine, slots=[slot])
        trial(root, cli, [target, target])
        assert len(fixture.first_queries) >= 2
        assert len(fixture.admissions) == 10 and len(fixture.sends) == 8
        with closing(Host(root / "operator", cli=cli)) as host:
            host.remove()
            assert host.db.execute("SELECT closed FROM owners").fetchone()[0] == 1
    finally:
        if not fixture.doCleanups():
            raise AssertionError("Session fixture cleanup failed")


if __name__ == "__main__":
    if not (os.environ.get("ZERUS_TEST_BWRAP") == "1" and os.environ.get("HGS_TEST_BIN") and __debug__):
        sys.exit("Set HGS_TEST_BIN and ZERUS_TEST_BWRAP=1 with assertions enabled")
    scripted()
