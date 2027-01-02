#!/usr/bin/env python3
"""Build a deterministic, reviewable WhiteWh installation from a trusted local kit."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys

BASE = Path(__file__).resolve().with_name("whitewh.py")
MAX_SIZE = 524288
if __package__:
    from .import_fork import read_snapshot, validate
    from . import continuity, resume, whitewh
else:
    sys.path.insert(0, str(BASE.parent))
    from import_fork import read_snapshot, validate
    import continuity
    import resume
    import whitewh
    sys.path.pop(0)

PLAN_LIMIT = whitewh.PLAN_BYTES
DEFAULT_OPERATIONS = whitewh.EFFECTS
MAX_OPERATIONS = whitewh.MAX_EFFECTS
# These templates predate desktop operationLimit. Their source-only
# ceilings remain valid, but they never emitted a larger desktop request.
PRE_LIMIT_DESKTOP_SHA256 = {
    "0ab2d00e3": "21271271c8eb24f3dcfa192bd273d64819d7f51aeb3ad736f1797d972c966963",
    "a9c6ce230": "fa97d0b82a56f6978be518d404c342e18f52f78670d6b72cab77ac8d90462aed",
    "b62ed09f3": "1bd973b8b312fb8bb544bdd10d7d971962b4ede25de510cf2e2e2daa698b0bf2",
    "e171a0aca": "3eaa5a7bbcf82f7257a455b8c6a2d1b01556e53472ae7b1f483d5cb50f5f66f9",
    "a9a544373": "976709ad0e58e54dffb2d12227765c995b7f8ee1284bdae0bf767f1f80793d37",
}
PREVIOUS_DESKTOP_SHA256 = {
    **PRE_LIMIT_DESKTOP_SHA256,
    # Add templates that support desktop limits here.
}


def operation_limit(program):
    """Read the fixed source ceiling without loading an external Python program."""
    marker = re.search(rb"^SOURCE_LIMIT = (None|[1-9][0-9]{2,3})$", program, re.M)
    if not marker:
        raise ValueError("Missing WhiteWh operation limit")
    if marker[1] == b"None":
        return DEFAULT_OPERATIONS
    limit = int(marker[1])
    check(DEFAULT_OPERATIONS < limit <= MAX_OPERATIONS, "Invalid WhiteWh operation limit")
    return limit


def check(ok, reason="Invalid installation configuration"):
    if not ok:
        raise ValueError(reason)


def validate_transfer(data, *, operations=DEFAULT_OPERATIONS):
    check(type(data) is dict)
    history = dict(data)
    if "continuation" in history:
        continuation = history.pop("continuation")
        validate(history)
        resume.validate(history, continuation, operations=operations)
        return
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


def render(count, transfer=None, *, plan=None, findings=False, operations=DEFAULT_OPERATIONS, prior_sha256=None):
    return _render(BASE.read_bytes(), count, transfer, plan, findings, operations, prior_sha256=prior_sha256)


def _render(source, count, transfer, plan, findings, operations, *, prior_sha256=None):
    check(type(count) is int and 3 <= count <= 16)
    check(type(operations) is int and DEFAULT_OPERATIONS <= operations <= MAX_OPERATIONS,
          "Use an operation limit from 128 to 1024")
    if plan is not None:
        whitewh.validate_plan(plan)
        check(transfer is None and len(plan["members"]) == count)
    if operations > DEFAULT_OPERATIONS:
        marker = b"\nSOURCE_LIMIT = None\n"
        check(source.count(marker) == 1, "Missing source limit support")
        source = source.replace(marker, f"\nSOURCE_LIMIT = {operations}\n".encode())
    previous = whitewh.resumed_plan(transfer)
    if previous is not None:
        check(len(previous["members"]) == count)
    extra = b',"maxTextBytes":"1024"' if findings or whitewh.extended_messages(plan or previous) else b""
    if findings:
        check(transfer is None or previous is not None, "Use a new installation for review findings")
        extra += b',"resultTextBytes":"384"'
        marker = b"\nRESULT_TEXT_BYTES = 0\n"
        check(source.count(marker) == 1, "Missing findings support")
        source = source.replace(marker, b"\nRESULT_TEXT_BYTES = 384\n")
    for before, after in ((b'"targets":"4"', f'"targets":"{count}"'.encode() + extra),
                          (b"\nTARGET_COUNT = 4\n", f"\nTARGET_COUNT = {count}\n".encode())):
        check(source.count(before) == 1, "Unknown kit version")
        source = source.replace(before, after)
    for label, data in ((b"TRANSFER", transfer), (b"PLAN", plan)):
        if data is None:
            continue
        marker = b"\n" + label + b" = None\n"
        check(source.count(marker) == 1, "Missing draft support")
        # A JSON string literal is also an inert ASCII Python string. No template
        # expressions, coding cookies or source fragments are accepted.
        inner = json.dumps(data, ensure_ascii=True, sort_keys=True, separators=(",", ":"), allow_nan=False)
        literal = json.dumps(inner, ensure_ascii=True).encode("ascii")
        source = source.replace(marker, b"\n" + label + b" = json.loads(" + literal + b")\n")
    # Earlier source programs recorded the larger ceiling only in SOURCE_LIMIT.
    # Keep those exact bytes when checking an existing program or approval.
    if operations > DEFAULT_OPERATIONS and (prior_sha256 is None or hashlib.sha256(source).hexdigest() != prior_sha256):
        header, separator, body = source.partition(b"\n")
        check(separator and header.endswith(b"}"), "Unknown desktop header")
        source = header[:-1] + f',"operationLimit":"{operations}"}}'.encode() + separator + body
    check(len(source) <= MAX_SIZE, "Program exceeds the reviewed size limit")
    return source


def _literal(source, name):
    match = re.search(rb"^" + name + rb" = json\.loads\(([^\n]*)\)$", source, re.M)
    return json.loads(json.loads(match[1])) if match else None


def source_pin(source):
    """Only call after exact recognition of a kit program."""
    return whitewh.source_pin(_literal(source, b"TRANSFER"), _literal(source, b"PLAN"))


def checkpoint_team(db, source, *, minimum=1):
    """Direct readers need the same seed check as the guest after a program switch."""
    version = whitewh.checkpoint_version(db)
    check(version >= minimum, "Unsupported WhiteWh checkpoint")
    check(whitewh.has_text(version) == (b'"resultTextBytes":"384"' in source.partition(b"\n")[0]),
          "Different WhiteWh result contract")
    item = json.loads(db.execute("SELECT data FROM team").fetchone()[0])
    count = int(re.search(rb'"targets":"([0-9]+)"', source[:256])[1])
    check(item.get("operation_limit", DEFAULT_OPERATIONS) == operation_limit(source)
          and len(item["roles"]) == count and item.get("previous_team") == source_pin(source),
          "Different WhiteWh installation")
    return item


def _desktop_template(stock, source):
    # All supported releases share the stock header through the last
    # configurable line. Restore it before checking the entire template.
    def header_end(program):
        marker = b"\nRESULT_TEXT_BYTES = "
        return program.index(b"\n", program.index(marker) + len(marker)) + 1

    template = stock[:header_end(stock)] + source[header_end(source):]
    if template != stock:
        digest = hashlib.sha256(template).hexdigest()
        check(digest in PREVIOUS_DESKTOP_SHA256.values())
        if digest in PRE_LIMIT_DESKTOP_SHA256.values():
            check(b'"operationLimit"' not in source.partition(b"\n")[0])
    return template


def recognized(source, *, desktop_key=None, installed=False):
    """Match the entire program to this kit. Never import or execute the candidate."""
    if type(source) is not bytes or len(source) > MAX_SIZE:
        return False
    try:
        count = re.search(rb'"targets":"([0-9]{1,2})"', source[:256])
        if not count:
            return False
        operations = operation_limit(source)
        transfer = _literal(source, b"TRANSFER")
        if transfer is not None:
            validate_transfer(transfer, operations=operations)
        findings = b'"resultTextBytes":"384"' in source.partition(b"\n")[0]
        stock = BASE.read_bytes()
        legacy = operations > DEFAULT_OPERATIONS and b'"operationLimit"' not in source.partition(b"\n")[0]
        if installed:
            # Render against the verified original so growth of the current
            # kit cannot push a valid older installation over the size limit.
            stock = _desktop_template(stock, source)
        expected = _render(stock, int(count[1]), transfer, _literal(source, b"PLAN"), findings, operations,
                           prior_sha256=hashlib.sha256(source).hexdigest() if legacy else None)
        if desktop_key is not None:
            expected = desktop_variant(expected, desktop_key)
        return source == expected
    except (ValueError, KeyError, TypeError, RecursionError, OverflowError):
        return False


def prepare(count, path, team, *, before=None, cutover=None, findings=False, operations=DEFAULT_OPERATIONS):
    check((path is None and team is None) or (path and team), "Specify both --snapshot and --team")
    check((before is None and cutover is None) or (before and path and cutover),
          "Use --before and --cutover with --snapshot")
    transfer = None
    if before:
        history, scope, commands = continuity.seed(before, path, team, cutover)
        transfer = dict(history, cutover=dict(scope=scope, commands=commands))
        validate_transfer(transfer, operations=operations)
    elif path:
        transfer = read_snapshot(path, team)
    program = render(count, transfer, findings=findings, operations=operations)
    review = dict(slots=count, bytes=len(program), sha256=hashlib.sha256(program).hexdigest(),
                  history=transfer)
    if operations > DEFAULT_OPERATIONS:
        review["operationLimit"] = operations
    return review, program


def desktop_package(key):
    check(type(key) is str and re.fullmatch(r"[a-z](?:[a-z0-9-]{0,22}[a-z0-9])?", key),
          "Use 1–24 lowercase letters, digits or hyphens. Start with a letter and end with a letter or digit.")
    return "whitewh.teams-" + key


def desktop_variant(program, key):
    """Give one generated desktop package its own registry entry. Never accept a key from the plan."""
    package = desktop_package(key)
    header, separator, body = program.partition(b"\n")
    operations = operation_limit(program)
    if operations > DEFAULT_OPERATIONS:
        check(header.endswith(f',"operationLimit":"{operations}"}}'.encode()),
              "Regenerate the program with its operation limit before naming the team")
    marker = b'"id":"whitewh.teams","name":"WhiteWh Teams"'
    check(separator and header.count(marker) == 1, "Unknown desktop header")
    variant = f'"id":"{package}","name":"WhiteWh Teams / {key}"'.encode("ascii")
    result = header.replace(marker, variant) + separator + body
    check(len(result) <= MAX_SIZE, "Program exceeds the reviewed size limit")
    return result


def prepare_plan(path, *, findings=False, desktop_key=None, operations=DEFAULT_OPERATIONS):
    """Accept inert UTF-8 data from a person or agent. Never execute plan input."""
    with open(path, "rb", opener=lambda name, flags: os.open(
            name, flags | os.O_NOFOLLOW | os.O_NONBLOCK)) as src:
        before = os.fstat(src.fileno())
        check(stat.S_ISREG(before.st_mode) and before.st_size <= PLAN_LIMIT,
              "Use a regular plan file up to 65536 bytes")
        raw = src.read(PLAN_LIMIT + 1)
        after = path.lstat()
        check(len(raw) == before.st_size and os.path.samestat(before, after)
              and before.st_ctime_ns == after.st_ctime_ns, "Plan changed while reading")
    review, program = plan_bytes(raw, findings=findings, operations=operations)
    if desktop_key is not None:
        program = desktop_variant(program, desktop_key)
        review.update(desktopPackage=desktop_package(desktop_key), bytes=len(program),
                      sha256=hashlib.sha256(program).hexdigest())
    return review, program


def plan_bytes(raw, *, findings=False, operations=DEFAULT_OPERATIONS, prior_sha256=None):
    """Validate the exact bytes captured by either the CLI or planning operator."""
    plan, estimate = whitewh.parse_plan(raw)
    count = len(plan["members"])
    program = render(count, plan=plan, findings=findings, operations=operations, prior_sha256=prior_sha256)
    estimate["limit"] = operations
    review = dict(slots=count, bytes=len(program), sha256=hashlib.sha256(program).hexdigest(),
                  plan=plan, onePass=estimate, overBudget=estimate["operations"] > estimate["limit"])
    if operations > DEFAULT_OPERATIONS:
        review["operationLimit"] = operations
    return review, program


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--slots", type=int)
    mode.add_argument("--plan", type=Path, help="New team draft in whitewh.team/1 format")
    parser.add_argument("--snapshot", type=Path, help="Closed, standalone copy of teams.sqlite3")
    parser.add_argument("--team", help="Exact team ID in the snapshot")
    parser.add_argument("--before", type=Path, help="Earlier independent backup for draft transfer")
    parser.add_argument("--cutover", help="Reviewed scopeSha256 from continuity.py")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--findings", action="store_true",
                        help="Accept up to 384 bytes of check feedback per reply.")
    parser.add_argument("--desktop-key", help="Create a separately installed desktop team from --plan.")
    parser.add_argument("--operations", type=int, default=DEFAULT_OPERATIONS,
                        help="Set the installation limit for starts and sends (128–1024). Defaults to 128.")
    parser.add_argument("--expect", help="Reviewed sha256, required when writing a new file")
    args = parser.parse_args()
    try:
        if args.plan is not None:
            check(all(arg is None for arg in (args.snapshot, args.team, args.before, args.cutover)),
                  "A new plan cannot include a transfer")
            review, program = prepare_plan(args.plan, findings=args.findings, desktop_key=args.desktop_key,
                                           operations=args.operations)
        else:
            check(args.desktop_key is None, "--desktop-key requires --plan")
            review, program = prepare(args.slots, args.snapshot, args.team, before=args.before, cutover=args.cutover,
                                      findings=args.findings, operations=args.operations)
        if args.findings:
            review["resultTextBytes"] = 384
        if args.output is None:
            check(args.expect is None, "--expect requires --output")
            print(json.dumps(review, ensure_ascii=True, indent=2))
            return
        check(review["sha256"] == args.expect, "Review this exact program before writing")
        check(not review.get("overBudget"), "Review a larger --operations limit or split the plan")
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
