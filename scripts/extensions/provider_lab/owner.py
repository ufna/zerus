"""Disposable POSIX crash trial for send/1 and receipt/2.

One SQLite ledger per synthetic owner and installation lineage. Trusted setup
binds the owner, installation generation and current launch. The child sees
the first two through its launcher, never in a provider request. The only
effect is an append to an inherited disposable file. Duplicates would be
visible, since the agent does no deduplication.

The provider and transport are forwarding stubs. Round trips at four barriers
give deterministic fault injection, including loss of a committed response.
Local anonymous socket pairs use channel.py's bounded framing. They exercise
EOF and process death. Remote authentication, SSH, OS isolation, native agents,
power loss and independent machines remain untested. The coordinator must
remember all affected owners until each acknowledges its own durable fence.
"""

from contextlib import closing, ExitStack
from hashlib import sha256
import json
import os
from pathlib import Path
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

if __name__ == "__main__":
    # -I drops the script directory. Import only from the fixed trusted kit.
    sys.path.insert(0, str(Path(__file__).resolve().parent))
if __package__:
    from . import channel, lab
else:
    import channel
    import lab


ROLES = ("provider", "transport", "supervisor", "agent")
PHASES = ("before", "reserved", "executed", "confirmed")
TIMEOUT = 5


def _check(ok, message):
    if not ok:
        raise AssertionError(message)


def _connect(root):
    db = sqlite3.connect((root.resolve() / "ledger").as_uri() + "?mode=rw",
                         uri=True, timeout=2)
    db.execute("PRAGMA synchronous=FULL")
    return db


def _create(root, owner, session):
    root.mkdir(mode=0o700)
    with closing(sqlite3.connect(root / "ledger")) as db, db:
        db.executescript("""
            CREATE TABLE binding (
              owner TEXT PRIMARY KEY, generation INTEGER, session TEXT, revoked INTEGER
            );
            CREATE TABLE launches (session TEXT PRIMARY KEY);
            CREATE TABLE receipts (
              generation INTEGER, id TEXT, digest TEXT, session TEXT, status TEXT,
              PRIMARY KEY(generation, id)
            );
            CREATE UNIQUE INDEX unsettled ON receipts(session) WHERE status='unknown';
        """)
        db.execute("INSERT INTO binding VALUES(?,1,?,0)", (owner, session))
        db.execute("INSERT INTO launches VALUES(?)", (session,))


def _change(root, owner, generation, session, replacement, upgrade=False):
    """Trusted harness only. A replacement launch gets a fresh opaque handle."""
    if type(upgrade) is not bool or not lab.valid_request(_request(replacement)):
        return False
    with closing(_connect(root)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        row = db.execute("SELECT generation, session, revoked FROM binding WHERE owner=?",
                         (owner,)).fetchone()
        if not row or row[:2] != (generation, session) or (row[2] and not upgrade):
            return False
        if not db.execute("INSERT OR IGNORE INTO launches VALUES(?)", (replacement,)).rowcount:
            return False
        db.execute("UPDATE binding SET generation=?, session=?, revoked=0",
                   (generation + int(upgrade), replacement))
        return True


def _fence(db, owner, generation):
    with db:
        db.execute("BEGIN IMMEDIATE")
        result = db.execute("UPDATE binding SET revoked=1 WHERE owner=? AND generation=?",
                            (owner, generation))
        return result.rowcount == 1


def _admit(db, owner, generation, request):
    """Only a just-committed reservation returns None and may reach the agent."""
    lookup = request.get("op") == "receipt"
    effect = request.get("request") if lookup else request
    if not lab.valid_request(request) or effect.get("op") != "send":
        return lab.refused("input")
    digest = sha256(json.dumps(effect, sort_keys=True).encode()).hexdigest()
    with db:
        db.execute("BEGIN IMMEDIATE")
        binding = db.execute(
            "SELECT session FROM binding WHERE owner=? AND generation=? AND revoked=0",
            (owner, generation),
        ).fetchone()
        if not binding:
            return lab.refused("disabled")
        previous = db.execute(
            "SELECT digest,status FROM receipts WHERE generation=? AND id=?",
            (generation, effect["id"]),
        ).fetchone()
        if previous:
            if digest != previous[0]:
                return lab.refused("conflict")
            return {"status": previous[1]}
        if lookup:
            return {"status": "absent"}
        if binding[0] != effect["session"]:
            return lab.refused("stale")
        if db.execute("SELECT 1 FROM receipts WHERE session=? AND status='unknown'",
                      binding).fetchone():
            return lab.refused("unsettled")
        db.execute("INSERT INTO receipts VALUES(?,?,?,?,'unknown')",
                   (generation, effect["id"], digest, binding[0]))
    return None


def _read(pipe):
    return channel._receive(pipe, time.monotonic() + TIMEOUT)


def _exchange(pipe, message):
    pipe.settimeout(TIMEOUT)
    channel._send(pipe, message)
    return _read(pipe)


def _append(fd, value):
    _check(lab.valid_id(value), "invalid marker")
    marker = (value + "\n").encode()
    _check(os.write(fd, marker) == len(marker), "short marker")
    os.fsync(fd)


def _confirm(db, generation, request):
    with db:
        changed = db.execute(
            "UPDATE receipts SET status='confirmed' WHERE generation=? AND id=? "
            "AND status='unknown'", (generation, request["id"]),
        )
        _check(changed.rowcount == 1, "lost reservation")
    return {"status": "confirmed"}


def _supervise(upstream, agent, owner, generation):
    def barrier(phase):
        tick = {"phase": phase}
        _check(_exchange(upstream, tick) == tick and _exchange(agent, tick) == tick,
               "lost barrier")

    request = _read(upstream)
    with closing(_connect(Path.cwd())) as db:
        barrier("before")
        response = _admit(db, owner, generation, request)
        if response is not None:
            return response
        barrier("reserved")
        proof = _exchange(agent, {"append": request["id"]})
        _check(proof == {"applied": request["id"]}, "missing agent response")
        barrier("executed")
        response = _confirm(db, generation, request)
        barrier("confirmed")
        return response


def _agent(upstream):
    for _ in range(len(PHASES) + 1):
        message = _read(upstream)
        if "append" in message:
            value = message["append"]
            _append(1, value)
            message = {"applied": value}
        channel._send(upstream, message)


def _relay(upstream, downstream):
    for _ in range(len(PHASES) + 1):
        response = _exchange(downstream, _read(upstream))
        channel._send(upstream, response)
        if "phase" not in response:
            return


def _child(role, owner, generation):
    with socket.socket(fileno=0) as upstream:
        if role == "agent":
            _agent(upstream)
        elif role == "fence":
            # Separate operator channel. No provider wire command can do this.
            _check(_read(upstream) == {"revoke": True}, "bad fence")
            with closing(_connect(Path.cwd())) as db:
                channel._send(upstream, {"fenced": _fence(db, owner, generation)})
        else:
            with socket.socket(fileno=1) as downstream:
                if role == "supervisor":
                    result = _supervise(upstream, downstream, owner, generation)
                    channel._send(upstream, result)
                else:
                    _check(role in ("transport", "provider"), "invalid role")
                    _relay(upstream, downstream)


def _reap(child):
    if child.poll() is None:
        child.kill()
    child.wait(timeout=TIMEOUT)


def _settle(front, children):
    # Let EOF propagate before counting effects. Only the injected victim may
    # need to be killed. ExitStack still cleans up a failed test or timeout.
    front.close()
    for role, child in children.items():
        _check(child.wait(timeout=TIMEOUT) == 0, "unexpected exit of " + role)


def _launch(stack, root, owner, generation, roles):
    """Each duplex pipe end has just one holder once startup completes."""
    children = {}
    front, incoming = socket.socketpair()
    stack.enter_context(front)
    stack.enter_context(incoming)
    for role in roles:
        if role == "agent":
            outgoing = stack.enter_context((root / "effects").open("ab"))
        elif role == "fence":
            outgoing = subprocess.DEVNULL
        else:
            outgoing, following = socket.socketpair()
            stack.enter_context(outgoing)
            stack.enter_context(following)
        process = subprocess.Popen(
            [sys.executable, "-ISB", str(Path(__file__).resolve()), role, owner, str(generation)],
            cwd=root, env={}, close_fds=True, stdin=incoming, stdout=outgoing,
        )
        stack.callback(_reap, process)
        children[role] = process
        incoming.close()
        if role != "fence":
            outgoing.close()
        if role not in ("agent", "fence"):
            incoming = following
    return front, children


def _call(root, owner, generation, request, *, fault=None, hook=None):
    """Run one complete chain. The harness kills only its own disposable child."""
    with ExitStack() as stack:
        front, children = _launch(stack, root, owner, generation, ROLES)
        reply = _exchange(front, request)
        for phase in PHASES:
            if "phase" not in reply:
                break
            _check(reply == {"phase": phase}, "out-of-order barrier")
            if hook:
                hook(phase)
            if fault and fault[1] == phase:
                child = children.pop(fault[0])
                child.kill()
                _check(child.wait(timeout=TIMEOUT) == -signal.SIGKILL, "missed fault")
                try:
                    _exchange(front, reply)
                except (EOFError, ConnectionError):
                    _settle(front, children)
                    return {"status": "disconnected"}
                raise AssertionError("disconnect masked")
            reply = _exchange(front, reply)
        _check(not fault and "status" in reply, "missed phase")
        _settle(front, children)
        return reply


def _revoke(owners, generation, offline=()):
    pending = []
    for owner, root in owners.items():
        with ExitStack() as stack:
            front, children = _launch(stack, root, owner, generation, ("transport", "fence"))
            if owner in offline:
                _reap(children.pop("transport"))
            try:
                reply = _exchange(front, {"revoke": True})
            except (EOFError, ConnectionError, TimeoutError):
                reply = {}
            if reply != {"fenced": True}:
                pending.append(owner)
            _settle(front, children)
    return pending


def _request(session="a" * 32):
    return {"op": "send", "id": "request-1", "text": "synthetic", "session": session}


def _case(root, role, phase):
    request = _request()
    _create(root, "west", request["session"])

    def call(message, **kwargs):
        return _call(root, "west", 1, message, **kwargs)

    expected = {"before": "absent", "reserved": "unknown", "executed": "unknown",
                "confirmed": "confirmed"}[phase]
    outcome = call(request, fault=(role, phase))
    _check(outcome["status"] == "disconnected", "response not lost")
    # Restart every process. Read only the original receipt before probing duplicates.
    lookup = {"op": "receipt", "request": request}
    _check(call(lookup) == {"status": expected}, "receipt mismatch")
    if expected != "absent":
        _check(call(request) == {"status": expected}, "duplicate changed outcome")
        _check(call(dict(request, text="different")) == lab.refused("conflict"), "input changed")
    count = int(phase in ("executed", "confirmed"))
    _check((root / "effects").read_text().splitlines() == [request["id"]] * count,
           "unexpected physical effects")
    return {"killed": role, "phase": phase, "receipt": expected, "effects": count,
            "duplicateAndConflictChecked": expected != "absent"}


def _partition(root):
    owners = {key: root / key for key in ("west", "east")}
    for owner, path in owners.items():
        _create(path, owner, _request()["session"])
    pending = _revoke(owners, 1, offline=("east",))
    _check(pending == ["east"], "premature revocation")
    _check(_call(owners["west"], "west", 1, _request()) == lab.refused("disabled"),
           "reachable owner not fenced")
    # Simulate a delayed request already on the far side of the partition.
    _check(_call(owners["east"], "east", 1, _request()) == {"status": "confirmed"},
           "unreachable owner incorrectly marked fenced")
    _check(not _revoke(owners, 1), "revocation did not settle")
    for owner, path in owners.items():
        request = dict(_request(), id="request-2")
        _check(_call(path, owner, 1, request) == lab.refused("disabled"), "fence lost")
        expected = b"request-1\n" if owner == "east" else b""
        _check((path / "effects").read_bytes() == expected, "effect after revocation")
    return {"pending": pending, "admittedWhilePending": 1, "afterAcknowledgement": 0}


def run_fault_matrix():
    """Return redacted evidence. All state, effects and child processes are disposable."""
    if os.name != "posix":
        raise RuntimeError("local fault trial requires POSIX")
    with tempfile.TemporaryDirectory() as name:
        root = Path(name)
        cases = [_case(root / (role + "-" + phase), role, phase)
                 for role in ROLES for phase in PHASES]
        return {"scope": "local POSIX IPC, synthetic send, SQLite owner",
                "operations": ["send/1", "receipt/2"], "generation": 1,
                "requestId": _request()["id"],
                "cases": cases, "partition": _partition(root)}


if __name__ == "__main__":
    if len(sys.argv) == 1:
        print(json.dumps(run_fault_matrix(), indent=2))
    else:
        try:
            _child(sys.argv[1], sys.argv[2], int(sys.argv[3]))
        except (EOFError, ConnectionError):
            pass
