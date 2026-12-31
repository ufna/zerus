#!/usr/bin/env python3
"""Build a deterministic, reviewable WhiteWh installation from a trusted local kit."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys

BASE = Path(__file__).resolve().with_name("whitewh.py")
MAX_SIZE = 524288
if __package__:
    from .import_fork import read_snapshot, validate
    from . import continuity
else:
    sys.path.insert(0, str(BASE.parent))
    from import_fork import read_snapshot, validate
    import continuity
    sys.path.pop(0)

MARKER = b"\nTRANSFER = None\n"


def check(ok, reason="Invalid installation configuration"):
    if not ok:
        raise ValueError(reason)


def validate_transfer(data):
    check(type(data) is dict)
    history = dict(data)
    seed = history.pop("cutover", None)
    validate(history)
    if "cutover" in data:
        check(type(seed) is dict and set(seed) == {"scope", "commands"})
        scope, groups = seed["scope"], seed["commands"]
        check(type(scope) is dict and set(scope) == {"format", "team", "before", "after", "counts",
                                                       "blockers", "rowsSha256", "destination", "commandsSha256", "sourceTasks"})
        check(scope["format"] == continuity.FORMAT and scope["blockers"] == []
              and scope["destination"] == "empty_standard_draft" and scope["team"] == history["team"]
              and re.fullmatch("[a-f0-9]{64}", scope["rowsSha256"]))
        for pin in (scope["before"], scope["after"]):
            check(type(pin) is dict and set(pin) == {"recordsSha256", "sha256", "status", "layout", "revision"}
                  and all(pin[key] == history[key] for key in ("status", "revision", "layout"))
                  and all(re.fullmatch("[a-f0-9]{64}", pin[key]) for key in ("sha256", "recordsSha256")))
        counts = scope["counts"]
        check(scope["after"]["sha256"] == history["source"]
              and scope["before"]["recordsSha256"] == scope["after"]["recordsSha256"]
              and type(counts) is dict and set(counts) <= {"draft", "manual", "settled"}
              and all(type(n) is int and n > 0 for n in counts.values())
              and sum(counts.values()) == len(history["tasks"])
              and type(groups) is list and 1 <= len(groups) <= 64
              and counts["draft"] == len(groups)
              and scope["commandsSha256"] == continuity.digest(groups))
        # Reconstruct each allowed action from portable history, even if a
        # hand-edited program has a fresh digest for its command list.
        ids = scope["sourceTasks"]
        check(type(ids) is list and len(ids) == len(groups) and history["status"] in ("paused", "stopped"))
        phases = {1: dict(title="", state="approved", barrier=False)}
        phases.update({item["n"]: item for item in history["phases"]})
        tasks = {item["id"]: item for item in history["tasks"]}
        remap, used, last = {}, set(), None
        for key, group in zip(ids, groups):
            check(type(key) is int and key not in remap)
            task = tasks[key]
            phase = task["phase"]
            item = phases[phase]
            name = item["title"] or f"Phase {phase}"
            check(item["state"] in ("draft", "approved") and continuity.plain(name, 48)
                  and task["status"] in ("pending", "draft") and not task["locked"]
                  and not task["pipeline"] and not task["attempts"] and not task["stages"]
                  and len(task["deps"]) <= 8 and all(dep["kind"] == "hard" for dep in task["deps"])
                  and not task["title"].startswith("[") and len(task["title"].encode()) <= 108)
            first = phase != last
            check(not first or phase not in used and len(used) < 8)
            used.add(phase)
            last = phase
            row = dict(first=first, targetPhase=len(used), phaseTitle=name, barrier=item["barrier"],
                       title=task["title"], needs=sorted(remap[d["task"]] for d in task["deps"]))
            check(group == continuity.commands(row) and continuity.plain(group[-1]["value"], 96))
            remap[key] = len(remap) + 1


def render(count, transfer=None):
    check(type(count) is int and 3 <= count <= 16)
    source = BASE.read_bytes()
    for before, after in ((b'"targets":"4"', f'"targets":"{count}"'.encode()),
                          (b"\nTARGET_COUNT = 4\n", f"\nTARGET_COUNT = {count}\n".encode())):
        check(source.count(before) == 1, "Unknown kit version")
        source = source.replace(before, after)
    if transfer is not None:
        check(source.count(MARKER) == 1, "Missing transfer support")
        # A JSON string literal is also an inert ASCII Python string. No template
        # expressions, coding cookies or source fragments are accepted.
        inner = json.dumps(transfer, ensure_ascii=True, sort_keys=True, separators=(",", ":"), allow_nan=False)
        literal = json.dumps(inner, ensure_ascii=True).encode("ascii")
        source = source.replace(MARKER, b"\nTRANSFER = json.loads(" + literal + b")\n")
    check(len(source) <= MAX_SIZE, "Program exceeds the reviewed size limit")
    return source


def recognized(source):
    """Match the entire program to this kit. Never import or execute the candidate."""
    if type(source) is not bytes or len(source) > MAX_SIZE:
        return False
    try:
        count = re.search(rb'"targets":"([0-9]{1,2})"', source[:256])
        if not count:
            return False
        transfer = None
        match = re.search(rb"^TRANSFER = json\.loads\(([^\n]*)\)$", source, re.M)
        if match:
            transfer = json.loads(json.loads(match[1]))
            validate_transfer(transfer)
        return source == render(int(count[1]), transfer)
    except (ValueError, KeyError, TypeError, RecursionError, OverflowError):
        return False


def prepare(count, path, team, *, before=None, cutover=None):
    check((path is None and team is None) or (path and team), "Specify both --snapshot and --team")
    check((before is None and cutover is None) or (before and path and cutover),
          "Use --before and --cutover with --snapshot")
    transfer = None
    if before:
        history, scope, commands = continuity.seed(before, path, team, cutover)
        transfer = dict(history, cutover=dict(scope=scope, commands=commands))
        validate_transfer(transfer)
    elif path:
        transfer = read_snapshot(path, team)
    program = render(count, transfer)
    review = dict(slots=count, bytes=len(program), sha256=hashlib.sha256(program).hexdigest(),
                  history=transfer)
    return review, program


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--slots", type=int, required=True)
    parser.add_argument("--snapshot", type=Path, help="Closed, standalone copy of teams.sqlite3")
    parser.add_argument("--team", help="Exact team ID in the snapshot")
    parser.add_argument("--before", type=Path, help="Earlier independent backup for draft transfer")
    parser.add_argument("--cutover", help="Reviewed scopeSha256 from continuity.py")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--expect", help="Reviewed sha256, required when writing a new file")
    args = parser.parse_args()
    try:
        review, program = prepare(args.slots, args.snapshot, args.team, before=args.before, cutover=args.cutover)
        if args.output is None:
            check(args.expect is None, "--expect requires --output")
            print(json.dumps(review, ensure_ascii=True, indent=2))
            return
        check(review["sha256"] == args.expect, "Review this exact program before writing")
        with os.fdopen(os.open(args.output, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "wb") as stream:
            stream.write(program)
            stream.flush()
            os.fsync(stream.fileno())
        print(json.dumps({key: review[key] for key in ("slots", "bytes", "sha256")}))
    except (OSError, ValueError, RecursionError) as error:
        print(str(error), file=sys.stderr)
        raise SystemExit(1)


if __name__ == "__main__":
    main()
