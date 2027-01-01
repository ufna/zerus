"""Review and exchange one working file between local and SSH WhiteWh slots."""

from contextlib import closing, contextmanager, ExitStack
import json
from pathlib import Path
import re
import shlex
import sqlite3
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import sync_peer as peer
    from control import canonical, digest, encode, require
finally:
    sys.path.pop(0)


def _installation(host, source, destination):
    saved = control.operator(host)
    program, sha, expires = host.db.execute("SELECT program,digest,expires FROM installation").fetchone()
    require(digest(program) == sha and control.recognized(program), "wrong_program")
    targets = list(host.targets.values())

    def slot(number):
        require(type(number) is int and 1 <= number <= len(targets), "invalid_slot")
        target = targets[number - 1]
        require(len(target["slots"]) == 1, "invalid_slot")
        entry = target["slots"][0]
        require("expected_directory" in entry, "need_directory_pin")
        return dict(number=number, alias=target.get("alias"), machine=target["machine"],
                    folder=entry["folder"], directory=entry["expected_directory"])

    first, last = slot(source), slot(destination)
    require(bool(first["alias"]) != bool(last["alias"]) and first["machine"] != last["machine"],
            "need_local_and_ssh_slots")
    return dict(generation=host.generation, operator=str(host.root), approval=saved["binding"],
                program=sha, expires=expires, sender=first, recipient=last)


def _route(alias, script, store):
    require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,62}", alias)
            and all(0 < len(s) <= 1024 and s.isprintable() and Path(s).anchor == "/"
                    and str(Path(s)) == s and ".." not in Path(s).parts for s in (script, store))
            and Path(script).name == "sync_peer.py", "invalid_endpoint")
    return dict(alias=alias, script=script, store=store)


def _argv(route):
    # Only the trusted kit and offer location are remote arguments. Neither
    # working path, file content nor the session operator's private grant travels here.
    command = shlex.join(["/usr/bin/python3", "-IB", route["script"], "serve", "--store", route["store"]])
    return ["/usr/bin/ssh", "-T", "-a", "-x", "-oBatchMode=yes", "-oConnectTimeout=10",
            "-oStrictHostKeyChecking=yes", "-oUpdateHostKeys=no", "-oClearAllForwardings=yes",
            "-oControlPath=none", "--", route["alias"], command]


@contextmanager
def _channel(route):
    with peer.timeout(600), subprocess.Popen(_argv(route), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                             stderr=subprocess.DEVNULL) as process:
        try:
            yield process.stdout, process.stdin
            process.stdin.close()
            require(not process.stdout.read(1) and process.wait(timeout=10) == 0, "invalid_reply")
        finally:
            if process.poll() is None:
                process.kill()


def _validate_area(area, slot, head, path, operation):
    require(area["repo"] == slot["folder"] and area["head"] == head
            and encode(area["expected_directory"]) == encode(slot["directory"])
            and area["path"] == path and area["operation"] == operation
            and all(re.fullmatch("[a-f0-9]{64}", area[key]) for key in ("repository", "admin")),
            "wrong_working_folder")


def _scope(args, install, route, offer, local):
    upload = bool(install["recipient"]["alias"])
    remote = install["recipient"] if upload else install["sender"]
    require(type(offer["version"]) is int and offer["version"] == 1
            and offer["store"] == route["store"] and offer["runtime"] == peer.runtime()
            and offer["machine"] == remote["machine"] and offer["request"] == args.request
            and offer["generation"] == install["generation"] and type(offer["expires"]) is int
            and time.time() < offer["expires"] <= install["expires"], "wrong_offer")
    source, destination = (local, offer["area"]) if upload else (offer["area"], local)
    _validate_area(source, install["sender"], args.head, args.source, "read")
    _validate_area(destination, install["recipient"], args.head, args.destination, "create")
    require(type(source["bytes"]) is int and 0 <= source["bytes"] <= peer.LIMIT
            and re.fullmatch("[a-f0-9]{64}", source["sha256"])
            and re.fullmatch("[a-f0-9]{64}", source["identity"])
            and encode(offer["content"]) == encode(dict(sha256=source["sha256"], bytes=source["bytes"])),
            "wrong_content")
    return dict(format="whitewh.sync/1", controller=digest(Path(__file__).read_bytes()), installation=install,
                route=route, offer=offer, local=local)


def _admit(host, scope, *, reserve=False):
    """Fence admission with operator revocation. Never hold a lease during SSH or file I/O."""
    install = scope["installation"]
    with host._lock(seconds=1), host.db:
        host.db.execute("BEGIN IMMEDIATE")
        current = _installation(host, install["sender"]["number"], install["recipient"]["number"])
        require(current == install and time.time() < scope["offer"]["expires"], "inactive")
        if reserve:
            host.db.execute("""CREATE TABLE IF NOT EXISTS whitewh_sync(
                request TEXT PRIMARY KEY, proposal BLOB NOT NULL, approved TEXT NOT NULL, receipt BLOB)""")
            host.db.execute("INSERT INTO whitewh_sync VALUES(?,?,?,NULL)",
                            (scope["offer"]["request"], encode(scope), digest(encode(scope))))


def _settle(host, scope, proof):
    approved = digest(encode(scope))
    expected = peer.receipt(scope["offer"], approved)
    require(encode(proof) == encode(expected), "wrong_receipt")
    with host._lock(seconds=1), host.db:
        row = host.db.execute("""UPDATE whitewh_sync SET receipt=? WHERE request=? AND approved=?
                                 AND proposal=? AND (receipt IS NULL OR receipt=?)""",
                              (encode(proof), proof["request"], approved, encode(scope), encode(proof)))
        require(row.rowcount == 1, "unknown")
    return dict(status="created", receipt=proof)


def status(host, request, *, recover=False):
    row = None
    if host._has("whitewh_sync"):
        row = host.db.execute("SELECT proposal,approved,receipt FROM whitewh_sync WHERE request=?",
                              (request,)).fetchone()
    if row is None:
        return dict(status="missing", request=request)
    proposal, approved, record = row
    scope = json.loads(proposal)
    offer = scope["offer"]
    require(offer["request"] == request and digest(proposal) == approved and encode(scope) == proposal,
            "changed_request")
    if record is not None:
        require(record == encode(peer.receipt(offer, approved)), "wrong_receipt")
        return dict(status="created", receipt=json.loads(record))
    if not recover or offer["area"]["operation"] != "create":
        return dict(status="unknown", request=request, scopeSha256=approved)
    # A missing receipt never authorizes another transfer. Query only the original recipient.
    install, route = scope["installation"], scope["route"]
    with host._lock(seconds=1):
        require(_installation(host, install["sender"]["number"], install["recipient"]["number"]) == install
                and route == _route(install["recipient"]["alias"], route["script"], offer["store"])
                and digest(Path(__file__).read_bytes()) == scope["controller"], "changed_installation")
    with _channel(route) as (reader, writer):
        require(encode(peer.frame(reader)) == encode(offer), "changed_offer")
        peer.emit(writer, dict(op="status"))
        proof = peer.frame(reader)
    if proof == {"status": "unknown"}:
        return dict(status="unknown", request=request, scopeSha256=approved)
    return _settle(host, scope, proof)


def exchange(host, args):
    for path in (args.source, args.destination):
        peer.validate_path(path)
    with host._lock(seconds=1):
        install = _installation(host, args.from_slot, args.to_slot)
        require(status(host, args.request)["status"] == "missing", "already_reserved")
    first, last = install["sender"], install["recipient"]
    upload = bool(last["alias"])
    route = _route(last["alias"] or first["alias"], args.peer, args.store)
    repo = canonical((first if upload else last)["folder"])
    require(repo not in host.root.parents and host.root not in repo.parents and repo != host.root,
            "external_operator_required")
    with ExitStack() as stack:
        copy = stack.enter_context(tempfile.TemporaryFile(dir="/tmp")) if upload and args.action == "send" else None
        local = peer.inspect(repo, args.source if upload else args.destination, "read" if upload else "create", copy)
        with _channel(route) as (reader, writer):
            offer = peer.frame(reader)
            scope = _scope(args, install, route, offer, local)
            approved = digest(encode(scope))
            if args.action == "send":
                require(args.scope == approved, "different_proposal")
            peer.emit(writer, dict(op="stage" if args.action == "send" else "plan"))
            require(peer.frame(reader) == dict(ready=digest(encode(offer))), "wrong_offer")
            if args.action == "plan":
                return dict(scope=scope, scopeSha256=approved)

            proof = peer.receipt(offer, approved)
            if upload:
                peer.recheck_source(local)
            _admit(host, scope, reserve=True)
            peer.emit(writer, dict(op="send", **proof))
            if upload:
                peer.transmit(writer, copy, offer["content"])
                peer.recheck_source(local)
                _admit(host, scope)
                peer.emit(writer, dict(op="publish"))
            else:
                # The ExitStack publishes only after the sender, protocol and SSH exit are confirmed.
                stack.enter_context(peer.receive(reader, local, offer["content"]))
            require(encode(peer.frame(reader)) == encode(proof), "wrong_receipt")
        if not upload:
            _admit(host, scope)
    return _settle(host, scope, proof)


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "send", "status", "recover"):
        cmd = actions.add_parser(name, allow_abbrev=False)
        cmd.add_argument("--operator", required=True)
        cmd.add_argument("--request", required=True)
        if name in ("plan", "send"):
            for key in ("source", "destination", "peer", "store", "head"):
                cmd.add_argument("--" + key, required=True)
            for key in ("from-slot", "to-slot"):
                cmd.add_argument("--" + key, required=True, type=int)
        if name == "send":
            cmd.add_argument("--scope", required=True)
    return parser.parse_args(argv)


def main(argv=None):
    try:
        args = parse(argv)
        require(sys.platform == "linux" and re.fullmatch("[0-9a-f]{32}", args.request), "invalid_request")
        with closing(control.session_host.Host(canonical(args.operator), cli="/usr/bin/false")) as host:
            if args.action in ("status", "recover"):
                result = status(host, args.request, recover=args.action == "recover")
            else:
                result = exchange(host, args)
        print(encode(result).decode("ascii"))
        return 0 if result.get("status", "created") == "created" else 1
    except (control.Refused, peer.workspace.ReviewError) as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
    except (OSError, sqlite3.Error, subprocess.SubprocessError, ValueError, RuntimeError,
            TypeError, KeyError, EOFError, OverflowError):
        print('{"error":"inspect_original_request"}', file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
