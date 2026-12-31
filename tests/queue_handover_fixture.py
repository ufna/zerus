"""Exercise the native queue with the arithmetic scheduler and Workroom."""
import argparse
from contextlib import closing
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
from unittest.mock import patch

from handover_fixture import REPO, parked, sessions
from test_provider_workflow import FINISHED
import queue_bridge as operator
from bridge import Host, encode

NAME = "queue_transfer_tests::external_queue_round_trip"

ANSWER = '''
    if agent == "codex":
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    value = {"Add 0 and 19": 19, "Add 0 and 23": 23, "Add 42 and 7": 49}[item]
'''


def crash_after_first_result(root, cli, source):
    """Kill a separate controller after its worker checkpoint, before the next pump."""
    # stdin contains only the synthetic Teams snapshot. The child never
    # invokes a CLI. The receipt is already in the real operator ledger.
    code = """
import json, os, signal, sys
from pathlib import Path
sys.path[:0] = [sys.argv[1] + '/examples/team-handover', sys.argv[1]]
import queue_bridge

def interrupt(self):
    assert [r['result'] for r in self.audit(limit=3)] == [None, 19]
    print('confirmed checkpoint', flush=True)
    os.kill(os.getpid(), signal.SIGKILL)

queue_bridge.Host.pump = interrupt
queue_bridge.step(Path(sys.argv[2]), sys.argv[3], **json.load(sys.stdin))
"""
    child = subprocess.run([sys.executable, "-IB", "-c", code, REPO, root, cli],
                           input=encode(source), stdout=subprocess.PIPE, timeout=25)
    assert child.returncode == -signal.SIGKILL and child.stdout.strip() == b"confirmed checkpoint"
    print("SIGKILL after the first result, before the next pump. Reopening original operator.", flush=True)


def run_queue(source, current, root, targets, cli, interval=.05, timeout=90):
    approval = operator.stage(root, **source, targets=targets, expires=int(time.time()) + 600, limit=3)
    operator.activate(root, cli, **current(), approval=approval)
    deadline = time.monotonic() + timeout
    interrupted = False
    while time.monotonic() < deadline:
        reply = operator.step(root, cli, **current())
        if not interrupted:
            with closing(Host(root / "operator", cli=cli)) as host:
                rows = host.audit(limit=3)
            if [r["result"] for r in rows] == [None, 19]:
                crash_after_first_result(root, cli, current())
                interrupted = True
        if reply:
            assert interrupted
            assert operator.step(root, cli, **current()) == reply
            return reply
        time.sleep(interval)
    raise RuntimeError("The queue did not settle. Do not retry an uncertain effect.")


def scripted(source, current):
    fixture = sessions.SessionHost()
    probe = sessions.PROBE.replace(sessions.ANSWER, ANSWER)
    probe = probe.replace("    with (home / (", FINISHED + "    with (home / (")
    try:
        with patch.object(sessions, "PROBE", probe):
            fixture.setUp()
        root = fixture.fixture.root / "transfer"
        targets = [dict(machine=fixture.machine, slots=[dict(agent=a, account="native-" + a,
                        folder=str(fixture.fixture.project))]) for a in ("codex", "claude")]
        cli = sessions.test_pause.HGS
        reply = run_queue(source, current, root, targets, cli)
        with closing(Host(root / "operator", cli=cli)) as host:
            audit = host.audit(limit=6)
            assert [r["op"] for r in audit] == ["start", "send", "start", "send", "send"]
            assert [r["result"] for r in audit] == [None, 19, None, 23, 49]
            assert host._status() == "removed"
        assert len(fixture.admissions) == 5 and len(fixture.sends) == 3
        assert [x["receipt"] for x in reply["results"]] == [x[1] for x in fixture.sends]
        return reply
    finally:
        if not fixture.doCleanups():
            raise AssertionError("Session fixture cleanup failed")


def round_trip(binary, schedule=scripted):
    with parked(binary, NAME, operator.PROGRAM) as (owner, source):
        def current():
            if owner.poll() is not None:
                raise RuntimeError("The original test owner exited")
            # This private owner is parked awaiting stdin. It independently
            # reopens the team and every task before accepting anything.
            return source

        reply = schedule(source, current)
        assert [r["node"] for r in reply["results"]] == [1, 2, 3]
        output, _ = owner.communicate(input=encode(reply), timeout=30)
        assert owner.returncode == 0 and output.count(b"QUEUE_RETURNED=1") == 1, output[-500:]
        print("PASS 3 distinct results held for the owner. Task 4 waits for 3. Teams reserved task 5 once.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", type=Path, required=True)
    args = parser.parse_args()
    if not (os.environ.get("ZERUS_LAB_BWRAP") == os.environ.get("ZERUS_TEST_BWRAP") == "1"
            and os.environ.get("HGS_TEST_BIN")):
        parser.error("Set ZERUS_LAB_BWRAP=1, ZERUS_TEST_BWRAP=1 and HGS_TEST_BIN")
    round_trip(args.test)
    # Give Workroom its own interpreter and the same native test executable.
    # Its edited-source and successful returns are both required.
    subprocess.run([sys.executable, "-B", Path(__file__).with_name("workroom_handover_fixture.py"),
                    "--test", args.test], check=True)
