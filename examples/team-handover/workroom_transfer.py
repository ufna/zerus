"""Transfer a paused, eligible native queue to a private Workroom installation."""

import argparse
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import time

# Use the trusted checkout. Never put the operator's data or guest state on sys.path.
if __name__ == "__main__":
    sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[2])]

from bridge import digest, encode, read, record, require
import workroom_bridge
import workroom_plan
import workroom_source


class Owner:
    """All native decisions still pass the ordinary local CLI's caller checks."""

    def __init__(self, cli, team, history):
        self.cli, self.team, self.history = cli, team, history

    def read(self):
        return workroom_source.capture(self.cli, self.team, history=self.history)

    def hold(self):
        return workroom_source.current_hold(self.cli, self.team)

    def reclaimed(self, request_id):
        return workroom_source.reclaimed(self.cli, self.team, request_id)

    def _write(self, command, request):
        require(request["team"] == self.team, "Wrong team.")
        # Both operations have fixed, small replies. Never construct a fresh
        # request after a timeout, lost response or durable refusal.
        unknown = f"{command} outcome unknown. Resume with the original directory and owner."
        try:
            proc = subprocess.run([self.cli, "team", command, "--json"], input=encode(request),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
            reply = json.loads(proc.stdout or proc.stderr, object_pairs_hook=workroom_source._object)
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            raise ValueError(unknown) from error
        require(type(reply) is dict, unknown)
        if proc.returncode == 1 and reply.get("ok") is False and type(reply.get("error")) is dict:
            code = reply["error"].get("code")
            if isinstance(code, str) and code.isidentifier() and code not in ("unknown", "storage_failed"):
                raise ValueError(f"{command} refused ({code}). Keep the original directory.")
        require(not proc.returncode and reply.get("ok") is True and reply.get("team") == self.team
                and type(reply.get("revision")) is int and reply["revision"] == request["expected_revision"] + 1,
                unknown)

    def park(self, request):
        self._write("park-queue", request)

    def reclaim(self, request):
        self._write("reclaim-queue", request)


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, default=shutil.which("hgs"))
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("archive", "prepare", "run", "resume", "discard", "status"):
        cmd = commands.add_parser(name)
        cmd.add_argument("directory", type=Path, help="private path on the trusted controller")
        if name in ("archive", "prepare"):
            cmd.add_argument("--team", required=True)
            selected = cmd.add_mutually_exclusive_group()
            selected.add_argument("--history", nargs="+", help="retired task UUIDs to preserve")
            selected.add_argument("--all-history", action="store_true", help="include all retained intake tasks (default)")
        if name == "prepare":
            cmd.add_argument("--nodes", nargs="+", type=int, required=True, help="node IDs in dependency order")
            cmd.add_argument("--targets", type=Path, required=True, help="three reviewed session slots in JSON")
            cmd.add_argument("--members", nargs=3, metavar=("WORKER_A", "WORKER_B", "REVIEWER"),
                             help="use existing roster sessions for checks that need no files or team operations")
            cmd.add_argument("--minutes", type=int, default=45, choices=range(1, 1441), metavar="1..1440")
        if name in ("run", "resume"):
            cmd.add_argument("--wait", type=int, default=60, choices=range(0, 3601), metavar="0..3600")
        if name == "run":
            cmd.add_argument("--approve", required=True, help="SHA-256 of the entire reviewed draft")
    return parser.parse_args()


def status(root):
    draft = read(root / "draft")
    if (root / "closed").exists():
        return workroom_bridge.closed_result(root, draft)
    for key in ("discard-return", "discarding", "return", "proof", "verify", "resume", "generation",
                "held", "parking", "approved", "draft"):
        if (root / key).exists():
            return dict(status=key, transfer=draft["park"]["request_id"],
                        tasks=len(draft["case"]["jobs"]), digest=digest(encode(draft)))
    raise ValueError("Missing transfer.")


def main(args):
    root, cli = args.directory.absolute(), args.hgs
    require(root.resolve() == root, "Use a private path without symlinks.")
    if args.action == "status":
        return status(root)
    require(cli and cli.is_absolute(), "Use the absolute path of a trusted CLI.")
    if args.action in ("archive", "prepare"):
        history = args.history
        source = Owner(cli, args.team, history).read()
        if args.action == "archive":
            root.mkdir(mode=0o700)
            record(root / "archive", source)
            s = source["snapshot"]
            return dict(status="archived-copy", sha256=digest(encode(source)),
                        tasks=len(s["tasks"]), events=len(s["journal"]), members=len(s["roster"]))
        approval = workroom_plan.prepare(root, source, args.nodes, read(args.targets),
                                         expires=int(time.time()) + 60 * args.minutes, history=history,
                                         members=args.members)
        draft = read(root / "draft")
        reply = dict(status="prepared", digest=approval, review=draft["review"],
                     transfer=draft["park"]["request_id"], jobs=draft["case"]["jobs"])
        if "members" in draft:
            reply["members"] = draft["members"]
        return reply
    draft = read(root / "draft")
    owner = Owner(cli, draft["park"]["team"], draft["history"])
    deadline = time.monotonic() + getattr(args, "wait", 0)
    while True:
        response = workroom_bridge.step(root, cli, owner, approval=getattr(args, "approve", None),
                                        discard=args.action == "discard")
        if response["status"] != "working" or time.monotonic() >= deadline:
            return response
        time.sleep(1)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        result = main(arguments())
        print(encode(result).decode())
    except (ValueError, KeyError, TypeError, OSError, RuntimeError, EOFError,
            subprocess.SubprocessError, sqlite3.Error) as error:
        print(json.dumps(dict(status="stopped", reason=str(error) if isinstance(error, ValueError)
                              else type(error).__name__)), file=sys.stderr)
        sys.exit(1)
