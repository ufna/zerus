"""Place a finite list of ordinary tasks from the current lead's foreground shell."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

if __name__ == "__main__" and sys.flags.isolated:
    here = Path(__file__).resolve().parent
    sys.path[:0] = [str(here), str(here.parents[1])]

from bridge import encode, locked, read, record, require
import lead_route as native
import lead_selector
from proof import _hex, _uuid


ERRORS = (OSError, KeyError, ValueError, TypeError, RuntimeError, subprocess.TimeoutExpired,
          EOFError, lead_selector.channel.ProtocolError)
MAX_ISSUES = 64  # Includes confirmed stale races. At most 32 placements.


def _origin():
    caller = native._cli("self")
    require(caller["identity_source"] == "process" and caller["person_request"] is None
            and caller["run_id"] and caller["conversation_id"], "Run from a lead session turn")
    return {key: caller[key] for key in ("machine_id", "run_id", "conversation_id")}


def _binding(scope):
    return {key: scope[key] for key in ("team", "project", "actor", "lead", "role", "pipeline", "roster")}


def _todo(scope, task):
    result = native._cli("task", "get", task, "--project", scope["project"],
                         "--history-limit", "1", "--attachments", "metadata")
    row = result["task"]
    require(result["project"]["id"] == row["project"] == scope["project"] and row["uuid"] == task
            and row["stage"] == "todo" and row["writable"] is True and row["cancelled_at"] is None
            and row["team"] == dict(team=scope["team"], home=scope["lead"]["machine"]),
            "The original To do task is no longer available")


def start(root, team, tasks):
    require(_uuid(team) and 1 <= len(tasks) <= 32 and all(map(_uuid, tasks))
            and len(set(tasks)) == len(tasks), "Supply distinct task UUIDs")
    caller = _origin()
    scope = native._snapshot(team, batch=True)
    chosen = [node for node in scope["nodes"] if node["task"]["uuid"] in tasks]
    require(len(chosen) == len(tasks) and scope["lead"]["machine"] == caller["machine_id"],
            "A requested task is outside this lead's offer")
    for task in tasks:
        _todo(scope, task)
    root.mkdir(mode=0o700)
    record(root / "draft", dict(origin=caller, binding=_binding(scope), tasks=chosen))
    parent = os.open(root.parent, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)


def _choice(draft, pending, policy, sha256):
    """Consult the guest on positions only. Revalidate the exact source before issue."""
    binding = draft["binding"]
    scope = native._snapshot(binding["team"], batch=True)
    require(_binding(scope) == binding, "The original roster or routing configuration changed")
    nodes = [node for node in scope["nodes"] if node in pending]
    require(len(nodes) == len(pending), "An unplaced task changed or left the queue")
    if not scope["members"]:
        return None
    pos = lead_selector.positions(len(nodes), len(scope["members"]), policy, sha256)
    request = native._route(dict(offer=dict(scope, nodes=nodes), positions=pos, request=str(uuid.uuid4())))
    _todo(scope, nodes[pos["node"] - 1]["task"]["uuid"])
    require(_origin() == draft["origin"], "Lead turn identity changed")
    if native._snapshot(binding["team"], batch=True) != scope:
        raise native.OfferChanged("The offer changed during selection")
    return dict(route=request, policy=sha256)


def operate(root, action, policy=None, sha256=None, limit=32, wait=0):
    require(action in ("run", "resume", "check", "release") and 1 <= limit <= 32
            and 0 <= wait <= 60, "Invalid batch operation")
    if action in ("run", "resume"):
        require(_hex(sha256) and policy.is_absolute(), "Supply the approved selector and digest")
    with locked(root) as draft:
        pending = draft["tasks"].copy()
        history = []
        deadline = time.monotonic() + wait
        placed = 0
        races = 0

        def result(state):
            return dict(state=state, routed=history, remaining=[row["id"] for row in pending])

        for index in range(MAX_ISSUES + 1):
            intent, outcome = root / f"issued-{index}", root / f"outcome-{index}"
            existing = intent.exists()
            if existing:
                decision = read(intent)
            else:
                require(not outcome.exists(), "Missing original request")
                if (root / "released").exists():
                    return result("released")
                if action == "release":
                    record(root / "released", index)
                    return result("released")
                if not pending:
                    return result("placed")
                if action == "check" or placed == limit or index == MAX_ISSUES:
                    return result("paused")
                while True:
                    try:
                        decision = _choice(draft, pending, policy, sha256)
                    except native.OfferChanged:
                        races += 1
                        if races >= 4:
                            return result("paused")
                        continue
                    if decision:
                        break
                    if time.monotonic() >= deadline:
                        return result("waiting")
                    time.sleep(1)
            request = decision["route"]
            node, = [row for row in pending if row["id"] == request["node"]]
            if outcome.exists():
                reply = read(outcome)
            else:
                # Once the intent is durable, even a crash before CLI startup
                # permits only a read of this exact request. Never resubmit it.
                try:
                    if not existing:
                        record(intent, decision)
                    reply = native._submit(request, draft["binding"]["actor"], check=existing)
                    record(outcome, reply)
                except ERRORS:
                    return dict(result("unknown"), unresolved=request["request_id"])
            require(encode(reply["route"]) == encode(request) and reply["state"] in ("stale", "routed"),
                    "Inconsistent native outcome")
            if reply["state"] == "routed":
                pending.remove(node)
                history.append(dict(node=node["id"], assignee=request["assignee"], policy=decision["policy"],
                                    request=request["request_id"], revision=reply["revision"]))
                placed += int(not existing)
                races = 0
            elif not existing:
                races += 1
                if races >= 4:
                    return result("paused")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_subparsers(dest="action", required=True)
    for name in ("run", "resume", "check", "release"):
        form = mode.add_parser(name)
        form.add_argument("directory", type=Path)
        if name == "run":
            form.add_argument("--team", required=True)
            form.add_argument("--task", action="append", required=True)
        if name in ("run", "resume"):
            form.add_argument("--policy", type=Path, required=True)
            form.add_argument("--sha256", required=True)
            form.add_argument("--limit", type=int, default=32)
            form.add_argument("--wait", type=int, default=0)
    args = vars(parser.parse_args())
    root = args.pop("directory")
    try:
        if args["action"] == "run":
            start(root, args.pop("team"), args.pop("task"))
        result = operate(root, **args)
    except BlockingIOError:
        result = dict(state="busy")
    except ERRORS as error:
        print(str(error), file=sys.stderr)
        result = dict(state="unavailable")
    print(json.dumps(result, sort_keys=True))
    return 0 if result["state"] in ("placed", "waiting", "paused", "released") else 1


if __name__ == "__main__":
    sys.exit(main())
