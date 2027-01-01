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
    platform: str = "linux"


@dataclass(frozen=True)
class Pool:
    platform: str
    peers: tuple


def load_pool(path, platform):
    """Local, explicitly enrolled SSH aliases only. Never discover hosts or read repository config."""
    _require(path.is_absolute() and path.resolve(strict=True) == path
             and not any((parent / ".git").exists() for parent in path.parents), "private_worker_list")
    config = worker._document(path, 32768)
    _require(type(config) is dict and set(config) == {"version", "workers"}
             and type(config["version"]) is int and config["version"] == 1
             and type(config["workers"]) is list and 1 <= len(config["workers"]) <= 8, "invalid_worker_list")
    peers = []
    for row in config["workers"]:
        _require(type(row) is dict and set(row) - {"profile", "slots", "wait"}
                 == {"alias", "workerSha256", "platform"}
                 and ("profile" not in row or type(row["profile"]) is str), "invalid_worker_list")
        peers.append(Peer(row["alias"], row["workerSha256"], row.get("slots", 1), row.get("wait", 0),
                          Path(row["profile"]) if "profile" in row else None, row["platform"]))
    pool = Pool(platform, tuple(peers))
    _candidates(pool)
    return pool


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
             and type(peer.wait) is int and 0 <= peer.wait <= 300
             and peer.platform in ("linux", "macos"), "invalid_peer")
    profile = None
    if peer.profile is not None:
        path = peer.profile
        _require(path.is_absolute() and path.resolve(strict=True) == path and
                 not any((parent / ".git").exists() for parent in path.parents), "private_profile")
        profile = _digest([str(path), source._sha(source._read(path, 32768, worker._file(path, 32768)))])
    return dict(version=2, alias=peer.alias, slots=peer.slots, wait=peer.wait, platform=peer.platform,
                profileSha256=profile, linkSha256=source._sha(Path(__file__).read_bytes()),
                runtimeSha256=worker._runtime())


def _candidates(pool):
    _require(pool.platform in ("linux", "macos") and type(pool.peers) is tuple
             and 1 <= len(pool.peers) <= 8, "invalid_worker_list")
    rows = [dict(workerSha256=p.worker_sha256, route=_route(p)) for p in pool.peers]
    _require(len({p.alias.casefold() for p in pool.peers}) == len({p.worker_sha256 for p in pool.peers})
             == len(rows), "duplicate_worker")
    return rows


def plan(host, job, peer, until, folder):
    """Review locally. No connection, reservation or disclosure."""
    if isinstance(peer, Pool):
        choices = _candidates(peer)
        proposal = offload.plan(host, job, peer.peers[0].worker_sha256, until, folder, platform=peer.platform)[0]
        target = proposal["scope"]["offload"]
        del target["workerSha256"]
        target["candidates"] = choices
        proposal["scopeSha256"] = _digest(proposal["scope"])
        return proposal
    return offload.plan(host, job, peer.worker_sha256, until, folder, route=_route(peer), platform=peer.platform)[0]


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
             and target["workerSha256"] == peer.worker_sha256 and target["platform"] == peer.platform,
             "changed_peer")
    try:
        with subprocess.Popen(_argv(peer), bufsize=0, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as proc:
            try:
                hello = _read(proc, min(deadline, time.monotonic() + 30))
                capacity, available = hello.get("capacity"), hello.get("available")
                expected = dict(version=2, workerSha256=peer.worker_sha256, recipeSha256=scope["recipeSha256"],
                                slots=peer.slots, wait=peer.wait, platform=peer.platform,
                                runtimeSha256=target["route"]["runtimeSha256"],
                                platformSha256=hello.get("platformSha256"), capacity=capacity, available=available)
                _require(canonical(hello) == canonical(expected) and runner._hex(hello["platformSha256"])
                         and type(capacity) is int and peer.slots <= capacity <= 32
                         and type(available) is int and 0 <= available <= capacity, "wrong_worker")
                yield proc, deadline, hello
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


def _verify_plan(review, scope, request, size, hello):
    remote = review["scope"]
    target = scope["offload"]
    route = target["route"]
    pool = remote["resource"]
    _require(set(review) == {"scope", "scopeSha256"} and review["scopeSha256"] == _digest(remote)
             and set(remote) == {"request", "workerSha256", "inputsSha256", "runtimeSha256", "platformSha256",
                                 "resource", "steps", "source", "platform"}
             and canonical(remote["request"]) == canonical(request)
             and remote["workerSha256"] == target["workerSha256"]
             and remote["runtimeSha256"] == route["runtimeSha256"]
             and remote["platform"] == target["platform"] and remote["platformSha256"] == hello["platformSha256"]
             and runner._hex(remote["inputsSha256"]) and runner._hex(remote["platformSha256"])
             and canonical(remote["steps"]) == canonical(scope["steps"])
             and type(pool["capacity"]) is int and pool["capacity"] == hello["capacity"]
             and runner._hex(pool["identity"])
             and canonical(pool) == canonical(dict(capacity=pool["capacity"], identity=pool["identity"],
                                                   count=route["slots"], wait=route["wait"]))
             and canonical(remote["source"]) == canonical(dict(files=scope["source"]["files"],
                       sourceBytes=scope["source"]["sourceBytes"], archiveBytes=size)), "wrong_worker_plan")


def _admit(host, job, saved, peer, inputs, review=None):
    """Linearize authority on the controller. No SSH I/O while locked."""
    fresh, (_, _, steps, _) = inputs
    # The worker waits 60 seconds for the initial frame and 300 for approval.
    with host._lock(seconds=40 if review is None else source.SETTLE_SECONDS), host.db as db:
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


def _choose(peer, proposal):
    """Only greetings can be tried elsewhere. No request exists and no source can be sent here."""
    scope = proposal["scope"]
    if not isinstance(peer, Pool):
        with _channel(peer, scope) as (_, _, hello):
            return peer, scope, hello
    target = scope["offload"].copy()
    candidates = target.pop("candidates")
    choice, score, reason = None, -1, "no_compatible_worker"
    for candidate, approved in zip(peer.peers, candidates):
        if candidate.platform != target["platform"]:
            continue
        if reason == "no_compatible_worker":
            reason = "workers_unavailable"
        selected = dict(scope, offload=dict(target, **approved, selectionSha256=proposal["scopeSha256"]))
        try:
            with _channel(candidate, selected) as (_, _, hello):
                spare = hello["available"] - candidate.slots
        except runner.ReviewError:
            continue
        if spare < 0:
            reason = "workers_busy"
        elif spare > score:
            score, choice = spare, (candidate, selected, hello)
    _require(choice is not None, reason)
    return choice


def _send(host, job, peer, until, folder, expected):
    proposed = plan(host, job, peer, until, folder)
    _require(proposed["scopeSha256"] == expected, "different_proposal")
    peer, scope, greeting = _choose(peer, proposed)
    # Exactly one selected proposal enters the existing ticket exclusion
    # transaction. No recovery, capacity change or timeout can reselect.
    expected = _digest(scope)
    request = offload.issue(host, job, peer.worker_sha256, until, folder, expected, route=_route(peer),
                            platform=peer.platform, selection=scope["offload"].get("selectionSha256"))
    saved = runner.status(host.root, job.ticket)
    _require(saved["scopeSha256"] == expected and saved["request"] == request["request"], "wrong_request")
    with tempfile.TemporaryFile(dir="/tmp") as archive:
        size = _freeze(folder, scope, archive)
        inputs = runner._inputs(job, host.root, remote=True)
        with _channel(peer, scope) as (proc, deadline, hello):
            _require(hello["platformSha256"] == greeting["platformSha256"]
                     and hello["capacity"] == greeting["capacity"], "changed_worker")
            _admit(host, job, saved, peer, inputs)
            end = min(deadline, time.monotonic() + 600)
            _write(proc, canonical(dict(op="plan", request=request, bytes=size)) + b"\n", end)
            while chunk := archive.read(1 << 18):
                _write(proc, chunk, end)
            reviewed = _read(proc, min(deadline, time.monotonic() + 300))
            _verify_plan(reviewed, scope, request, size, hello)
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
    if isinstance(peer, Pool):
        original = {k: v for k, v in target.items() if k not in ("selectionSha256", "workerSha256", "route")}
        original["candidates"] = _candidates(peer)
        _require(peer.platform == target["platform"]
                 and _digest(dict(scope, offload=original)) == target.get("selectionSha256"), "changed_peer")
        matches = [p for p in peer.peers if p.worker_sha256 == target["workerSha256"]]
        _require(len(matches) == 1, "changed_peer")
        peer = matches[0]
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
    with _channel(peer, scope) as (proc, deadline, hello):
        _require(hello["platformSha256"] == row[1], "changed_worker")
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
        for arg in ("head", "ticket"):
            cmd.add_argument("--" + arg, required=True)
        destination = cmd.add_mutually_exclusive_group(required=True)
        destination.add_argument("--alias")
        destination.add_argument("--workers", type=Path)
        cmd.add_argument("--worker")
        cmd.add_argument("--platform", choices=("linux", "macos"))
        cmd.add_argument("--profile", type=Path)
        cmd.add_argument("--slots", type=int)
        cmd.add_argument("--wait", type=int)
        if action != "recover":
            cmd.add_argument("--until", type=int, required=True)
            cmd.add_argument("--folder", type=Path, required=True)
        if action == "send":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args()
    try:
        _require(args.operator.resolve(strict=True) == args.operator, "invalid_operator")
        job = runner.Job(args.ticket, args.repo, args.head, args.recipe, full=True)
        if args.workers is not None:
            if not args.platform or any(v is not None for v in (args.worker, args.profile, args.slots, args.wait)):
                parser.error("--workers requires --platform and uses the worker list for all connection options")
            peer = load_pool(args.workers, args.platform)
        else:
            if not args.worker:
                parser.error("--alias requires --worker")
            peer = Peer(args.alias, args.worker, 1 if args.slots is None else args.slots,
                        0 if args.wait is None else args.wait, args.profile, args.platform or "linux")
        with closing(source.ToolHost(args.operator, cli="/usr/bin/false")) as host:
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
            RecursionError, OverflowError) as error:
        if isinstance(error, runner.ReviewError) and str(error) in (
                "no_compatible_worker", "workers_unavailable", "workers_busy"):
            print(json.dumps(dict(status="waiting", reason=str(error))))
            return 1
        print('{"error":"inspect_original_ticket"}', file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
