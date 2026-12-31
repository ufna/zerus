"""Let a live Teams lead consult a reviewed policy for one native placement."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import uuid

if __name__ == "__main__" and sys.flags.isolated:
    here = Path(__file__).resolve().parent
    sys.path[:0] = [str(here), str(here.parents[1])]

from bridge import encode, locked, read, record, require
import lead_offer
import lead_selector


def _cli(*args, request=None):
    binary = os.environ.get("HGS_EXECUTABLE") or "hgs"
    p = subprocess.run([binary, *args, "--json"], input=encode(request) if request else b"",
                       capture_output=True, timeout=15)
    require(len(p.stdout) <= 4 * 1024 * 1024, "Oversized native reply")
    value = json.loads(p.stdout)
    require(type(value) is dict, "Invalid native reply")
    if p.returncode:
        require(p.returncode == 1 and request and value.get("ok") is False
                and value["error"]["code"] == "stale_revision", "No confirmed reply from the local CLI")
    return value


class OfferChanged(ValueError):
    """An intervening native update requires a new read."""


def _snapshot(team, *, batch=False):
    def status():
        return _cli("team", "status", "--team", team, "--bundle")

    start = status()
    queue = _cli("team", "queue", "--team", team, "--limit", "33")
    current = lead_offer.offer(status(), queue, batch=batch)
    if current["team"] != team or current != lead_offer.offer(start, queue, batch=batch):
        raise OfferChanged("The native offer changed while reading")
    return current


def _route(draft):
    scope, pos = draft["offer"], draft["positions"]
    node, member = pos["node"], pos["member"]
    require(type(node) is int and 1 <= node <= len(scope["nodes"])
            and type(member) is int and 1 <= member <= len(scope["members"]), "Invalid selection")
    return dict(team=scope["team"], expected_revision=scope["revision"], request_id=draft["request"],
                node=scope["nodes"][node - 1]["id"], assignee=scope["members"][member - 1]["id"],
                role=scope["role"], pipeline=scope["pipeline"], deps=[], writes=[])


def prepare(root, team, policy, sha256):
    """No mutation. A directory is single-use, including after a lost reply."""
    scope = _snapshot(team)
    positions = lead_selector.positions(len(scope["nodes"]), len(scope["members"]), policy, sha256)
    draft = dict(offer=scope, positions=positions, policy=sha256, request=str(uuid.uuid4()))
    route = _route(draft)
    root.mkdir(mode=0o700)
    record(root / "draft", draft)
    parent = os.open(root.parent, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)
    return dict(state="prepared", route=route)


def _submit(route, actor, check):
    args = ["team", "route", "--session-only"]
    if check:
        args.append("--check")
    reply = _cli(*args, request=route)
    if reply.get("ok") is False and reply["error"]["code"] == "stale_revision":
        return dict(state="stale", route=route)
    require(reply["ok"] is True and reply["team"] == route["team"]
            and reply["actor"] == actor and type(reply["revision"]) is int
            and reply["revision"] == route["expected_revision"] + 1,
            "Unconfirmed route")
    return dict(state="routed", route=route, revision=reply["revision"])


def operate(root, action):
    with locked(root) as draft:
        route = _route(draft)
        if (root / "outcome").exists():
            return read(root / "outcome")
        if (root / "issued").exists():
            # No reissue, even if a previous process died before starting hgs.
            # Only the native receipt proves the entire saved assignment.
            require(encode(read(root / "issued")) == encode(route), "Changed request")
            result = _submit(route, draft["offer"]["actor"], check=True)
        elif action == "check":
            return dict(state="prepared", route=route)
        elif action == "cancel":
            result = dict(state="cancelled", route=route)
        else:
            require(action == "apply", "Unknown operation")
            if _snapshot(route["team"]) != draft["offer"]:
                result = dict(state="stale", route=route)
            else:
                record(root / "issued", route)
                result = _submit(route, draft["offer"]["actor"], check=False)
        record(root / "outcome", result)
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_subparsers(dest="action", required=True)
    for action in ("apply", "check", "cancel"):
        mode.add_parser(action).add_argument("directory", type=Path)
    form = mode.add_parser("prepare")
    form.add_argument("directory", type=Path)
    form.add_argument("--team", required=True)
    form.add_argument("--policy", type=Path, required=True)
    form.add_argument("--sha256", required=True)
    args = parser.parse_args()
    root = args.directory
    try:
        if args.action == "prepare":
            result = prepare(root, args.team, args.policy, args.sha256)
        else:
            result = operate(root, args.action)
    except (OSError, KeyError, ValueError, TypeError, RuntimeError, subprocess.TimeoutExpired,
            EOFError, lead_selector.channel.ProtocolError) as error:
        print(str(error), file=sys.stderr)
        result = dict(state="unknown" if (root / "issued").exists() else "unavailable")
    print(json.dumps(result, sort_keys=True))
    return 0 if result["state"] in ("prepared", "routed", "cancelled") else 1


if __name__ == "__main__":
    sys.exit(main())
