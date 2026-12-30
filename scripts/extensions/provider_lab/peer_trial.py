"""Two disposable owners, using subprocess pipes by default or an explicit SSH peer.

A separate keeper owns each private temporary directory and exits on stdin EOF.
Only the data connection carries operations. Killing it tests a real transport
disconnect while the keeper stays alive. This does not disable the network,
exercise agent software or implement production caller authentication. SSH uses
the operator's preconfigured trusted host and account. Use only a trusted kit.

Payloads stay local. Each owner sees a synthetic ID and SHA-256, records the
exact request in the same reservation protocol as owner.py and appends the ID
to a scratch file. These are markers for delivery, never live session actions.
"""

import argparse
from contextlib import closing, ExitStack
from hashlib import sha256
import json
from pathlib import Path
import re
import select
import shlex
import signal
import socket
import subprocess
import sys
import time

if __package__:
    from . import channel, lab, owner
else:
    import channel
    import lab
    import owner


LIMIT = 4096
TIMEOUT = 20
SOURCES = ("channel.py", "lab.py", "owner.py", "peer_trial.py", "protocol.py")

# Fixed bootstrap. No caller-supplied filename, command or shell fragment.
_KEEPER = r"""
from pathlib import Path
import signal, sys, tempfile
def stop(*args):
    raise SystemExit(1)
for sig in (signal.SIGHUP, signal.SIGTERM):
    signal.signal(sig, stop)
with tempfile.TemporaryDirectory(prefix="zerus-peer-", dir="/tmp") as name:
    root = Path(name)
    for filename in ("channel.py", "lab.py", "owner.py", "peer_trial.py", "protocol.py"):
        size = int.from_bytes(sys.stdin.buffer.read(4), "big")
        if not 0 < size <= 65536:
            raise ValueError("invalid source size")
        code = sys.stdin.buffer.read(size)
        if len(code) != size:
            raise EOFError("short source")
        (root / filename).write_bytes(code)
    sys.path.insert(0, name)
    import peer_trial
    peer_trial._serve(root)
print("clean", flush=True)
"""

# A separate SSH command bridges one private socket. It knows no ledger paths.
_BRIDGE = r"""
import os, select, socket, sys
with socket.socket(socket.AF_UNIX) as pipe:
    pipe.connect(sys.argv[1])
    while True:
        ready, _, _ = select.select([0, pipe], [], [])
        if 0 in ready:
            data = os.read(0, 4096)
            if not data:
                break
            pipe.sendall(data)
        if pipe in ready:
            data = pipe.recv(4096)
            if not data:
                break
            sys.stdout.buffer.write(data)
            sys.stdout.buffer.flush()
"""


def _command(host, program, *args):
    if host is None:
        return [sys.executable, "-ISB", "-c", program, *args]
    if not isinstance(host, str) or not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", host):
        raise ValueError("expected an explicit trusted SSH alias")
    return [
        "ssh", "-T", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes",
        "-o", "UpdateHostKeys=no", "-o", "ConnectTimeout=8", "-o", "ControlPath=none",
        "-o", "ForwardAgent=no", "-o", "ClearAllForwardings=yes",
        host, shlex.join(["/usr/bin/python3", "-ISB", "-c", program, *args]),
    ]


def _read(pipe):
    return channel._receive(pipe, time.monotonic() + TIMEOUT)


def _execute(root, identity, envelope, pipe):
    with closing(owner._connect(root)) as db:
        if envelope == {"revoke": True}:
            return {"fenced": owner._fence(db, identity, 1)}
        if envelope == {"count": True}:
            with (root / "effects").open("rb") as markers:
                return {"count": sum(1 for _ in markers)}
        request = envelope["request"]
        response = owner._admit(db, identity, 1, request)
        if response is not None:
            return response
        with (root / "effects").open("ab") as markers:
            owner._append(markers.fileno(), request["id"])
        phase = envelope.get("disconnect")
        if phase != "executed":
            response = owner._confirm(db, 1, request)
        if phase:
            # Deterministic test barrier. The caller kills the actual data
            # transport here. Never release a response for this submission.
            channel._send(pipe, {"barrier": phase})
            _read(pipe)
            raise AssertionError("fault connection survived")
        return response


def _serve(root):
    state = root / "state"
    identity, session = lab.opaque(), lab.opaque()
    owner._create(state, identity, session)
    (state / "effects").touch(mode=0o600)
    endpoint = str(root / "ipc")
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(endpoint)
        listener.listen(1)
        ready = json.dumps({"endpoint": endpoint, "session": session, "os": sys.platform,
                            "python": list(sys.version_info[:3])}).encode()
        sys.stdout.buffer.write(len(ready).to_bytes(4, "big") + ready)
        sys.stdout.buffer.flush()
        remaining = LIMIT
        while remaining:
            readable, _, _ = select.select([0, listener], [], [], 1800)
            if 0 in readable or not readable:
                return
            pipe, _ = listener.accept()
            with pipe:
                try:
                    channel._send(pipe, {"session": session})
                    while remaining:
                        readable, _, _ = select.select([0, pipe], [], [], 1800)
                        if 0 in readable or not readable:
                            return
                        remaining -= 1
                        result = _execute(state, identity, _read(pipe), pipe)
                        channel._send(pipe, result)
                except (ConnectionError, EOFError, TimeoutError):
                    continue


class _Link:
    def __init__(self, host, program, *args):
        command = _command(host, program, *args)
        self.pipe, child = socket.socketpair()
        self.pipe.settimeout(TIMEOUT)
        try:
            with child:
                self.process = subprocess.Popen(command, stdin=child, stdout=child, close_fds=True)
        except BaseException:
            self.pipe.close()
            raise

    def close(self, verify=False):
        if self.pipe.fileno() < 0:
            return
        try:
            self.pipe.shutdown(socket.SHUT_WR)
            if verify:
                with self.pipe.makefile("rb") as reader:
                    owner._check(reader.readline(64) == b"clean\n", "unverified temporary cleanup")
            owner._check(self.process.wait(timeout=TIMEOUT) == 0, "peer exit")
        finally:
            self.pipe.close()
            owner._reap(self.process)

    def cut(self):
        owner._reap(self.process)
        self.pipe.close()
        return self.process.returncode


class _Peer:
    def __init__(self, host, sources):
        self.host = host
        self.link = None
        self.keeper = _Link(host, _KEEPER)
        try:
            for code in sources:
                self.keeper.pipe.sendall(len(code).to_bytes(4, "big") + code)
            ready = _read(self.keeper.pipe)
            self.endpoint = ready["endpoint"]
            if not re.fullmatch(r"/tmp/zerus-peer-[a-z0-9_]{8}/ipc", self.endpoint):
                raise ValueError("unexpected temporary endpoint")
            self.session = ready["session"]
            self.platform = {"os": ready["os"], "python": ready["python"]}
            self.connect()
        except BaseException:
            self.keeper.close()
            raise

    def connect(self):
        if self.link is not None:
            raise RuntimeError("already connected")
        link = _Link(self.host, _BRIDGE, self.endpoint)
        try:
            owner._check(_read(link.pipe) == {"session": self.session}, "changed owner")
        except BaseException:
            link.close()
            raise
        self.link = link

    def disconnect(self):
        if self.link:
            status = self.link.cut()
            self.link = None
            return status

    def call(self, envelope):
        if self.link is None:
            return {"status": "unknown"}
        try:
            channel._send(self.link.pipe, envelope)
            response = _read(self.link.pipe)
        except (ConnectionError, EOFError, TimeoutError):
            self.disconnect()
            if envelope.get("disconnect"):
                raise AssertionError("connection lost before the test barrier")
            return {"status": "unknown"}
        if "barrier" in response:
            owner._check(response["barrier"] == envelope["disconnect"], "unexpected barrier")
            owner._check(self.disconnect() == -signal.SIGKILL, "missed transport fault")
            return {"status": "unknown"}
        return response

    def close(self):
        try:
            if self.link:
                self.link.close()
        finally:
            self.keeper.close(verify=True)


class Peers:
    """Sequential trusted harness. Index 0 is local and 1 is the second owner."""

    def __init__(self, ssh=None):
        self.stack = ExitStack()
        self.peers = []
        self.revoking = False
        sources = []
        for filename in SOURCES:
            with Path(__file__).with_name(filename).open("rb") as source:
                code = source.read(65537)
            if not 0 < len(code) <= 65536:
                raise ValueError("source size")
            sources.append(code)
        try:
            for host in (None, ssh):
                peer = _Peer(host, sources)
                self.stack.callback(peer.close)
                self.peers.append(peer)
        except BaseException:
            self.close()
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        self.stack.close()

    def _peer(self, index):
        if type(index) is not int or index not in (0, 1):
            raise ValueError("invalid peer")
        return self.peers[index]

    def _call(self, index, request_id, payload, lookup=False, disconnect=None):
        if not lab.valid_id(request_id) or not isinstance(payload, bytes):
            raise ValueError("expected synthetic request ID and bytes")
        peer = self._peer(index)
        request = {"op": "send", "session": peer.session, "id": request_id,
                   "text": sha256(payload).hexdigest()}
        if lookup:
            request = {"op": "receipt", "request": request}
        return peer.call({"request": request, "disconnect": disconnect})

    def submit(self, index, request_id, payload):
        if self.revoking:
            return "refused"
        return self._call(index, request_id, payload)["status"]

    def receipt(self, index, request_id, payload):
        return self._call(index, request_id, payload, lookup=True)["status"]

    def count(self, index):
        return self._peer(index).call({"count": True})["count"]

    def reconnect(self, index):
        """Restore the data transport without reissuing any requests."""
        self._peer(index).connect()

    def revoke(self):
        """Retry only this idempotent fence. Return all still-unconfirmed owners."""
        self.revoking = True
        return [i for i, peer in enumerate(self.peers)
                if peer.call({"revoke": True}) != {"fenced": True}]


def run_peer_trial(ssh=None):
    """Interrupt the second owner's transport. Keep the affected owner set fixed."""
    with Peers(ssh) as pair:
        peer = pair.peers[1]
        first = (1, "first", b"sample")
        owner._check(pair.submit(0, "first", b"local") == "confirmed", "local owner")
        owner._check(pair._call(*first, disconnect="confirmed") == {"status": "unknown"},
                     "response not lost")
        owner._check(peer.link is None, "connection survived")
        pair.reconnect(1)
        receipt = pair.receipt(*first)
        owner._check(receipt == "confirmed" and pair.submit(*first) == receipt, "lost receipt")
        owner._check(pair._call(1, "first", b"changed") == lab.refused("conflict"), "input changed")
        owner._check(pair.count(1) == 1, "duplicate marker")

        second = (1, "second", b"sample")
        owner._check(pair._call(*second, disconnect="executed") == {"status": "unknown"},
                     "interruption not visible")
        pending = pair.revoke()
        owner._check(pending == [1], "premature revocation")
        pair.reconnect(1)
        uncertain = pair.receipt(*second)
        # A delayed duplicate on the far side still meets the durable record.
        owner._check(uncertain == "unknown" and pair._call(*second)["status"] == uncertain,
                     "replayed")
        owner._check(not pair.revoke(), "missing revocation")
        peer.disconnect()
        pair.reconnect(1)
        for index in (0, 1):
            owner._check(pair._call(index, "late", b"later") == lab.refused("disabled"),
                         "fence lost")
        counts = [pair.count(index) for index in (0, 1)]
        owner._check(counts == [1, 2], "unexpected marker count")
        return {"transport": "ssh" if ssh is not None else "loopback",
                "owners": [p.platform for p in pair.peers], "markers": counts,
                "faults": ["SIGKILL after receipt commit", "SIGKILL before receipt commit"],
                "afterCommit": receipt, "beforeCommit": uncertain, "pending": pending,
                "afterAcknowledgement": 0, "duplicates": 0}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ssh", help="explicit trusted SSH alias for the second disposable owner")
    print(json.dumps(run_peer_trial(parser.parse_args().ssh), indent=2))
