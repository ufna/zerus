"""Private Linux asset packs for a reviewed WhiteWh runner job."""

from contextlib import ExitStack, contextmanager
import hashlib
from itertools import islice
import json
import os
from pathlib import Path
import re
import stat
import sys

if sys.platform == "linux":
    import fcntl

from source_archive import ReviewError, _read, _require, _sha, canonical


INDEX = ".whitewh-assets"
MAX_FILES = 32
MAX_BYTES = 512 << 20
MAX_INDEX = 8192
BLOCK = 1 << 20


def _stamp(info):
    return (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def _open(stack, parent, name, flags):
    fd = os.open(name, flags | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


@contextmanager
def _file(parent, name):
    info = os.stat(name, dir_fd=parent, follow_symlinks=False)
    _require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
             and info.st_nlink == 1 and not info.st_mode & 0o7133, "unsafe_asset")
    with ExitStack() as stack:
        fd = _open(stack, parent, name, os.O_RDONLY)
        _require(_stamp(os.fstat(fd)) == _stamp(info), "changed_assets")
        yield fd, info
        _require(_stamp(os.fstat(fd)) == _stamp(info), "changed_assets")


def _paths(directory):
    with _file(directory, INDEX) as (fd, info):
        _require(0 < info.st_size <= MAX_INDEX, "invalid_asset_index")
        raw = os.read(fd, MAX_INDEX + 1)
        _require(len(raw) == info.st_size and raw.endswith(b"\n"), "invalid_asset_index")
        paths = raw[:-1].decode("ascii").split("\n")
    return _children(paths), _stamp(info)


def _children(paths, *, shared=False):
    _require(1 <= len(paths) <= MAX_FILES and len(paths) == len(set(paths)), "invalid_asset_index")
    children = {"": {INDEX}}
    for path in paths:
        parts = path.split("/")
        _require(len(path) <= (240 if shared else 160) and len(parts) <= (8 if shared else 4) and all(
            re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,79}", part) and ".." not in part
            for part in parts), "invalid_asset_path")
        for i, part in enumerate(parts):
            children.setdefault("/".join(parts[:i]), set()).add(part)
    _require(not (children.keys() & set(paths)), "invalid_asset_path")
    return children


def _working_set(path):
    """Only paths relative to the runner's pinned checkout. No extra roots in the file."""
    def unique(pairs):
        _require(len(pairs) == len(dict(pairs)), "invalid_working_set")
        return dict(pairs)

    try:
        info, parent = path.lstat(), path.parent.lstat()
        _require(path.resolve(strict=True) == path and stat.S_ISREG(info.st_mode)
                 and all(item.st_uid == os.geteuid() and not item.st_mode & 0o077 for item in (info, parent))
                 and not any(os.path.lexists(p / ".git") for p in path.parents), "private_selection_required")
        raw = _read(path, 16384, info)
        data = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
        _require(type(data) is dict and set(data) == {"format", "sources", "assets"}
                 and data["format"] == "whitewh.working-set/1"
                 and all(type(data[k]) is list and 1 <= len(data[k]) <= MAX_FILES
                         and all(type(p) is str for p in data[k]) for k in ("sources", "assets")),
                 "invalid_working_set")
        sources = [name.removesuffix("/") for name in data["sources"]]
        _children(sources, shared=True)
        _children(data["assets"], shared=True)
        paths = [name.casefold() for name in sources + data["assets"]]
        _require(all(not p.endswith(".") and not any(
            i != j and (p == q or p.startswith(q + "/")) for j, q in enumerate(paths))
            for i, p in enumerate(paths)), "overlapping_paths")
        return dict(data, identity=_sha(canonical([str(path), _stamp(info), _sha(raw)])))
    except (OSError, UnicodeError, ValueError, RecursionError):
        raise ReviewError("invalid_working_set") from None


def selection(job, operator):
    """Distinguish a private pack directory from a private file selecting shared assets."""
    root = job.assets
    if root is None:
        return None
    _require(isinstance(root, Path) and root.is_absolute() and root.anchor == "/" and 2 <= len(root.parts) <= 32
             and ".." not in root.parts and ".git" not in root.parts
             and all(not root.is_relative_to(path) and not path.is_relative_to(root)
                     for path in (job.repo, operator, job.recipe, job.pool) if path is not None),
             "external_assets_required")
    try:
        if stat.S_ISDIR(root.lstat().st_mode):
            return None
    except OSError:
        raise ReviewError("invalid_asset_pack") from None
    _require(job.full is False and job.base is not None, "affected_build_required")
    return _working_set(root)


def _inventory(root, consume=None, *, choice=None, repo=None):
    """Private packs must be complete. In a checkout never enumerate siblings."""
    stamps, total = {}, 0
    shared = choice is not None

    def visit(directory, prefix):
        nonlocal total
        info = os.fstat(directory)
        _require(info.st_uid == os.geteuid() and not info.st_mode & (0o022 if prefix or shared else 0o077),
                 "unsafe_asset_directory")
        # A concurrent editor can create an unrelated sibling in a shared folder.
        stamps[prefix] = _stamp(info)[:3] if shared else _stamp(info)
        expected = children[prefix]
        if shared:
            if prefix:
                try:
                    os.stat(".git", dir_fd=directory, follow_symlinks=False)
                except FileNotFoundError:
                    pass
                else:
                    raise ReviewError("nested_checkout")
        else:
            with os.scandir(directory) as entries:
                names = [e.name for e in islice(entries, len(expected) + 1)]
            _require(len(names) == len(expected) and set(names) == expected, "asset_membership")
        for name in sorted(expected - {INDEX}):
            path = prefix + "/" + name if prefix else name
            if path in children:
                with ExitStack() as stack:
                    child = _open(stack, directory, name, os.O_RDONLY | os.O_DIRECTORY)
                    visit(child, path)
                continue
            with _file(directory, name) as (fd, item):
                stamps[path] = _stamp(item)
                total += item.st_size
                _require(0 < item.st_size and total <= MAX_BYTES, "asset_limit")
                if consume:
                    consume(path, fd, item.st_size)
        if not shared:
            _require(_stamp(os.fstat(directory)) == stamps[prefix], "changed_assets")

    try:
        with ExitStack() as stack:
            directory = None
            if shared:
                _require(repo and repo.is_absolute() and repo.anchor == "/" and ".." not in repo.parts
                         and len(repo.parts) <= 64 and _working_set(root) == choice, "changed_assets")
                stamps[INDEX] = [str(repo), choice["identity"]]
            for part in (repo if shared else root).parts:
                directory = _open(stack, directory, part, os.O_RDONLY | os.O_DIRECTORY)
                if shared:
                    continue
                try:
                    os.stat(".git", dir_fd=directory, follow_symlinks=False)
                except FileNotFoundError:
                    continue
                raise ReviewError("external_assets_required")
            if shared:
                children = _children(choice["assets"], shared=True)
            else:
                children, stamps[INDEX] = _paths(directory)
            visit(directory, "")
        return _sha(canonical([str(root), stamps]))
    except (OSError, UnicodeError):
        raise ReviewError("invalid_asset_pack") from None


def check(root, approved, repo=None):
    """Revalidate all host identities and membership without rereading large assets."""
    choice = _working_set(root) if "workingSetSha256" in approved else None
    _require((not choice or approved["workingSetSha256"] == choice["identity"])
             and _inventory(root, choice=choice, repo=repo) == approved["identity"], "changed_assets")


def review(job, operator, stack=None):
    """Stream once. Stage immutable copies only for an actual run, owned by its exit stack."""
    root = job.assets
    _require(sys.platform == "linux" and hasattr(os, "memfd_create") and hasattr(fcntl, "F_ADD_SEALS"),
             "unsupported_assets")
    choice = selection(job, operator)
    files, handles = [], {}

    def capture(name, fd, size):
        if stack is not None:
            copy = os.memfd_create("whitewh-asset", os.MFD_CLOEXEC | os.MFD_ALLOW_SEALING)
            stack.callback(os.close, copy)
        digest, left = hashlib.sha256(), size
        while left:
            chunk = os.read(fd, min(BLOCK, left))
            _require(chunk, "changed_assets")
            digest.update(chunk)
            left -= len(chunk)
            if stack is not None:
                _require(os.write(copy, chunk) == len(chunk), "asset_copy_failed")
        if stack is not None:
            os.fchmod(copy, 0o400)
            seals = fcntl.F_SEAL_SEAL | fcntl.F_SEAL_WRITE | fcntl.F_SEAL_GROW | fcntl.F_SEAL_SHRINK
            fcntl.fcntl(copy, fcntl.F_ADD_SEALS, seals)
            _require(fcntl.fcntl(copy, fcntl.F_GET_SEALS) & seals == seals and os.fstat(copy).st_size == size,
                     "asset_copy_failed")
            handles[name] = copy
        files.append(dict(path=name, bytes=size, sha256=digest.hexdigest()))

    # Check types, complete membership and total size before allocating any copies.
    identity = _inventory(root, choice=choice, repo=job.repo)
    _require(_inventory(root, capture, choice=choice, repo=job.repo) == identity, "changed_assets")
    manifest = dict(identity=identity, files=files, bytes=sum(f["bytes"] for f in files),
                    manifestSha256=_sha(canonical(files)))
    if choice:
        manifest["workingSetSha256"] = choice["identity"]
    check(root, manifest, job.repo)
    return manifest, handles
