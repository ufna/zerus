"""Run Workroom against a disposable native queue and the ordinary session CLI."""

import argparse
from contextlib import closing, contextmanager
import os
from pathlib import Path
import time
from unittest.mock import patch

from handover_fixture import MARKER, private_owner, receive, sessions
from test_provider_workflow import FINISHED
from bridge import Host, encode, read
import workroom_bridge as operator
import workroom_plan as plan
import workroom_source as intake

NAME = "queue_transfer_tests::external_workroom_round_trip"
ANSWER = '''
    assert "forbidden.txt" not in text and "INTERNAL HISTORY ONLY" not in text
    assert "Keep this with the native team" not in text
    if agent == "codex":
        assert item.startswith(("Do task #", "Correct task #"))
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    else:
        assert agent == "claude" and item.startswith("Review #")
    value = 1
    if item.startswith("Review #2 read only") and not (home / "returned").exists():
        (home / "returned").touch()
        value = 0
'''


class Native:
    """Only the disposable owner uses a test identity. Reopen its stores for each read."""

    def __init__(self, process):
        self.process = process
        self.original = projected(receive(process, MARKER))
        assert self.original["hold"] is None
        self.reads = 0
        self.closed = False

    def _exchange(self, message):
        assert not self.closed
        self.process.stdin.write(message + b"\n")
        self.process.stdin.flush()
        self.reads += 1
        return receive(self.process, MARKER)

    def read(self):
        return projected(self._exchange(b"read"))

    def hold(self):
        return self._exchange(b"read")["status"].get("queue_transfer")

    def park(self, request):
        assert projected(self._exchange(encode(request)))["hold"] == plan.hold_for(request)

    def edit(self):
        return self._exchange(b"edit")

    def reclaim(self, request):
        self.closed = True
        out, _ = self.process.communicate(input=encode(request) + b"\n", timeout=30)
        assert self.process.returncode == 0 and out.count(b"WORKROOM_RETURNED=1") == 1, out[-500:]


@contextmanager
def native(binary):
    with private_owner(binary, NAME, plan.PROGRAM) as process:
        yield Native(process)


def projected(projection):
    """Feed all native CLI page formats through the controller on each read."""
    team = projection["status"]["team"]["id"]

    def page(cli, *args):
        assert cli == "fixture"
        if args[:2] == ("task", "get"):
            assert args[3:] == ("--project", projection["status"]["team"]["project"],
                                "--history-limit", "80", "--attachments", "metadata")
            return projection["tasks"][args[2]]
        assert args[0] == "team" and args[2:4] == ("--team", team)
        assert args[4:] == {"status": ("--bundle",), "queue": ("--limit", "16"),
                            "journal": ("--limit", "128")}[args[1]]
        return projection[args[1]]

    with patch.object(intake, "_read", side_effect=page):
        source = intake.capture("fixture", team, history=None)
    history = source["snapshot"]["tasks"]
    assert len(history) == 6 and len(source["snapshot"]["queue"]) == 5
    done, = (doc for doc in history if doc["stage"] == "done")
    assert any(row["kind"] == "report" for row in done["log"])
    assert done == projection["tasks"][done["uuid"]]["task"]
    return source


def scripted(binary, change):
    fixture = sessions.SessionHost()
    probe = sessions.PROBE.replace(sessions.ANSWER, ANSWER)
    probe = probe.replace("    with (home / (", FINISHED + "    with (home / (")
    try:
        with patch.object(sessions, "PROBE", probe):
            fixture.setUp()
        root = fixture.fixture.root / "transfer"
        targets = [dict(machine=fixture.machine, slots=[dict(agent=a, account="native-" + a,
                        folder=str(fixture.fixture.project))]) for a in ("codex", "codex", "claude")]
        cli = sessions.test_pause.HGS
        with native(binary) as source:
            original = source.original["snapshot"]
            assert len(original["tasks"]) == 6 and len(original["roster"]) >= 2
            approval = plan.prepare(root, source.original, [1, 2, 3], targets, expires=int(time.time()) + 600)
            draft = read(root / "draft")
            assert draft["snapshot"] == original
            assert draft["snapshot"]["tasks"][-1]["stage"] == "done"
            assert draft["snapshot"]["tasks"][-1]["uuid"].encode() not in encode(draft["case"])
            assert b"forbidden.txt" in encode(original) and b"forbidden.txt" not in encode(draft["case"])
            assert not fixture.admissions
            assert operator.step(root, cli, source, approval=approval)["status"] == "working"
            if change:
                source.edit()
                admissions = fixture.admissions.copy()
                try:
                    for _ in range(40):
                        operator.step(root, cli, source)
                        time.sleep(.05)
                except ValueError as error:
                    assert "no longer matches source" in str(error), error
                else:
                    raise AssertionError("A changed task was accepted")
                assert fixture.admissions == admissions
                reply = operator.step(root, cli, source, discard=True)
                assert reply["status"] in ("discarded", "held-for-review")
                assert read(root / "discard-return")["results"] == []
            else:
                deadline = time.monotonic() + 150
                while time.monotonic() < deadline:
                    reply = operator.step(root, cli, source)
                    if reply["status"] != "working":
                        break
                    time.sleep(.045)
                assert reply["status"] == "returned" and reply["results"] == 3
                assert len(fixture.admissions) == 14 and len(fixture.sends) == 11
                assert [r["receipt"] for r in read(root / "return")["results"]] == [
                    send[1] for send in fixture.sends[-3:]]
                with closing(Host(root / "operator", cli=cli)) as host:
                    assert host._status() == "removed"
                    rows = host.audit()
                    assert len(rows) == 14
                    assert [r["id"] for r in rows if r["result"] == 0] == ["review-2-1"]
                    ids = [r["id"] for r in rows]
                    assert ids.index("work-2-2") < ids.index("review-2-2") < ids.index("work-3-1")
            # Reopen the private journal after losing the final response.
            assert operator.step(root, cli, source) == reply
            assert read(root / "draft") == draft and source.closed
            print("PASS", reply["status"], source.reads, "source reads,", len(fixture.admissions),
                  "distinct admissions. Native owner holds 1–3, keeps 4 waiting, reserves 5 once and preserves earlier Done.")
    finally:
        if not fixture.doCleanups():
            raise AssertionError("Session fixture cleanup failed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test", type=Path, required=True)
    args = parser.parse_args()
    if not (os.environ.get("ZERUS_LAB_BWRAP") == os.environ.get("ZERUS_TEST_BWRAP") == "1"
            and os.environ.get("HGS_TEST_BIN")):
        parser.error("Set ZERUS_LAB_BWRAP=1, ZERUS_TEST_BWRAP=1 and HGS_TEST_BIN")
    for changed in (True, False):
        scripted(args.test, changed)
