#!/usr/bin/env python3
"""Trusted Revision desk companion. Run explicitly from a local checkout."""
import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import uuid

# Support Python -I without importing modules from the checkout being reviewed.
if __name__ == "__main__":
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from review_git import (ReviewError, check_update_hooks, git, identity_of, packet,
                        repository, run_bounded)


def canonical_uuid(value):
    if not isinstance(value, str):
        return False
    try:
        parsed = uuid.UUID(value)
        return bool(parsed.int) and str(parsed) == value
    except ValueError:
        return False


def result_ref(token):
    if not canonical_uuid(token):
        raise ReviewError("invalid_token")
    return "refs/revision-desk/" + token


def unique(pairs):
    if len(dict(pairs)) != len(pairs):
        raise ReviewError("invalid_proof")
    return dict(pairs)


def proof(repo, args, digest):
    # One fresh read of the operator's installed CLI. No fallback to a list
    # projection, a saved JSON file or the previous response.
    if not canonical_uuid(args.generation) or not re.fullmatch("[0-9a-f]{64}", args.module_sha256):
        raise ReviewError("invalid_pin")
    cli = shutil.which("hgs")
    if not cli or not Path(cli).is_absolute() or Path(cli).resolve().is_relative_to(repo):
        raise ReviewError("cli_unavailable")
    query = dict(op="verify-match", generation=args.generation, token=args.token, sha256=digest)
    try:
        raw = run_bounded(repo, [cli, "extension", "resident"], os.environ,
                          json.dumps(query).encode(), 4096, 8)
    except ReviewError:
        raise ReviewError("match_unavailable") from None
    try:
        value = json.loads(raw, object_pairs_hook=unique)
    except (ValueError, RecursionError):
        raise ReviewError("invalid_proof") from None
    if not isinstance(value, dict):
        raise ReviewError("invalid_proof")
    # These are decisions of this specific extension, including the code
    # meaning and which recipient can review a change.
    expected = dict(id="example.revision-desk", moduleSha256=args.module_sha256,
                    generation=args.generation, token=args.token, recipient="primary",
                    snapshotSha256=digest, replyCode=1, apiVersion=1, matched=True)
    if any(type(value.get(k)) is not type(v) or value[k] != v for k, v in expected.items()):
        raise ReviewError("wrong_match")
    target = value.get("target")
    if not isinstance(target, dict) or not canonical_uuid(target.get("runId")):
        raise ReviewError("invalid_proof")
    return target["runId"]


def observe(repo, ref, commit):
    if not re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", commit):
        raise ReviewError("invalid_commit")
    row = git(repo, "for-each-ref", "--count=1", "--format=%(refname)%00%(objectname)%00%(symref)",
              "--", ref)
    return row == f"{ref}\0{commit}\0\n".encode()


@contextmanager
def pinned_directory(path, expected):
    # A CLI-only, single-threaded operation. Child Git processes inherit
    # this directory object even if the checkout path is replaced.
    with ExitStack() as stack:
        def opened(folder):
            fd = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
            stack.callback(os.close, fd)
            return fd
        original = opened(".")
        fd = opened(path)
        if identity_of(path, os.fstat(fd)) != expected:
            raise ReviewError("wrong_repository")
        os.fchdir(fd)
        stack.callback(os.fchdir, original)
        yield


def prepare(repo, doc, ref):
    directory, identity = repository(repo)
    if identity != doc["repo"]:
        raise ReviewError("wrong_repository")
    # Verify the original tip and reserve an absent, non-branch name in one
    # Git transaction. Nothing is checked out, merged, executed or pushed.
    tx = ("start\noption no-deref\nverify {ref} {base}\n"
          "option no-deref\ncreate {result} {commit}\nprepare\n")
    data = tx.format(result=ref, **doc).encode("ascii")
    with pinned_directory(directory, identity):
        check_update_hooks(".")
        if git(".", "--git-dir=.", "for-each-ref", "--count=1", "--format=%(refname)", "--", ref):
            raise ReviewError("result_exists")
        try:
            git(".", "--git-dir=.", "update-ref", "--stdin", data=data,
                verify_base=(doc["ref"], doc["base"].encode("ascii")))
            if not observe(".", ref, doc["commit"]):
                raise ReviewError("unconfirmed")
        except (ReviewError, OSError, KeyboardInterrupt):
            # A timeout may follow a successful commit. Never repeat the write.
            raise ReviewError("unknown_check_status") from None


def run(args, repo):
    if args.action == "status":
        ref = result_ref(args.token)
        return dict(status="present" if observe(repo, ref, args.commit) else "unconfirmed",
                    resultRef=ref, commit=args.commit)
    writing = args.action == "prepare"
    inspecting = args.action == "inspect-reference"
    raw = packet(repo, args.ref, args.commit, reference=inspecting or args.reference,
                 preparing=writing)
    if args.action == "packet":
        return raw
    digest = hashlib.sha256(raw).hexdigest()
    doc = json.loads(raw)
    if (writing or inspecting) and args.expect_sha256 != digest:
        raise ReviewError("wrong_packet")
    if inspecting:
        return dict(doc, sha256=digest, status="available")
    ref = result_ref(args.token)
    reviewer = proof(repo, args, digest)
    result = dict(status="checked", resultRef=ref, reviewerRun=reviewer,
                  sha256=digest, base=doc["base"], commit=args.commit, tree=doc["tree"])
    if writing:
        prepare(repo, doc, ref)
        result["status"] = "prepared"
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--describe", action="store_true")
    sub = parser.add_subparsers(dest="action")
    for action in ["packet", "inspect-reference", "check", "prepare", "status"]:
        command = sub.add_parser(action, allow_abbrev=False)
        if action != "status":
            command.add_argument("ref", help="full base ref, e.g. refs/heads/main")
        command.add_argument("commit", help="full candidate commit ID")
        if action in ("check", "prepare"):
            command.add_argument("--module-sha256", required=True)
            command.add_argument("--generation", required=True)
        if action in ("packet", "check", "prepare"):
            command.add_argument("--reference", action="store_true",
                                 help="use a Git tree reference instead of embedded file contents")
        if action in ("check", "prepare", "status"):
            command.add_argument("--token", required=True)
        if action in ("inspect-reference", "prepare"):
            command.add_argument("--expect-sha256", required=True)
    args = parser.parse_args()
    if args.describe and args.action is None:
        print(json.dumps({
            "version": 1, "id": "example.revision-desk", "maxPacketBytes": 1024,
            "commands": {"packet": "REF COMMIT [--reference]",
                         "inspect-reference": "REF COMMIT --expect-sha256 SHA256",
                         "check": "REF COMMIT PINS [--reference]",
                         "prepare": "REF COMMIT PINS --expect-sha256 SHA256 [--reference]",
                         "status": "COMMIT --token UUID"},
            "reference": {"kind": "revision-desk.git-tree/1",
                          "scope": "First-parent tree change in the same trusted local repository. "
                                   "Inspect the objects before replying. No merge preparation."},
            "pins": "--module-sha256 SHA256 --generation UUID --token UUID",
            "requires": "hgs extension resident verify-match via JSON stdin for check and prepare",
            "writes": ["prepare"], "resultRef": "refs/revision-desk/<token>",
            "recovery": "On unknown_check_status use status. Never replay prepare automatically."
        }))
        return 0
    if not args.action or args.describe:
        parser.error("choose --describe or a command")
    try:
        result = run(args, Path.cwd())
        if isinstance(result, bytes):
            sys.stdout.buffer.write(result)
        else:
            print(json.dumps(result, sort_keys=True))
    except (ReviewError, OSError, RuntimeError) as error:
        code = str(error) if isinstance(error, ReviewError) else "unavailable"
        print(json.dumps({"error": code}), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
