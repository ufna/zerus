"""Couple a disposable Teams store to a real session/1 operator with a scripted terminal.

Pass the --test executable printed by cargo test --no-run --bin hgs.
The separate real-agent test supplies the same bounded input through the CLI.
"""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import selectors
import subprocess
import sys
import time
import uuid

REPO = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(REPO / "examples/team-handover"), str(REPO)]
import bridge
import test_provider_session_host as sessions

MARKER = "HANDOVER_SNAPSHOT="
NAME = "handover_tests::external_review_round_trip"


def measure(source):
    task = source["snapshot"]["task"]
    current = []
    for row in task["log"]:
        if row["kind"] != "report":
            continue
        if row.get("reported_attempt") == source["hold"]["attempt"]:
            if row.get("stale") or row.get("report_applied") is not True or row.get("report_outcome") != "ready":
                raise ValueError("Unapplied current report")
            current.append(row)
        elif not row.get("stale") or row.get("report_applied") is not False:
            raise ValueError("Unexpected report from another attempt")
    if len(current) != 1:
        raise ValueError("Expected one current report")
    text = current[0]["text"].strip()
    if "\n" not in text:
        text = task["title"] + "\n" + text
    match = re.fullmatch(r"Add ([0-9]{1,9}) and ([0-9]{1,9})\nResult ([0-9]{1,10})", text)
    if not match:
        raise ValueError("Unexpected report")
    left, right, reported = map(int, match.groups())
    if (left, right) != (19, 23):
        raise ValueError("The original test inputs changed")
    return dict(nonce=source["hold"]["transfer"], left=left, right=right, reported=reported)


def run_review(source, read_current, root, target, cli, interval=.05, timeout=60):
    hold, snapshot = source["hold"], source["snapshot"]
    case = measure(source)
    bridge.stage(root, hold, snapshot, case, target, int(time.time()) + 600)
    assert not (root / "operator").exists()
    current = read_current()
    bridge.activate(root, cli, **current)
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        answer = bridge.step(root, cli, **read_current())
        if answer:
            # The operator and guest are gone. A lost response recovers the
            # original decision from the retained audit without a second send.
            assert answer == bridge.step(root, cli, **read_current())
            return answer
        time.sleep(interval)
    raise RuntimeError("Review did not settle. Do not reclaim an unresolved handover.")


def scripted(source, current):
    fixture = sessions.SessionHost()
    try:
        fixture.setUp()
        slot = dict(agent="codex", account="native-codex", folder=str(fixture.fixture.project))
        target = dict(machine=fixture.machine, slots=[slot])
        answer = run_review(source, current, fixture.fixture.root / "transfer", target, sessions.test_pause.HGS)
        assert len(fixture.admissions) == 2 and len(fixture.sends) == 1
        assert answer["request"] == fixture.sends[0][1]
        return answer
    finally:
        if not fixture.doCleanups():
            raise AssertionError("Session fixture cleanup failed")


def receive(owner, marker):
    """The owner waits for a response after each bounded JSON line."""
    data = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(owner.stdout, selectors.EVENT_READ)
        until = time.monotonic() + 85
        while time.monotonic() < until and len(data) < 600_000:
            if not selector.select(1):
                continue
            part = owner.stdout.read(65536)
            if not part:
                break
            data.extend(part)
            if marker.encode() in data and data.endswith(b"\n"):
                return json.loads(data.split(marker.encode(), 1)[1].splitlines()[0])
    raise RuntimeError(f"Missing fixture message {marker}")


@contextmanager
def private_owner(binary, name, module):
    # This entry is an ignored unit test with its own team, user and
    # temporary project. No command to create a team in an installed profile.
    program = bridge.digest(module.read_bytes())
    command = [str(binary), name, "--ignored", "--nocapture", "--test-threads=1"]
    env = dict(os.environ, ZERUS_HANDOVER_DIGEST=program)
    with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          bufsize=0) as owner:
        try:
            yield owner
        finally:
            if owner.poll() is None:
                owner.stdin.close()
                try:
                    owner.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    owner.kill()
                    owner.wait()


@contextmanager
def parked(binary, name=NAME, module=bridge.PROGRAM):
    with private_owner(binary, name, module) as owner:
        source = receive(owner, MARKER)
        assert source["hold"]["program"] == bridge.digest(module.read_bytes())
        print("Parked with original roster, queue and task history. Team journal entries",
              len(source["snapshot"]["journal"]), flush=True)
        yield owner, source


def round_trip(binary, review=scripted):
    with parked(binary) as (owner, source):
        hold, snapshot = source["hold"], source["snapshot"]

        def current():
            if owner.poll() is not None:
                raise RuntimeError("The original test owner exited")
            # The owner thread is blocked waiting for the result, with
            # no other writer. It reopens and compares all rows on return.
            return source

        answer = review(source, current)
        assert answer["result"] == 42 and answer["verdict"] == "accept"
        reply = bridge.release(hold, snapshot["team_id"], answer)
        output, _ = owner.communicate(input=bridge.encode(reply), timeout=30)
        assert owner.returncode == 0 and output.count(b"HANDOVER_RETURNED=1") == 1, output[-500:]
        print("PASS one submission, one review, operator removed, source restored, separate acceptance and Done.")


def external_review(fx, ref, task_uuid):
    """The equivalent native contract path, using the original fixture owner."""
    def task():
        return fx.json("task", "get", task_uuid, "--project", "teams-fixture", "--history-limit", "80",
                       "--attachments", "metadata", "--json")["task"]

    def current():
        status = fx.status()
        data = task()
        assert data["ref"] == ref and data["history_next"] is None
        journal = fx.json("team", "journal", "--team", fx.team, "--limit", "100", "--json")
        queue = fx.json("team", "queue", "--team", fx.team, "--limit", "100", "--json")
        assert not journal.get("next") and not queue.get("next")
        assert status["review_transfer"]["revision"] == status["team"]["revision"]
        return dict(hold=status["review_transfer"], snapshot=dict(team_id=fx.team, team=status["team"],
                    roster=status["members"], journal=journal["rows"], queue=queue["rows"],
                    history_revision=data["history_revision"], uuid=data["uuid"], project=data["project"],
                    task=data))

    source = task()
    assert source["title"] == "Add 19 and 23"
    previous = None
    for _ in range(3):
        revision = fx.status()["team"]["revision"]
        assert revision != previous
        start = dict(request_id=str(uuid.uuid4()), expected_revision=revision, team=fx.team,
                     node=fx.node_of(task_uuid)["id"], history_revision=source["history_revision"],
                     task=dict(project=source["project"], uuid=task_uuid),
                     program=bridge.digest(bridge.PROGRAM.read_bytes()))
        reply = fx.json("team", "park-review", "--json", stdin=json.dumps(start), ok=False)
        if reply.get("ok") is True:
            break
        assert (reply.get("error") or {}).get("code") == "stale_revision", reply
        previous = revision
    else:
        raise AssertionError("The team did not settle")
    frozen = current()
    assert frozen["hold"]["transfer"] == start["request_id"]
    answer = scripted(frozen, current)
    assert frozen == current()
    command = bridge.release(frozen["hold"], fx.team, answer)
    reply = fx.json("team", "reclaim-review", "--json", stdin=json.dumps(command))
    assert reply["ok"]
    return answer


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", type=Path, required=True)
    args = parser.parse_args()
    if not (os.environ.get("ZERUS_TEST_BWRAP") == "1" and os.environ.get("HGS_TEST_BIN")):
        parser.error("Set ZERUS_TEST_BWRAP=1 and HGS_TEST_BIN")
    round_trip(args.test)
