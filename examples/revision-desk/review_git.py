"""Build complete, small review packets from a trusted local Git repository."""

import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import subprocess
import time


class ReviewError(Exception):
    """Only stable error codes cross the companion's command boundary."""


_GIT = (
    "/usr/bin/git", "--no-pager", "--no-optional-locks", "--no-replace-objects",
    "-c", "core.hooksPath=/dev/null", "-c", "hook.reference-transaction.enabled=false",
    "-c", "core.fsmonitor=false",
)
_ENV = {
    "PATH": "/usr/bin:/bin", "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0",
    "GIT_NO_LAZY_FETCH": "1", "GIT_ALLOW_PROTOCOL": "",
}


def git(repo, *args, data=b"", limit=65536, timeout=5, verify_base=None,
        verify_prepared=None) -> bytes:
    """Run fixed plumbing commands, never arguments supplied by a CLI caller."""
    if args[0] == "update-ref":
        check_update_hooks(repo)
    return run_bounded(repo, [*_GIT, *args], _ENV, data, limit, timeout, verify_base,
                       verify_prepared)


def check_update_hooks(repo) -> None:
    # Older Git may lack the per-event switch. hooksPath alone does not
    # suppress commands registered in config, including conditional imports.
    keys = git(repo, "config", "--includes", "--list", "--name-only", "-z")
    if any(k.startswith(b"hook.") and k.endswith(b".event") for k in keys.split(b"\0")):
        raise ReviewError("git_failed")


def run_bounded(repo, command, env, data, limit, timeout, verify_base=None,
                verify_prepared=None) -> bytes:
    """Pump both pipes under one deadline and discard all child diagnostics."""
    deadline = time.monotonic() + timeout
    result = bytearray()
    data = memoryview(data)
    waiting = verify_base is not None or verify_prepared is not None
    verification_error = None
    try:
        with subprocess.Popen(
            command, cwd=repo, env=env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        ) as process, selectors.DefaultSelector() as streams:
            try:
                streams.register(process.stdout, selectors.EVENT_READ)
                if data:
                    streams.register(process.stdin, selectors.EVENT_WRITE)
                else:
                    process.stdin.close()
                while streams.get_map():
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        raise ReviewError("git_timeout")
                    for key, event in streams.select(remaining):
                        if event == selectors.EVENT_WRITE:
                            # A single write of at most POSIX PIPE_BUF cannot block.
                            data = data[os.write(key.fd, data[:512]):]
                            if not data:
                                streams.unregister(key.fd)
                                if not waiting:
                                    process.stdin.close()
                        else:
                            chunk = os.read(key.fd, min(65536, limit + 1 - len(result)))
                            if not chunk:
                                streams.unregister(key.fd)
                            result.extend(chunk)
                            if len(result) > limit:
                                raise ReviewError("git_output_limit")
                            if waiting and result == b"start: ok\nprepare: ok\n":
                                # Git's no-deref verify can still accept a symbolic
                                # base pointing at the expected object. Check its
                                # type while Git holds both reference locks.
                                direct = True
                                if verify_base is not None:
                                    ref, expected = verify_base
                                    try:
                                        direct = _base(repo, ref) == expected
                                    except ReviewError:
                                        direct = False
                                if direct and verify_prepared is not None:
                                    # Trusted caller check under Git's prepared ref
                                    # locks. Failed checks abort before surfacing
                                    # their error, releasing the prepared locks.
                                    try:
                                        direct = verify_prepared() is True
                                    except Exception as error:
                                        verification_error = error
                                        direct = False
                                waiting = False
                                data = memoryview(b"commit\n" if direct else b"abort\n")
                                streams.register(process.stdin, selectors.EVENT_WRITE)
                if process.wait(timeout=deadline - time.monotonic()):
                    raise ReviewError("git_failed")
                if verification_error is not None:
                    raise verification_error
                if (verify_base is not None or verify_prepared is not None) and result != b"start: ok\nprepare: ok\ncommit: ok\n":
                    raise ReviewError("git_failed")
            finally:
                if process.poll() is None:
                    process.kill()
    except subprocess.TimeoutExpired:
        raise ReviewError("git_timeout") from None
    except (OSError, ValueError):
        raise ReviewError("git_failed") from None
    return bytes(result)


def identity_of(directory, stamp) -> str:
    identity = os.fsencode(directory) + b"\0" + f"{stamp.st_dev}:{stamp.st_ino}".encode()
    return hashlib.sha256(identity).hexdigest()


def repository(repo) -> tuple[Path, str]:
    try:
        paths = git(repo, "rev-parse", "--path-format=absolute", "--show-toplevel",
                    "--git-common-dir")
        root, common, end = paths.split(b"\n")
        if end or Path(os.fsdecode(root)).resolve(strict=True) != repo.resolve(strict=True):
            raise ReviewError("invalid_repository")
        directory = Path(os.fsdecode(common)).resolve(strict=True)
        stamp = directory.stat()
    except (OSError, ValueError, RuntimeError):
        raise ReviewError("invalid_repository") from None
    return directory, identity_of(directory, stamp)


def _base(repo, ref):
    if len(ref) > 255 or not re.fullmatch(r"refs/heads/[A-Za-z0-9._/-]+", ref):
        raise ReviewError("invalid_ref")
    row = git(repo, "for-each-ref", "--count=1",
              "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)", "--", ref)
    fields = row.split(b"\0")
    if (len(fields) != 4 or fields[0] != ref.encode() or fields[2:] != [b"commit", b"\n"]
            or not re.fullmatch(rb"[0-9a-f]{40}|[0-9a-f]{64}", fields[1])):
        raise ReviewError("invalid_ref")
    return fields[1]


def _object(repo, oid, kind):
    # --batch exposes the exact type and size without peeling a tag or
    # applying textconv, a working-tree filter or an attribute-driven diff.
    limit = 1124 if kind == b"blob" else 256 * 1024
    response = git(repo, "cat-file", "--batch", data=oid + b"\n", limit=limit)
    header, _, payload = response.partition(b"\n")
    if not payload.endswith(b"\n") or header != b"%s %s %d" % (oid, kind, len(payload) - 1):
        raise ReviewError("invalid_commit")
    return payload[:-1]


def _commit(repo, oid, parent=None, *, first_parent=False):
    raw = _object(repo, oid, b"commit")
    header, sep, message = raw.partition(b"\n\n")
    lines = header.split(b"\n")
    tree = lines[0].removeprefix(b"tree ")
    if (not sep or not lines[0].startswith(b"tree ") or len(tree) != len(oid)
            or not re.fullmatch(rb"[0-9a-f]+", tree)):
        raise ReviewError("invalid_commit")
    if parent is not None:
        parents = [line for line in lines if line.startswith(b"parent ")]
        if (len(parents) not in ((1, 2) if first_parent else (1,))
                or parents[0] != b"parent " + parent or lines[1:1 + len(parents)] != parents
                or any(not re.fullmatch(rb"parent [0-9a-f]{%d}" % len(oid), p) for p in parents)):
            raise ReviewError("not_direct_child")
    return tree, message


def _text(raw):
    try:
        value = raw.decode("utf-8")
    except UnicodeError:
        raise ReviewError("unsafe_text") from None
    if any(not c.isprintable() and c not in "\r\n\t" for c in value):
        raise ReviewError("unsafe_text")
    return value


def _entries(repo, tree):
    if tree is None:
        return {}
    raw = _object(repo, tree, b"tree")
    entries = {}
    pos = 0
    while pos < len(raw):
        nul = raw.find(b"\0", pos)
        end = nul + 1 + len(tree) // 2
        mode, _, name = raw[pos:nul].partition(b" ")
        if nul < 0 or end > len(raw) or not name or b"/" in name or name in entries:
            raise ReviewError("unsupported_change")
        entries[name] = (mode, raw[nul + 1:end].hex().encode())
        pos = end
    return entries


def _changes(repo, before, after):
    # Compare raw changed subtrees only. Preserve modes exactly, including
    # nonstandard modes that a formatted Git diff could silently normalize.
    changes = []
    budget = 32

    def visit(prefix, old, new):
        nonlocal budget
        budget -= 1
        if budget < 0:
            raise ReviewError("packet_too_large")
        start = len(changes)
        left, right = _entries(repo, old), _entries(repo, new)
        for name in sorted(left.keys() | right.keys()):
            if left.get(name) == right.get(name):
                continue
            if (not re.fullmatch(rb"[A-Za-z0-9_.][A-Za-z0-9_.-]{0,254}", name)
                    or name.endswith(b".") or name.lower() == b".git"):
                raise ReviewError("unsafe_path")
            path = prefix + name.decode("ascii")
            a, b = left.get(name), right.get(name)
            modes = {entry[0] for entry in (a, b) if entry}
            if modes == {b"40000"}:
                visit(path + "/", a and a[1], b and b[1])
            elif modes == {b"100644"}:
                if len(changes) >= 16:
                    raise ReviewError("packet_too_large")
                changes.append({
                    "path": path,
                    "before": a and _text(_object(repo, a[1], b"blob")),
                    "after": b and _text(_object(repo, b[1], b"blob")),
                })
            else:
                raise ReviewError("unsupported_change")
        if len(changes) == start:
            raise ReviewError("unsupported_change")

    visit("", before, after)
    return sorted(changes, key=lambda change: change["path"])


def _available(repo, *trees):
    """Check both complete trees locally. Paths stay in Git, never in the request."""
    blobs = set()
    for tree in trees:
        # A tree walk reads subtrees but can list blobs absent from a partial
        # clone. Check the latter in one bounded batch with lazy fetch off.
        listing = git(repo, "ls-tree", "-r", "-z", "--full-tree", tree.decode(), limit=4 << 20)
        for entry in listing.split(b"\0"):
            if not entry:
                continue
            meta, tab, _ = entry.partition(b"\t")
            fields = meta.split()
            if (not tab or len(fields) != 3 or fields[1] != b"blob"
                    or len(fields[2]) != len(tree) or not re.fullmatch(b"[0-9a-f]+", fields[2])):
                raise ReviewError("unsupported_change")
            blobs.add(fields[2])
            if len(blobs) > 65536:
                raise ReviewError("object_limit")
    if blobs:
        types = git(repo, "cat-file", "--batch-check=%(objecttype)",
                    data=b"\n".join(sorted(blobs)) + b"\n", limit=1 << 20)
        if types != b"blob\n" * len(blobs):
            raise ReviewError("missing_object")


def packet(repo: Path, base_ref: str, candidate: str, *, reference=False, preparing=False) -> bytes:
    """Bind the whole review to pinned trees. Never switch modes implicitly."""
    _, identity = repository(repo)
    base = _base(repo, base_ref)
    if len(candidate) != len(base) or not re.fullmatch("[0-9a-f]+", candidate):
        raise ReviewError("invalid_commit")
    try:
        old, _ = _commit(repo, base)
        tree, message = _commit(repo, candidate.encode(), base, first_parent=reference and not preparing)
        if reference:
            if tree == old:
                raise ReviewError("unsupported_change")
            _available(repo, old, tree)
            if _base(repo, base_ref) != base:
                raise ReviewError("changed_base")
            doc = dict(kind="revision-desk.git-tree/1", repo=identity, ref=base_ref,
                       base=base.decode(), commit=candidate, tree=tree.decode())
            raw = json.dumps(doc, sort_keys=True, indent=2).encode("ascii") + b"\n"
            if len(raw) > 1024:
                raise ReviewError("packet_too_large")
            return raw
        document = {
            "changes": _changes(repo, old, tree),
            "message": _text(message),
            "ref": base_ref,
            "base": base.decode(),
            "commit": candidate,
            "tree": tree.decode(),
            "repo": identity,
            "v": 1,
        }
    except ReviewError as error:
        if str(error) == "git_output_limit":
            raise ReviewError("packet_too_large") from None
        raise
    result = json.dumps(document, ensure_ascii=False, indent=2)
    encoded = result.encode("utf-8") + b"\n"
    if len(encoded) > 1024:
        raise ReviewError("packet_too_large")
    return encoded
