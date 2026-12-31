"""Run one full WhiteWh build over a preconfigured SSH worker channel."""
import argparse
from contextlib import closing, contextmanager
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import select
import sqlite3
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import offload
    from offload import runner, worker, source, canonical, _digest, _require
finally:
    sys.path.pop(0)


@dataclass(frozen=True)
class Peer:
    alias: str
    worker_sha256: str
    slots: int = 1
    wait: int = 0
    profile: Path = None


def _argv(peer):
    # The administrator selects a single remote program. There is no remote
    # shell command, destination path or recipe text on the command line.
    profile = ["-F", str(peer.profile)] if peer.profile is not None else []
    return ["/usr/bin/ssh", *profile, "-T", "-a", "-x", "-oBatchMode=yes", "-oConnectTimeout=10",
            "-oStrictHostKeyChecking=yes", "-oUpdateHostKeys=no", "-oClearAllForwardings=yes",
            "-oControlPath=none", "--", peer.alias]


def _route(peer):
    _require(sys.platform == "linux" and type(peer.alias) is str
             and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", peer.alias)
             and runner._hex(peer.worker_sha256) and type(peer.slots) is int and 1 <= peer.slots <= 32
             and type(peer.wait) is int and 0 <= peer.wait <= 300, "invalid_peer")
    profile = None
    if peer.profile is not None:
        path = peer.profile
        _require(path.is_absolute() and path.resolve(strict=True) == path and
                 not any((parent / ".git").exists() for parent in path.parents), "private_profile")
        profile = _digest([str(path), source._sha(source._read(path, 32768, worker._file(path, 32768)))])
    return dict(version=1, alias=peer.alias, slots=peer.slots, wait=peer.wait,
                profileSha256=profile, linkSha256=source._sha(Path(__file__).read_bytes()),
                runtimeSha256=worker._runtime())


def plan(host, job, peer, until, folder):
    """Review locally. No connection, reservation or disclosure."""
    return offload.plan(host, job, peer.worker_sha256, until, folder, route=_route(peer))[0]


def _ready(pipe, mode, deadline):
    poll = select.poll()
    poll.register(pipe, mode)
    delay = deadline - time.monotonic()
    _require(delay > 0 and poll.poll(int(delay * 1000)), "worker_timeout")


def _write(process, data, deadline):
    remaining = memoryview(data)
    while remaining:
        _ready(process.stdin, select.POLLOUT, deadline)
        count = os.write(process.stdin.fileno(), remaining[:4096])
        _require(count > 0, "disconnected")
        remaining = remaining[count:]


def _read(process, deadline):
    buf = bytearray()
    while len(buf) <= 32768:
        _ready(process.stdout, select.POLLIN, deadline)
        part = os.read(process.stdout.fileno(), 4096)
        _require(part, "lost_response")
        buf.extend(part)
        if b"\n" in part:
            _require(len(buf) <= 32769 and buf.endswith(b"\n"), "invalid_frame")
            value = json.loads(buf, object_pairs_hook=runner._unique)
            _require(type(value) is dict and canonical(value) + b"\n" == buf, "invalid_frame")
            return value
    raise runner.ReviewError("invalid_frame")


@contextmanager
def _channel(peer, scope):
    target = scope["offload"]
    deadline = time.monotonic() + min(86400, target["expires"] - time.time())
    _require(deadline > time.monotonic() and target["route"] == _route(peer)
             and target["workerSha256"] == peer.worker_sha256, "changed_peer")
    try:
        with subprocess.Popen(_argv(peer), bufsize=0, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as proc:
            try:
                hello = _read(proc, min(deadline, time.monotonic() + 30))
                expected = dict(version=1, workerSha256=peer.worker_sha256, recipeSha256=scope["recipeSha256"],
                                slots=peer.slots, wait=peer.wait)
                _require(canonical(hello) == canonical(expected), "wrong_worker")
                yield proc, deadline
                proc.stdin.close()
                _require(proc.wait(timeout=10) == 0, "lost_response")
            finally:
                if proc.poll() is None:
                    proc.stdin.close()
                    try:
                        proc.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        proc.kill()
    except (OSError, ValueError, RecursionError, OverflowError, TypeError, KeyError, subprocess.SubprocessError):
        raise runner.ReviewError("inspect_original_ticket") from None


def _freeze(folder, scope, copy):
    """Verify an anonymous copy before any bytes can leave the controller."""
    _require(worker._folder(folder) == scope["offload"]["folderSha256"], "changed_transfer")
    path = folder / "source.tar"
    stamp = worker._file(path, source.MAX_ARCHIVE)
    digest = hashlib.sha256()
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        _require(os.path.samestat(stamp, os.fstat(stream.fileno())), "changed_transfer")
        while copy.tell() < stamp.st_size:
            chunk = stream.read(min(stamp.st_size - copy.tell(), 1 << 20))
            _require(chunk, "changed_transfer")
            digest.update(chunk)
            copy.write(chunk)
    _require(digest.hexdigest() == scope["snapshotSha256"], "changed_transfer")
    copy.seek(0)
    return stamp.st_size


def _verify_plan(review, scope, request, size):
    remote = review["scope"]
    target = scope["offload"]
    route = target["route"]
    pool = remote["resource"]
    _require(set(review) == {"scope", "scopeSha256"} and review["scopeSha256"] == _digest(remote)
             and set(remote) == {"request", "workerSha256", "inputsSha256", "runtimeSha256", "platformSha256",
                                 "resource", "steps", "source"}
             and canonical(remote["request"]) == canonical(request)
             and remote["workerSha256"] == target["workerSha256"]
             and remote["runtimeSha256"] == route["runtimeSha256"]
             and runner._hex(remote["inputsSha256"]) and runner._hex(remote["platformSha256"])
             and canonical(remote["steps"]) == canonical(scope["steps"])
             and type(pool["capacity"]) is int and route["slots"] <= pool["capacity"] <= 32
             and runner._hex(pool["identity"])
             and canonical(pool) == canonical(dict(capacity=pool["capacity"], identity=pool["identity"],
                                                   count=route["slots"], wait=route["wait"]))
             and canonical(remote["source"]) == canonical(dict(files=scope["source"]["files"],
                       sourceBytes=scope["source"]["sourceBytes"], archiveBytes=size)), "wrong_worker_plan")


def _admit(host, job, saved, peer, inputs, review=None):
    """Linearize authority on the controller. No SSH I/O while locked."""
    fresh, (_, _, steps, _) = inputs
    with host._lock(seconds=1), host.db as db:
        db.execute("BEGIN IMMEDIATE")
        target = saved["scope"]["offload"]
        _require(target["route"] == _route(peer) and target["controllerSha256"] == offload._controller(),
                 "changed_peer")
        offload._check_transfer(host, job, saved, fresh, steps)
        if review is not None:
            db.execute("""CREATE TABLE IF NOT EXISTS whitewh_links(
                request TEXT PRIMARY KEY, approved TEXT NOT NULL, plan TEXT NOT NULL, platform TEXT NOT NULL)""")
            db.execute("INSERT INTO whitewh_links VALUES(?,?,?,?)", (saved["request"], saved["scopeSha256"],
                       review["scopeSha256"], review["scope"]["platformSha256"]))


def _send(host, job, peer, until, folder, expected):
    proposed = plan(host, job, peer, until, folder)
    _require(proposed["scopeSha256"] == expected, "different_proposal")
    scope = proposed["scope"]
    # Check availability before spending the ticket. A second connection
    # starts only after expensive source preparation has finished.
    with _channel(peer, scope):
        pass
    request = offload.issue(host, job, peer.worker_sha256, until, folder, expected, route=_route(peer))
    saved = runner.status(host.root, job.ticket)
    _require(saved["scopeSha256"] == expected and saved["request"] == request["request"], "wrong_request")
    with tempfile.TemporaryFile(dir="/tmp") as archive:
        size = _freeze(folder, scope, archive)
        inputs = runner._inputs(job, host.root, remote=True)
        with _channel(peer, scope) as (proc, deadline):
            _admit(host, job, saved, peer, inputs)
            end = min(deadline, time.monotonic() + 600)
            _write(proc, canonical(dict(op="plan", request=request, bytes=size)) + b"\n", end)
            while chunk := archive.read(1 << 18):
                _write(proc, chunk, end)
            reviewed = _read(proc, min(deadline, time.monotonic() + 300))
            _verify_plan(reviewed, scope, request, size)
            _admit(host, job, saved, peer, inputs, reviewed)
            _write(proc, canonical(dict(op="run", scopeSha256=reviewed["scopeSha256"])) + b"\n", deadline)
            answer = _read(proc, deadline)
            worker.verified(answer, request, answer["evidenceSha256"], worker_scope_sha256=reviewed["scopeSha256"])
    return _recover(host, job, peer, answer)


def _recover(host, job, peer, answer=None):
    """Only ask for status. A missing measurement never authorizes another run."""
    saved = runner.status(host.root, job.ticket)
    scope, request = saved["scope"], saved["request"]
    target = scope["offload"]
    route = _route(peer)
    _require(target["route"] == route and target["workerSha256"] == peer.worker_sha256
             and target["controllerSha256"] == offload._controller(), "changed_peer")
    if "receipt" in saved:
        return saved
    _require(runner._exists(host.db, "whitewh_links"), "no_worker_plan")
    row = host.db.execute("SELECT plan,platform FROM whitewh_links WHERE request=? AND approved=?",
                          (request, saved["scopeSha256"])).fetchone()
    _require(row is not None and all(runner._hex(x) for x in row), "no_worker_plan")
    _admit(host, job, saved, peer, runner._inputs(job, host.root, remote=True))
    with _channel(peer, scope) as (proc, deadline):
        end = min(deadline, time.monotonic() + 30)
        _write(proc, canonical(dict(op="status", request=request)) + b"\n", end)
        proof = _read(proc, end)
    _require(proof.get("status") == "measured" and proof["receipt"]["platformSha256"] == row[1]
             and (answer is None or canonical(answer) == canonical(proof)), "inspect_original_ticket")
    return offload._settle(host, job, proof, row[0], proof["evidenceSha256"], route=route)


def _checked(action, *args):
    try:
        return action(*args)
    except (OSError, sqlite3.Error, KeyError, ValueError, TypeError, RuntimeError, RecursionError, OverflowError):
        raise runner.ReviewError("inspect_original_ticket") from None


def send(host, job, peer, until, folder, expected):
    return _checked(_send, host, job, peer, until, folder, expected)


def recover(host, job, peer):
    return _checked(_recover, host, job, peer)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    sub = parser.add_subparsers(dest="action", required=True)
    for action in ("plan", "send", "recover"):
        cmd = sub.add_parser(action, allow_abbrev=False)
        for arg in ("operator", "recipe", "repo"):
            cmd.add_argument("--" + arg, required=True, type=Path)
        for arg in ("head", "ticket", "alias", "worker"):
            cmd.add_argument("--" + arg, required=True)
        cmd.add_argument("--profile", type=Path)
        cmd.add_argument("--slots", type=int, default=1)
        cmd.add_argument("--wait", type=int, default=0)
        if action != "recover":
            cmd.add_argument("--until", type=int, required=True)
            cmd.add_argument("--folder", type=Path, required=True)
        if action == "send":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args()
    try:
        _require(args.operator.resolve(strict=True) == args.operator, "invalid_operator")
        job = runner.Job(args.ticket, args.repo, args.head, args.recipe, full=True)
        peer = Peer(args.alias, args.worker, args.slots, args.wait, args.profile)
        with closing(source.session_host.Host(args.operator, cli="/usr/bin/false")) as host:
            if args.action == "recover":
                result = recover(host, job, peer)
            elif args.action == "send":
                result = send(host, job, peer, args.until, args.folder, args.scope)
            else:
                result = plan(host, job, peer, args.until, args.folder)
        print(json.dumps(result, sort_keys=True))
        if args.action != "plan" and (result["status"] != "applied" or result["receipt"]["verdict"] != "pass"):
            return 1
        return 0
    except (runner.ReviewError, OSError, sqlite3.Error, KeyError, ValueError, TypeError, RuntimeError,
            RecursionError, OverflowError):
        print('{"error":"inspect_original_ticket"}', file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
