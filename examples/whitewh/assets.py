"""Private Linux asset packs for a reviewed WhiteWh runner job."""

from contextlib import ExitStack, contextmanager
import hashlib
from itertools import islice
import os
from pathlib import Path
import re
import stat
import sys

if sys.platform == "linux":
    import fcntl

from source_archive import ReviewError, _require, _sha, canonical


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
    _require(1 <= len(paths) <= MAX_FILES and len(paths) == len(set(paths)), "invalid_asset_index")
    children = {"": {INDEX}}
    for path in paths:
        parts = path.split("/")
        _require(len(path) <= 160 and len(parts) <= 4 and all(
            re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,79}", part) and ".." not in part
            for part in parts), "invalid_asset_path")
        for i, part in enumerate(parts):
            children.setdefault("/".join(parts[:i]), set()).add(part)
    _require(not (children.keys() & set(paths)), "invalid_asset_path")
    return children, _stamp(info)


def _inventory(root, consume=None):
    """Walk only named entries relative to open directories. Refuse all extra members."""
    stamps, total = {}, 0

    def visit(directory, prefix):
        nonlocal total
        info = os.fstat(directory)
        _require(info.st_uid == os.geteuid() and not info.st_mode & (0o022 if prefix else 0o077),
                 "unsafe_asset_directory")
        stamps[prefix] = _stamp(info)
        expected = children[prefix]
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
        _require(_stamp(os.fstat(directory)) == stamps[prefix], "changed_assets")

    try:
        with ExitStack() as stack:
            directory = None
            for part in root.parts:
                directory = _open(stack, directory, part, os.O_RDONLY | os.O_DIRECTORY)
                try:
                    os.stat(".git", dir_fd=directory, follow_symlinks=False)
                except FileNotFoundError:
                    continue
                raise ReviewError("external_assets_required")
            children, stamps[INDEX] = _paths(directory)
            visit(directory, "")
        return _sha(canonical([str(root), stamps]))
    except (OSError, UnicodeError):
        raise ReviewError("invalid_asset_pack") from None


def check(root, approved):
    """Revalidate all host identities and membership without rereading large assets."""
    _require(_inventory(root) == approved["identity"], "changed_assets")


def review(job, operator, stack=None):
    """Stream once. Stage immutable copies only for an actual run, owned by its exit stack."""
    root = job.assets
    _require(sys.platform == "linux" and hasattr(os, "memfd_create") and hasattr(fcntl, "F_ADD_SEALS"),
             "unsupported_assets")
    _require(isinstance(root, Path) and root.is_absolute() and root.anchor == "/" and 2 <= len(root.parts) <= 32
             and ".." not in root.parts and ".git" not in root.parts
             and all(not root.is_relative_to(path) and not path.is_relative_to(root)
                     for path in (job.repo, operator, job.recipe, job.pool) if path is not None),
             "external_assets_required")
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
    identity = _inventory(root)
    _require(_inventory(root, capture) == identity, "changed_assets")
    manifest = dict(identity=identity, files=files, bytes=sum(f["bytes"] for f in files),
                    manifestSha256=_sha(canonical(files)))
    check(root, manifest)
    return manifest, handles
