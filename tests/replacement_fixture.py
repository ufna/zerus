"""Replace a private active assignment, review it and advance its dependency.

Only the Rust test owner invokes the team writer. The two calculators and
the reviewer use ordinary session/1 grants. They never receive task IDs.
"""
import argparse
from contextlib import closing
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
import uuid
from unittest.mock import patch

import handover_fixture as harness
from handover_fixture import bridge, sessions
from test_provider_workflow import FINISHED
import replacement

NAME = "replacement_tests::external_replacement_round_trip"


def reply(owner, message):
    line = bridge.encode(message) + b"\n"
    assert len(line) <= 4096
    owner.stdin.write(line)
    owner.stdin.flush()


# Reuse the bounded scripted session/1 port. A later assignment can only
# reuse this original session. The guest sees two operands and an opaque ID.
CALCULATOR = sessions.PORT + '''
def native_step(path, call):
    target, = call({"op": "targets"})["targets"]
    started = dispatch(path, call, dict(op="start", id="worker", target=target))
    if "session" not in started:
        return started
    job = path.with_suffix(".dependent")
    key, text = json.loads((job if job.exists() else path).read_bytes())
    return dispatch(path, call, dict(op="send", id=key, session=started["session"], text=text))
'''


class Worker:
    def __init__(self, path, cli, target, attempt, title, repeat, interval, timeout):
        self.path, self.cli = path, cli
        self.interval, self.timeout = interval, timeout
        self.tasks = {}
        source = path.with_suffix(".py")
        source.write_text(CALCULATOR)
        budget = 3 if repeat else 2
        grant = dict(package="example.compute", project=str(uuid.uuid4()), sha256=bridge.digest(source.read_bytes()),
                     expires=int(time.time()) + 600, limit=budget, per_hour=budget, targets=[target])
        with closing(bridge.Host.install(path, source, grant, cli=cli)) as host:
            self.generation = host.generation
            host.state_dir.mkdir(mode=0o700, exist_ok=True)
        self.offer(attempt, title)

    def offer(self, attempt, title):
        assert str(uuid.UUID(attempt)) == attempt and attempt not in self.tasks
        assert title == ("Add 42 and 42" if self.tasks else "Add 19 and 23")
        key = bridge.digest(attempt.encode())
        job = [key, title]
        with closing(bridge.Host(self.path, cli=self.cli)) as host:
            assert host.generation == self.generation
            name = "checkpoint.dependent" if self.tasks else "checkpoint"
            bridge.record(host.state_dir / name, job)
            self.tasks[attempt] = job
            deadline = time.monotonic() + self.timeout
            while time.monotonic() < deadline:
                host.step()
                host.pump()
                rows = host.audit(limit=4)
                if rows and rows[-1]["id"] == key and rows[-1]["delivery"] == "submitted":
                    return
                time.sleep(self.interval)
            raise TimeoutError("Missing assignment receipt")

    def result(self, attempt):
        # Reconnect to the original installation after changing worker.
        key, text = self.tasks[attempt]
        with closing(bridge.Host(self.path, cli=self.cli)) as host:
            port = host.connect(self.generation)
            target, = port({"op": "targets"})["targets"]
            start = port(dict(op="receipt", request=dict(op="start", id="worker", target=target)))
            request = dict(op="send", id=key, session=start["session"], text=text)
            deadline = time.monotonic() + self.timeout
            while time.monotonic() < deadline:
                host.pump()
                receipt = port(dict(op="receipt", request=request))
                if receipt["status"] == "confirmed" and "result" in receipt:
                    assert type(receipt["result"]) is int and host.step() == receipt
                    return receipt["result"]
                time.sleep(self.interval)
        raise TimeoutError("Missing worker result")

    def retire(self):
        with closing(bridge.Host(self.path, cli=self.cli)) as host:
            assert host.generation == self.generation
            host.remove()
            rows = host.audit(limit=4)
            assert [r["op"] for r in rows] == ["start"] + ["send"] * len(self.tasks)
            assert all(r["state"] == "confirmed" for r in rows)
            assert [r["id"] for r in rows[1:]] == [j[0] for j in self.tasks.values()]
            return [r["request"] for r in rows]


def recover_choice(work, source):
    """Crash after saving the choice, before submitting the Teams decision."""
    approval = replacement.stage(work, source)
    code = """
import json, os, signal, sys
from pathlib import Path
repo, work = map(Path, sys.argv[1:])
sys.path[:0] = [str(repo / 'examples/team-handover'), str(repo)]
import replacement
source, approval = json.load(sys.stdin)
command = replacement.choose(work, source, approval)
print(replacement.digest(replacement.encode(command)), flush=True)
os.kill(os.getpid(), signal.SIGKILL)
"""
    child = subprocess.run([sys.executable, "-IB", "-c", code, harness.REPO, work],
                           input=bridge.encode([source, approval]), stdout=subprocess.PIPE, timeout=25)
    assert child.returncode == -signal.SIGKILL and (work / "choice").is_file()
    command = replacement.choose(work, source, approval)
    assert child.stdout.strip() == bridge.digest(bridge.encode(command)).encode()
    return command


def trial(binary, root, cli, targets, interval=.05, timeout=90):
    """The owner is a private Rust fixture. Its caller and member terminals are modeled."""
    with harness.private_owner(binary, NAME, bridge.PROGRAM) as owner:
        source = harness.receive(owner, "REPLACE_SNAPSHOT=")
        old = source["attempt"]
        title = source.pop("title")
        assert title == "Add 19 and 23"
        initial = Worker(root / "first", cli, targets[source["member"]], old, title, False, interval, timeout)
        print("Original started and delivered. Holding the answer until replacement.", flush=True)
        choice = recover_choice(root / "choice", source)
        print("Recovered the exact selection after SIGKILL.", flush=True)
        reply(owner, choice)
        active = harness.receive(owner, "ASSIGNMENT=")
        new = active["attempt"]
        assert new != old and active == dict(node=source["node"], task=source["task"],
                                             member=choice["member"], attempt=new, replaced=old)
        latest = Worker(root / "second", cli, targets[active["member"]], new, title, True, interval, timeout)
        print("Replacement started. Reopening original ledgers without another send.", flush=True)
        # Read the new answer first, then submit the old one first. The same
        # report bytes under different attempt identities must not be fungible.
        second = latest.result(new)
        first = initial.result(old)
        assert first == second == 42
        requests = initial.retire()
        reply(owner, dict(attempt=new, replaced=old, old_result=first, new_result=second))
        frozen = harness.receive(owner, harness.MARKER)
        hold, snapshot = frozen["hold"], frozen["snapshot"]
        assert hold["attempt"] == new and hold["program"] == bridge.digest(bridge.PROGRAM.read_bytes())
        assert snapshot["uuid"] == source["task"]["uuid"] and snapshot["team_id"] == source["team"]
        assert snapshot["task"]["title"] == title
        rows = [r for r in snapshot["task"]["log"] if r["kind"] == "report"]
        assert len(rows) == 2 and rows[0]["text"] == rows[1]["text"]
        by_id = {r["reported_attempt"]: r for r in rows}
        assert by_id[old]["stale"] and by_id[old]["report_applied"] is False
        assert by_id[new]["report_applied"] is True and not by_id[new].get("stale")
        print("Two identical reports. Old history only, replacement applied.", flush=True)

        def current():
            assert owner.poll() is None
            return frozen

        review = harness.run_review(frozen, current, root / "review", targets["review"], cli, interval, timeout)
        assert review["verdict"] == "accept" and review["result"] == 42
        requests.extend([review["launch"], review["request"]])
        response = bridge.release(hold, snapshot["team_id"], review)
        reply(owner, response)
        downstream = harness.receive(owner, "DEPENDENT=")
        assert downstream["node"] != source["node"] and downstream["member"] == active["member"]
        assert downstream["input"] == second and downstream["attempt"] not in (old, new)
        print("Owner accepted 42. Dispatching dependent on original replacement session.", flush=True)
        assert downstream["title"] == f"Add {second} and {second}"
        latest.offer(downstream["attempt"], downstream["title"])
        result = latest.result(downstream["attempt"])
        assert result == 84
        requests.extend(latest.retire())
        assert len(set(requests)) == len(requests) == 7
        data = dict(attempt=downstream["attempt"], result=result)
        output, _ = owner.communicate(input=bridge.encode(data) + b"\n", timeout=45)
        assert owner.returncode == 0 and output.count(b"HANDOVER_RETURNED=1") == 1, output[-500:]
        print("PASS two tasks Done, dependent returned 84 once. Three starts, four sends.", flush=True)


ANSWER = '''
    if agent == "codex" and not deferred_start:
        event("UserPromptSubmit", prompt=text, require_success=True)
        prompt()
    value = {"Add 19 and 23": 42, "Add 42 and 42": 84}[item]
'''


def scripted(binary):
    fixture = sessions.SessionHost()
    probe = sessions.PROBE.replace(sessions.ANSWER, ANSWER)
    probe = probe.replace("    with (home / (", FINISHED + "    with (home / (")
    try:
        with patch.object(sessions, "PROBE", probe):
            fixture.setUp()
        slot = dict(agent="codex", account="native-codex", folder=str(fixture.fixture.project))
        target = dict(machine=fixture.machine, slots=[slot])
        targets = {k: target for k in ("m1", "m2", "m4", "review")}
        trial(binary, fixture.fixture.root, sessions.test_pause.HGS, targets)
        assert len(fixture.admissions) == 7 and len(fixture.sends) == 4
    finally:
        if not fixture.doCleanups():
            raise AssertionError("Session fixture cleanup failed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", type=Path, required=True)
    args = parser.parse_args()
    if not (os.environ.get("ZERUS_TEST_BWRAP") == "1" and os.environ.get("HGS_TEST_BIN")):
        parser.error("Set ZERUS_TEST_BWRAP=1 and HGS_TEST_BIN")
    scripted(args.test)
