"""Review or export a shared checkout snapshot for a separate, selective build."""

import argparse
from contextlib import ExitStack
import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import stat
import sys
import tarfile
import unicodedata

# Use the reviewed companion's bounded Git plumbing and archive conventions.
# No operator, installation, ticket or session is opened.
sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    from source_archive import (MAX_ARCHIVE, MAX_TOTAL, ReviewError, _read, _require,
                                _sha, canonical, git, identity_of, manifest, verify_blob)
finally:
    sys.path.pop(0)


MAX_CHANGES = 16
MAX_CHANGE = 4 << 20
MAX_CHANGED_BYTES = 16 << 20
DIRECTORY = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY


def _exists(path, folder=None):
    """Only absence counts, including when checking a potential link."""
    try:
        os.stat(path, dir_fd=folder, follow_symlinks=False)
    except FileNotFoundError:
        return False
    return True


def _checkout(repo):
    """Accept a normal root or a reciprocal, local linked-worktree marker."""
    _require(repo.is_absolute() and str(repo).isprintable()
             and repo.resolve(strict=True) == repo, "noncanonical_repo")
    marker = admin = common = repo / ".git"
    if stat.S_ISREG(marker.lstat().st_mode):
        raw = _read(marker, 4096)
        admin = Path(os.fsdecode(raw.removeprefix(b"gitdir: ").rstrip(b"\n")))
        common = admin.parent.parent
        _require(admin.parent.name == "worktrees" and common.name == ".git"
                 and admin.resolve(strict=True) == admin
                 and raw == b"gitdir: " + os.fsencode(admin) + b"\n"
                 and _read(admin / "commondir", 64) == b"../..\n"
                 and _read(admin / "gitdir", 4096) == os.fsencode(marker) + b"\n",
                 "invalid_worktree")
    for folder in (admin, common, common / "objects"):
        _require(stat.S_ISDIR(folder.lstat().st_mode), "invalid_git_directory")
    for path, limit in ((common / "config", 1 << 20), (admin / "HEAD", 4096)):
        info = path.lstat()
        _require(stat.S_ISREG(info.st_mode) and info.st_size <= limit, "invalid_git_file")
    for path in ("objects/info/alternates", "objects/info/http-alternates", "info/grafts",
                 "shallow", "commondir"):
        _require(not _exists(common / path), "unsupported_repository")
    keys = git(repo, "config", "--local", "--no-includes", "--name-only", "--list", "-z")
    for key in keys.lower().split(b"\0"):
        _require(not key.startswith((b"include.", b"includeif.", b"hook."))
                 and not key.endswith((b".promisor", b".partialclonefilter"))
                 and key not in (b"extensions.partialclone", b"extensions.worktreeconfig",
                                 b"core.worktree", b"core.sparsecheckout"), "unsupported_config")
    _require(not git(repo, "for-each-ref", "--count=1", "refs/replace"), "replacement_objects")
    return identity_of(admin, admin.stat())


def _paths(entries):
    # Refuse ambiguous extraction on case-insensitive or normalizing volumes,
    # including a file colliding with an ancestor directory of another file.
    seen = {}
    for name, *_ in entries:
        parts = name.split("/")
        _require(not any(c in name for c in ':*?"<>|') and
                 all(not p.endswith((".", " ")) and len(p.encode()) <= 255 for p in parts),
                 "unsafe_path")
        directory = seen
        for i, part in enumerate(parts):
            key = unicodedata.normalize("NFC", part).casefold()
            leaf = i == len(parts) - 1
            spelling, child = directory.setdefault(key, (part, None if leaf else {}))
            _require(spelling == part and (child is None) == leaf, "ambiguous_path")
            directory = child


def _stamp(info):
    _require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "unsafe_working_file")
    return (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def _working(repo, name):
    """Walk only an exact manifest name. Never follow a working-tree link."""
    parts = name.split("/")
    parents = []
    with ExitStack() as stack:
        folder = None
        for part in [repo, *parts[:-1]]:
            folder = os.open(part, DIRECTORY, dir_fd=folder)
            stack.callback(os.close, folder)
            _require(part == repo or not _exists(".git", folder), "nested_checkout")
            parent = os.fstat(folder)
            parents.append((parent.st_dev, parent.st_ino))
        leaf = parts[-1]
        info = os.stat(leaf, dir_fd=folder, follow_symlinks=False)
        before = _stamp(info)
        _require(info.st_size <= MAX_CHANGE, "change_limit")
        fd = os.open(leaf, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
        with os.fdopen(fd, "rb") as stream:
            _require(_stamp(os.fstat(fd)) == before, "changed_working_file")
            data = stream.read(info.st_size + 1)
            _require(len(data) == info.st_size and _stamp(os.fstat(fd)) == before
                     and _stamp(os.stat(leaf, dir_fd=folder, follow_symlinks=False)) == before,
                     "changed_working_file")
    return data, _sha(canonical([parents, before]))


def _destination(path):
    parent = path.parent
    _require(path.is_absolute() and path.suffix == ".tar" and str(path).isprintable()
             and parent.resolve(strict=True) == parent, "invalid_destination")
    info = parent.stat()
    _require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid()
             and info.st_mode & 0o077 == 0, "private_directory_required")
    _require(not any(p.name.casefold() == ".git" or _exists(p / ".git")
                     for p in path.parents), "destination_in_checkout")
    _require(not _exists(path), "destination_exists")
    return identity_of(parent, info)


def _inputs(repo, head, files, out):
    _require(1 <= len(files) <= MAX_CHANGES and len(set(files)) == len(files)
             and all(0 < len(name.encode()) <= 1024 for name in files), "invalid_selection")
    _require(re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", head), "invalid_head")
    parent = _destination(out)
    admin = _checkout(repo)
    source, entries = manifest(repo, head)
    _paths(entries)
    tracked = {name: (mode, oid, length) for name, mode, oid, length in entries}
    _require(all(name in tracked for name in files), "untracked_path")
    changes, selected = [], {}
    size = source["sourceBytes"]
    total = 0
    for name in sorted(files):
        mode, oid, length = tracked[name]
        data, identity = _working(repo, name)
        size += len(data) - length
        total += len(data)
        _require(total <= MAX_CHANGED_BYTES, "change_limit")
        selected[name] = data
        changes.append(dict(path=name, mode=oct(mode), original=oid.decode(), identity=identity,
                            bytes=len(data), sha256=_sha(data)))
    _require(size <= MAX_TOTAL, "source_limit")
    scope = dict(recipe="whitewh.workspace-tar/1", repo=str(repo), admin=admin, source=source,
                 changes=changes, output=str(out), parent=parent, snapshotBytes=size)
    return scope, entries, selected


def _blobs(repo, entries):
    """Stream verified raw blobs in bounded batches, without checkout filters."""
    start = 0
    while start < len(entries):
        end, size = start, 0
        while end < len(entries) and end - start < 512 and size < 4 << 20:
            size += entries[end][3]
            end += 1
        batch = entries[start:end]
        raw = git(repo, "cat-file", "--batch", data=b"".join(row[2] + b"\n" for row in batch),
                  limit=size + len(batch) * 128, timeout=20)
        pos = 0
        for name, mode, oid, length in batch:
            header = oid + b" blob %d\n" % length
            _require(raw.startswith(header, pos), "wrong_blob")
            pos += len(header)
            data = raw[pos:pos + length]
            verify_blob(data, oid, length)
            pos += length
            _require(raw[pos:pos + 1] == b"\n", "truncated_blob")
            pos += 1
            yield name, mode, data
        _require(pos == len(raw), "unexpected_blob")
        start = end


class _Sink:
    """Hash the same tar stream for a dry run and for the private output."""

    def __init__(self, stream):
        self.stream = stream
        self.digest = hashlib.sha256()
        self.length = 0

    def tell(self):
        return self.length

    def write(self, data):
        self.length += len(data)
        _require(self.length <= MAX_ARCHIVE, "archive_limit")
        self.digest.update(data)
        if self.stream is not None:
            _require(self.stream.write(data) == len(data), "short_write")
        return len(data)


def _archive(repo, entries, selected, stream=None):
    sink = _Sink(stream)
    with tarfile.open(fileobj=sink, mode="w:", format=tarfile.PAX_FORMAT) as archive:
        for name, mode, base in _blobs(repo, entries):
            data = selected.get(name, base)
            _require(name not in selected or data != base, "unchanged_file")
            info = tarfile.TarInfo(name)
            info.mode, info.size = mode, len(data)
            archive.addfile(info, io.BytesIO(data))
    return dict(artifactSha256=sink.digest.hexdigest(), artifactBytes=sink.length)


def _cleanup(folder, temp, created):
    try:
        if os.path.samestat(created, os.stat(temp, dir_fd=folder, follow_symlinks=False)):
            os.unlink(temp, dir_fd=folder)
    except FileNotFoundError:
        pass


def snapshot(repo, head, files, out, *, expected=None):
    """Review first. Publish only the exact reviewed artifact, without replacing anything."""
    _require(expected is None or re.fullmatch("[0-9a-f]{64}", expected), "invalid_scope")
    args = repo, head, files, out
    scope, entries, selected = _inputs(*args)
    artifact = _archive(repo, entries, selected)
    _require(_inputs(*args)[0] == scope, "changed_inputs")
    review = dict(scope, **artifact)
    proposal = dict(scope=review, scopeSha256=_sha(canonical(review)))
    if expected is None:
        return proposal
    _require(expected == proposal["scopeSha256"], "different_proposal")

    with ExitStack() as stack:
        folder = os.open(out.parent, DIRECTORY)
        stack.callback(os.close, folder)
        _require(identity_of(out.parent, os.fstat(folder)) == scope["parent"], "changed_parent")
        temp = ".whitewh-" + secrets.token_hex(16)
        fd = os.open(temp, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=folder)
        stack.callback(_cleanup, folder, temp, os.fstat(fd))
        stream = stack.enter_context(os.fdopen(fd, "w+b"))
        _require(_archive(repo, entries, selected, stream) == artifact, "changed_archive")
        stream.flush()
        os.fsync(fd)
        written = _stamp(os.fstat(fd))
        stream.seek(0)
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
            _require(stream.tell() <= MAX_ARCHIVE, "archive_limit")
        _require(stream.tell() == artifact["artifactBytes"]
                 and digest.hexdigest() == artifact["artifactSha256"], "changed_archive")
        _require(_inputs(*args)[0] == scope, "changed_inputs")
        info = os.stat(temp, dir_fd=folder, follow_symlinks=False)
        _require(written == _stamp(os.fstat(fd)) == _stamp(info), "changed_archive")
        os.link(temp, out.name, src_dir_fd=folder, dst_dir_fd=folder, follow_symlinks=False)
        os.fsync(folder)
    return proposal


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="action", required=True)
    for name in ("plan", "write"):
        cmd = commands.add_parser(name, allow_abbrev=False)
        cmd.add_argument("--repo", type=Path, required=True)
        cmd.add_argument("--head", required=True)
        cmd.add_argument("--file", dest="files", action="append", required=True)
        cmd.add_argument("--out", type=Path, required=True)
        if name == "write":
            cmd.add_argument("--scope", required=True)
    args = parser.parse_args(argv)
    try:
        result = snapshot(args.repo, args.head, args.files, args.out, expected=getattr(args, "scope", None))
    except ReviewError as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    except (OSError, ValueError, RuntimeError, EOFError, tarfile.TarError):
        print('{"error":"snapshot_unavailable"}', file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
