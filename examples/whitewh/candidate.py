"""Prepare a reviewed two-parent candidate for a separate, measured WhiteWh release."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import source_archive as source
    import workspace
    from source_archive import ReviewError, _require, canonical, git, identity_of, repository
    from review_git import _commit, _object, check_update_hooks
finally:
    sys.path.pop(0)


MAX_TREES = 4096


def _oid(kind, body, width):
    digest = hashlib.new("sha1" if width == 40 else "sha256")
    digest.update(kind + b" %d\0" % len(body))
    digest.update(body)
    return digest.hexdigest()


def _trees(entries):
    """Predict Git's tree OIDs locally. Keep a children-first mktree batch for create."""
    directories = {"": {}}
    for path, mode, oid, _ in entries:
        parent, _, name = path.rpartition("/")
        directories.setdefault(parent, {})[name] = (b"100%o" % mode, oid)
        while parent:
            parent, _, _ = parent.rpartition("/")
            directories.setdefault(parent, {})
        _require(len(directories) <= MAX_TREES, "too_many_directories")
    batch, expected = bytearray(), bytearray()
    width = len(entries[0][2])
    for folder in sorted(directories, reverse=True):
        body = bytearray()
        # Git compares a directory as if its name had a trailing slash.
        rows = directories[folder]
        for name in sorted(rows, key=lambda n: n + ("/" if rows[n][0] == b"40000" else "")):
            mode, oid = rows[name]
            body.extend(mode + b" " + name.encode() + b"\0" + bytes.fromhex(oid.decode()))
            kind = b"040000 tree" if mode == b"40000" else mode + b" blob"
            batch.extend(kind + b" " + oid + b"\t" + name.encode() + b"\0")
        tree = _oid(b"tree", body, width)
        batch.append(0)
        expected.extend(tree.encode() + b"\n")
        if folder:
            parent, _, name = folder.rpartition("/")
            directories[parent][name] = (b"40000", tree.encode())
    return tree, batch, expected


def combined(repo, old, feature):
    """Read-only whole-path merge. Return sorted source entries and a small approval record."""
    admin = workspace._checkout(repo)
    _require(all(isinstance(oid, str) and re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", oid)
                 for oid in (old, feature)) and len(old) == len(feature), "invalid_commit")
    bases = git(repo, "merge-base", "--all", old, feature).decode("ascii").splitlines()
    _require(len(bases) == 1 and bases[0] not in (old, feature), "need_divergent_tips")
    base = bases[0]
    _commit(repo, feature.encode(), base.encode())
    manifests, trees = [], []
    for head in (base, old, feature):
        info, entries = source.manifest(repo, head, require_head=False)
        _require(_trees(entries)[0] == info["tree"], "unsupported_tree")
        manifests.append(info)
        trees.append({entry[0]: entry for entry in entries})
    _require(len({info["repository"] for info in manifests}) == 1 and workspace._checkout(repo) == admin,
             "changed_repository")

    original, target, incoming = trees
    paths = sorted(original.keys() | target.keys() | incoming.keys())
    # Check spelling, normalization and file/directory conflicts across all three trees.
    workspace._paths((path,) for path in paths)
    deleted = (original.keys() - target.keys()) | (original.keys() - incoming.keys())
    added = set(paths) - original.keys()
    _require(not (deleted and added), "possible_rename")

    merged = []
    applied = identical = 0
    for path in paths:
        before, current, proposed = original.get(path), target.get(path), incoming.get(path)
        if proposed != before:
            if proposed == current:
                identical += 1
            else:
                _require(current == before, "path_conflict")
                current = proposed
                applied += 1
        if current is not None:
            merged.append(current)
    _require(applied, "no_feature_change")
    size = sum(row[3] for row in merged)
    # Keep the merged ls-tree listing inside the source reader's envelope too.
    _require(0 < len(merged) <= source.MAX_FILES and size <= source.MAX_TOTAL
             and sum(len(row[0].encode()) + 96 for row in merged) <= 8 << 20, "source_limit")
    tree = _trees(merged)[0]
    return merged, dict(base=base, oldTree=manifests[1]["tree"], featureTree=manifests[2]["tree"],
                        tree=tree, files=len(merged), sourceBytes=size, applied=applied, identical=identical)


def _commit_body(repo, tree, old, feature):
    # A stable result for plan and create, without consulting the user's Git identity or signing setup.
    times = []
    for oid in (old, feature):
        header = _object(repo, oid.encode(), b"commit").partition(b"\n\n")[0]
        stamps = re.findall(rb"^committer .* ([0-9]{1,11}) [+-][0-9]{4}$", header, re.MULTILINE)
        _require(len(stamps) == 1, "invalid_committer")
        times.append(int(stamps[0]))
    author = f"WhiteWh Candidate <candidate@example.invalid> {max(times) + 1} +0000"
    return (f"tree {tree}\nparent {old}\nparent {feature}\nauthor {author}\ncommitter {author}\n\n"
            "Combine reviewed WhiteWh release inputs\n").encode()


def _reserve(root, marker, approval):
    directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        _require(identity_of(root, os.fstat(directory)) == approval["scope"]["parent"], "changed_root")
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with os.fdopen(os.open(marker.name, flags, 0o600, dir_fd=directory), "wb") as stream:
            stream.write(canonical(approval))
            stream.flush()
            os.fsync(stream.fileno())
        os.fsync(directory)
    finally:
        os.close(directory)


def _detached(repo, path, head):
    """Only the new linked checkout can supply the index, and its HEAD must be detached."""
    checkout = workspace._checkout(path)
    admin = Path(os.fsdecode(git(path, "rev-parse", "--absolute-git-dir").removesuffix(b"\n")))
    common, _ = repository(repo)
    _require(admin.parent == common / "worktrees" and identity_of(admin, admin.stat()) == checkout
             and source._read(admin / "HEAD", 128) == head.encode() + b"\n", "changed_checkout")
    return checkout


def _materialize(repo, path, entries, body, head):
    _, batch, expected = _trees(entries)
    _require(git(repo, "mktree", "--batch", "-z", data=batch, limit=len(expected), timeout=30) == expected,
             "changed_tree")
    _require(git(repo, "hash-object", "-t", "commit", "-w", "--stdin", "--no-filters", data=body)
             == head.encode() + b"\n" and _object(repo, head.encode(), b"commit") == body, "changed_commit")
    path.mkdir(mode=0o700)
    git(repo, "worktree", "add", "--detach", "--no-checkout", "--", str(path), head)
    checkout = _detached(repo, path, head)
    _require(os.listdir(path) == [".git"], "occupied_area")
    # Only the new worktree's index. Materialize verified blobs without checkout filters.
    git(path, "read-tree", head)
    source.checkout(repo, entries, path)
    for name, mode, _, _ in entries:
        (path / name).chmod(mode)
    info, actual = source.manifest(path, head)
    _require(sorted(actual) == entries and info["repository"] == repository(repo)[1]
             and _detached(repo, path, head) == checkout, "changed_checkout")
    index = b"".join(b"100%o " % mode + oid + b" 0\t" + name.encode() + b"\0"
                     for name, mode, oid, _ in entries)
    _require(git(path, "ls-files", "--stage", "-z", limit=len(index)) == index, "changed_index")


def prepare(repo, branch, feature, root, key, *, create=None):
    """Reserve this private worktree once. Never move a branch or replay an uncertain write."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    try:
        import integration
    finally:
        sys.path.pop(0)
    _require(re.fullmatch(r"[a-z][a-z0-9-]{0,47}", key), "invalid_key")
    admin = workspace._checkout(repo)
    check_update_hooks(repo)
    parent = integration._parent(root, repo)
    path, marker = root / key, root / (".whitewh-" + key)
    _require(not workspace._exists(marker) and not workspace._exists(path), "occupied_area")
    old = integration.tracked(repo, branch)
    entries, merge = combined(repo, old, feature)
    body = _commit_body(repo, merge["tree"], old, feature)
    head = _oid(b"commit", body, len(old))
    scope = dict(repository=repository(repo)[1], admin=admin, parent=parent, path=str(path),
                 branch=branch, old=old, feature=feature, merge=merge, head=head)
    review = integration.approval(scope)

    def check():
        _require(workspace._checkout(repo) == admin and repository(repo)[1] == scope["repository"]
                 and integration._parent(root, repo) == parent and integration.tracked(repo, branch) == old,
                 "changed_proposal")

    check()
    if create is None:
        return review
    _require(create == review["scopeSha256"], "different_proposal")
    try:
        _reserve(root, marker, review)
        check()
        _materialize(repo, path, entries, body, head)
        check()
        _require(source._read(marker, 16384) == canonical(review), "changed_marker")
    except (OSError, ValueError, ReviewError) as error:
        raise ReviewError("inspect_candidate_no_retry") from error
    return dict(status="created", **review)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    verbs = parser.add_subparsers(dest="action", required=True)
    for action in ("plan", "create"):
        cmd = verbs.add_parser(action, allow_abbrev=False)
        cmd.add_argument("--repo", type=Path, required=True)
        cmd.add_argument("--branch", required=True)
        cmd.add_argument("--feature", required=True)
        cmd.add_argument("--root", type=Path, required=True)
        cmd.add_argument("--key", required=True)
        if action == "create":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        reply = prepare(args.repo, args.branch, args.feature, args.root, args.key, create=getattr(args, "scope", None))
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, ValueError, RuntimeError):
        print('{"error":"candidate_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(reply, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
