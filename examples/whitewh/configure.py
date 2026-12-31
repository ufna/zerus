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
else:
    sys.path.insert(0, str(BASE.parent))
    from import_fork import read_snapshot, validate
    sys.path.pop(0)

MARKER = b"\nTRANSFER = None\n"


def check(ok, reason="Invalid installation configuration"):
    if not ok:
        raise ValueError(reason)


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
            validate(transfer)
        return source == render(int(count[1]), transfer)
    except (ValueError, KeyError, TypeError, RecursionError, OverflowError):
        return False


def prepare(count, path, team):
    check(bool(path) == bool(team), "Specify both --snapshot and --team")
    transfer = None
    if path:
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
    parser.add_argument("--output", type=Path)
    parser.add_argument("--expect", help="Reviewed sha256, required when writing a new file")
    args = parser.parse_args()
    try:
        review, program = prepare(args.slots, args.snapshot, args.team)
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
