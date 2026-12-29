"""Reproducible provider exercise. Effects are test markers, never agent input."""

import argparse
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
import py_compile
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / "scripts" / "extensions" / "provider_lab"
sys.path.insert(0, str(KIT))

import lab
import lifecycle
from peer_trial import Peers
from trial import digest, host_hashes, require
from views import Views


def build(root, request_id):
    """Fixed test runner. The provider supplies no command, source or path."""
    source = root / "sample.py"
    source.write_bytes(b"print(sum(range(1, 31)))\n")
    artifact = root / "sample.pyc"
    py_compile.compile(str(source), cfile=str(artifact), dfile="sample.py", doraise=True,
                       invalidation_mode=py_compile.PycInvalidationMode.CHECKED_HASH)
    pin = digest(artifact)
    answer = subprocess.check_output([sys.executable, "-ISB", str(artifact)], timeout=5)
    require(answer.strip() == b"465" and digest(artifact) == pin, "artifact mismatch")
    return {"request": request_id, "input": digest(source), "artifact": pin, "verified": True}


def run(root, ssh, isolate, *, worktree=False):
    frozen = host_hashes()
    package, other = "demo.relay", "sea.tide"
    program = Path(__file__).with_name("relay.py")
    tide = KIT / "tide.py"
    page = {"provider": package, "surface": "page", "selection": None}
    tab = {"provider": other, "surface": "tab", "selection": lab.opaque()}
    targets = (("west", "a"), ("east", "b"))
    trace = []
    results = {"host": frozen, "transport": "ssh" if ssh else "loopback",
               "code": {package: digest(program), other: digest(tide)},
               "isolate": isolate, "trace": trace}
    with ExitStack() as stack:
        def reopen():
            db = lab.Lab(root / "model.db")
            stack.callback(db.close)
            manager = lifecycle.Lifecycle(db, root / "private", isolate=isolate)
            return db, manager, Views(manager, "demo", (package, other))

        host, sdk, ui = reopen()
        for name, path in [(package, program), (other, tide)]:
            grant = lab.Review(name, digest(path), "demo", targets, tuple(lab.VERSIONS), 4, 150)
            sdk.install(grant, path)
        token = sdk.current(package, "demo")
        scope = sdk.scope(token)
        relay = host.connect(scope)
        peers = stack.enter_context(Peers(ssh))
        owners = relay({"op": "targets"})["targets"]

        def display(route):
            return ui.request(dict(route, op="view"))

        def action(route, ticket, name, **kwargs):
            return ui.request(dict(route, op="command", id=name, token=ticket["token"], **kwargs))["status"]

        pinned = display(page)
        stale = display(tab)
        tab["selection"] = lab.opaque()
        fresh = display(tab)
        require(action(tab, stale, "next") == "stale", "changed selection")
        require(action(tab, fresh, "next") == "applied", "second provider")
        require(action(page, pinned, "edit", value="04 01") == "applied", "plan edit")
        require(action(page, pinned, "edit", value="04 01") == "stale", "reused action")
        first = display(page)
        require("after 01" in first["view"]["rows"][5]["value"], "edit not visible")
        for index in (2, 3):
            require(action(page, first, "next") == "applied", "pagination")
            first = display(page)
            require(first["view"]["rows"][1]["label"] == f"Page {index} of 3", "wrong page")

        requests, roles = set(), set()
        returned = replaced = migrated = parked = False
        for _ in range(250):
            effects = []
            state = sdk.step(token, effects)
            if state["status"] == "complete":
                require(state["done"] == 30, "early completion")
                break
            if not effects:
                continue
            request, = effects
            rid = request["id"]
            require(rid not in requests, "duplicate submission")
            requests.add(rid)
            receipt = relay({"op": "receipt", "request": request})
            require(receipt["status"] == "confirmed", "missing receipt")
            session = request.get("session", receipt.get("session"))
            row = host.row("SELECT target FROM sessions WHERE handle=? AND gen=?", session, scope)
            i = owners.index(row["target"])
            payload = json.dumps(request, sort_keys=True).encode()
            require(peers.submit(i, rid, payload) == "confirmed", "owner did not confirm")
            require(peers.receipt(i, rid, payload) == "confirmed", "missing owner marker")
            event = {"id": rid, "op": request["op"], "owner": i,
                     "digest": sha256(payload).hexdigest(), "marker": "confirmed",
                     "cursor": host.active(scope)["cursor"], "activation": 3 if migrated else 1}
            trace.append(event)
            if request["op"] == "start":
                continue

            fields = dict(part.split("=") for part in request["text"].split()[1:])
            roles.add(fields["role"])
            event.update(fields)
            phase = fields["phase"]
            if not migrated:
                token = sdk.upgrade(token, program, digest(program), 2)
                require(action(page, first, "previous") == "stale", "stale activation")
                host.close()
                host, sdk, ui = reopen()
                relay = host.connect(scope)
                require(sdk.scope(token) == scope and
                        relay({"op": "receipt", "request": request}) == receipt, "lost active receipt")
                token = sdk.rollback(token)
                require(sdk.scope(token) == scope and
                        relay({"op": "receipt", "request": request}) == receipt, "rollback lost receipt")
                migrated = True
                results["migration"] = {"pending": rid, "schema": [1, 2, 1], "reopened": True}
            if phase == "implement" and not replaced:
                require(host.exit(scope, session), "exit not recorded")
                require(not host.result(scope, session, rid, 1), "late result accepted")
                event["cancelled"] = True
                replaced = True
                continue
            if phase == "build":
                unexpected = []
                step = sdk.step(token, unexpected)
                require(not unexpected and step.get("waiting") == "build", "progress before build")
                if worktree:
                    from worktree_trial import build as worktree_build
                    results["build"] = worktree_build(root, rid, build)
                else:
                    results["build"] = build(root, rid)
                parked = True
            code = 1
            if phase == "review" and not returned:
                code, returned = 2, True
            require(host.result(scope, session, rid, code), "result rejected")
            event["result"] = code
        else:
            raise RuntimeError("no completion")
        require(returned and replaced and migrated and parked, "incomplete exercise")
        require(roles == {"lead", "worker-a", "worker-b", "reviewer"}, "roles missing")
        require(len(requests) == 70 and sum(item["op"] == "start" for item in trace) == 5,
                "unexpected delivery count")
        require(display(page)["view"]["rows"][0]["value"] == "30/30 complete", "stale view")
        counts = [peers.count(i) for i in range(2)]
        require(all(counts) and sum(counts) == len(requests), "physical delivery mismatch")
        require(not peers.revoke() and peers.submit(0, "late", b"no") == "refused", "fence failed")
        require(sdk.disable(token) == "revoked" and sdk.remove(token) == "removed", "remove failed")
        require(ui.request({"op": "list"}) == {"providers": [other]}, "incorrect roster")
        require(display(tab)["view"]["rows"][0]["value"] == "East", "neighbor changed")
        require(frozen == host_hashes(), "host changed")
        results.update(completed=state["done"], markers=counts, roles=sorted(roles),
                       hostUnchanged=True, postRevoke="refused", survivor=other)
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ssh", help="trusted SSH alias for second marker owner")
    parser.add_argument("--trusted-portable", action="store_true", help="no Linux isolation")
    parser.add_argument("--worktree", action="store_true",
                        help="also test the trusted build runner in a disposable Git repository")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        print(json.dumps(run(Path(scratch), options.ssh, not options.trusted_portable,
                             worktree=options.worktree), indent=2))
