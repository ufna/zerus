"""Find changed tracked files within an approved part of a shared checkout."""

import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import stat
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import workspace
    from workspace import ReviewError, _require, _sha, canonical, git
finally:
    sys.path.pop(0)


MAX_PATHS = 32
MAX_MATCHES = 512
MAX_INSPECTED = 64 << 20


def _validate(paths):
    _require(type(paths) in (tuple, list) and 1 <= len(paths) <= MAX_PATHS, "invalid_selection")
    for path in paths:
        _require(type(path) is str and path.isprintable() and 1 <= len(path.encode()) <= 1024
                 and "\\" not in path, "invalid_path")
        parts = path.removesuffix("/").split("/")
        _require(len(parts) <= 32 and all(part.lower() not in ("", ".", "..", ".git") for part in parts),
                 "invalid_path")
    _require(len(set(paths)) == len(paths), "duplicate_path")
    return sorted(paths)


def _candidates(entries, paths):
    selected = {}
    for path in paths:
        found = False
        for entry in entries:
            name = entry[0]
            if name == path or (path.endswith("/") and name.startswith(path)):
                found = True
                selected[name] = entry
                _require(len(selected) <= MAX_MATCHES, "selection_too_broad")
        _require(found, "untracked_path")
    _require(sum(row[3] for row in selected.values()) <= MAX_INSPECTED, "selection_too_broad")
    return selected


def _membership(root, admin, paths, candidates):
    # Read index membership and names of any additions. Never use a Git
    # working-tree diff, which could invoke clean filters or trust stat hints.
    raw_path = git(root, "rev-parse", "--path-format=absolute", "--git-path", "index")
    index = Path(os.fsdecode(raw_path.removesuffix(b"\n")))
    _require(index.is_absolute() and index.name == "index" and index.parent.resolve(strict=True) == index.parent
             and workspace.identity_of(index.parent, index.parent.stat()) == admin, "uncertain_membership")
    lock = index.with_name("index.lock")
    _require(not workspace._exists(lock), "busy_index")
    before = workspace._stamp(index.lstat())
    # A single untracked directory disproves complete membership. Have Git
    # report the directory itself, without traversing any of its descendants.
    raw = git(root, "--literal-pathspecs", "ls-files", "--cached", "--stage", "-v", "-z",
              "--others", "--directory", "--", *paths, limit=1 << 20)
    _require(not workspace._exists(lock) and workspace._stamp(index.lstat()) == before, "changed_membership")
    _require(raw.endswith(b"\0"), "uncertain_membership")
    seen = set()
    for row in raw[:-1].split(b"\0"):
        _require(not row.startswith(b"? "), "untracked_path")
        info, sep, path = row.partition(b"\t")
        name = path.decode()
        _require(sep and name in candidates and name not in seen, "uncertain_membership")
        _, mode, oid, _ = candidates[name]
        fields = info.split()
        _require(len(fields) == 4 and fields[0] == b"H" and fields[3] == b"0"
                 and fields[1] == b"100%o" % mode and len(fields[2]) == len(oid)
                 and re.fullmatch(b"[0-9a-f]+", fields[2]) and fields[2].strip(b"0"),
                 "uncertain_membership")
        seen.add(name)
    _require(seen == candidates.keys(), "uncertain_membership")
    return _sha(raw)


def _check_file(root, name, mode, identity):
    """Revalidate the exact parent and leaf stamps from workspace._working."""
    parts = name.split("/")
    parents = []
    with ExitStack() as stack:
        folder = None
        for part in (root, *parts[:-1]):
            folder = os.open(part, workspace.DIRECTORY, dir_fd=folder)
            stack.callback(os.close, folder)
            _require(part == root or not workspace._exists(".git", folder), "nested_checkout")
            directory = os.fstat(folder)
            parents.append((directory.st_dev, directory.st_ino))
        info = os.stat(parts[-1], dir_fd=folder, follow_symlinks=False)
        _require(identity == _sha(canonical([parents, workspace._stamp(info)])), "changed_working_file")
        bits = stat.S_IMODE(info.st_mode)
        _require(not bits & 0o7000 and (bits & 0o100 if mode == 0o755 else not bits & 0o111),
                 "unsupported_mode")


def _review(root, head, paths):
    _require(isinstance(root, (str, Path)) and type(head) is str and
             re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", head), "invalid_input")
    root = Path(root)
    paths = _validate(paths)
    admin = workspace._checkout(root)
    source, entries = workspace.manifest(root, head)
    workspace._paths(entries)
    candidates = _candidates(entries, paths)
    membership = _membership(root, admin, paths, candidates)
    changes, pins = [], {}
    inspected = total = 0
    snapshot_bytes = source["sourceBytes"]
    ordered = [candidates[name] for name in sorted(candidates)]
    for name, mode, base in workspace._blobs(root, ordered):
        data, pin = workspace._working(root, name)
        pins[name] = pin
        inspected += len(data)
        _require(inspected <= MAX_INSPECTED, "selection_too_broad")
        if data == base:
            continue
        total += len(data)
        snapshot_bytes += len(data) - len(base)
        _require(len(changes) < workspace.MAX_CHANGES and total <= workspace.MAX_CHANGED_BYTES, "change_limit")
        changes.append(dict(path=name, mode=oct(mode), original=candidates[name][2].decode(),
                            identity=pin, sha256=_sha(data), bytes=len(data)))
    _require(snapshot_bytes <= workspace.MAX_TOTAL, "source_limit")
    _require(workspace._checkout(root) == admin and workspace.manifest(root, head)[0] == source,
             "changed_checkout")
    _require(_membership(root, admin, paths, candidates) == membership, "changed_membership")
    _require(pins.keys() == candidates.keys(), "uncertain_membership")
    for name, mode, _, _ in ordered:
        _check_file(root, name, mode, pins[name])
    _require(changes, "no_changes")
    scope = dict(format="whitewh.selection/1", repo=str(root), head=head, paths=paths, admin=admin,
                 source=source, membershipSha256=membership, matched=len(candidates),
                 changes=changes, snapshotBytes=snapshot_bytes)
    return dict(files=[row["path"] for row in changes], scope=scope, scopeSha256=_sha(canonical(scope)))


def review(root, head, paths):
    """Read-only selection proposal. File or Git uncertainty rejects the whole scope."""
    try:
        return _review(root, head, paths)
    except (OSError, ValueError, RuntimeError, EOFError):
        raise ReviewError("selection_unavailable") from None


def select(root, head, paths):
    """Return sorted checkout-relative overlay names or raise ReviewError."""
    return review(root, head, paths)["files"]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--head", required=True)
    parser.add_argument("--path", action="append", required=True, help="Exact name or directory ending in /")
    args = parser.parse_args(argv)
    try:
        result = review(args.repo, args.head, args.path)
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
