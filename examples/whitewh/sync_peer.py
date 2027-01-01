"""Approve one WhiteWh working file for export or exclusive creation on this computer."""

import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    import control
    import workspace
    from control import canonical, digest, encode, require
    from source_archive import repository
finally:
    sys.path.pop(0)


LIMIT = 512 << 20
BLOCK = 1 << 20
FRAME = 32768


def runtime():
    return digest(encode([digest(Path(p).read_bytes()) for p in (__file__, workspace.__file__)]))


def validate_path(path):
    parts = path.split("/")
    require(0 < len(path) <= 512 and len(parts) <= 16 and all(
        re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._ -]{0,119}", part)
        and not part.endswith((".", " ")) and ".." not in part for part in parts), "invalid_file")
    return parts


def _identity(info):
    require(info.st_uid == os.geteuid() and not info.st_mode & 0o022, "unsafe_directory")
    return [info.st_dev, info.st_ino]


@contextmanager
def parent(repo, path):
    parts = validate_path(path)
    with ExitStack() as stack:
        folder = None
        pins = []
        for name in (repo, *parts[:-1]):
            folder = os.open(name, workspace.DIRECTORY, dir_fd=folder)
            stack.callback(os.close, folder)
            require(name == repo or not workspace._exists(".git", folder), "nested_checkout")
            pins.append(_identity(os.fstat(folder)))
        yield folder, parts[-1], pins


def checkout(repo):
    admin = workspace._checkout(repo)
    _, identity = repository(repo)
    head = workspace.git(repo, "rev-parse", "--verify", "HEAD").strip().decode("ascii")
    require(re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", head)
            and workspace.git(repo, "cat-file", "-t", head) == b"commit\n", "invalid_commit")
    return dict(repo=str(repo), expected_directory=_identity(repo.lstat()), repository=identity,
                admin=admin, head=head)


def transfer(reader, size, writer=None):
    """Read precisely the pinned length. The caller also checks the next frame or EOF."""
    require(type(size) is int and 0 <= size <= LIMIT, "file_limit")
    checksum = hashlib.sha256()
    while size:
        block = reader.read(min(size, BLOCK))
        require(block, "short_transfer")
        size -= len(block)
        checksum.update(block)
        if writer is not None:
            require(writer.write(block) == len(block), "short_write")
    return checksum.hexdigest()


def _read_file(folder, leaf, copy=None):
    info = os.stat(leaf, dir_fd=folder, follow_symlinks=False)
    before = workspace._stamp(info)
    require(info.st_uid == os.geteuid() and not info.st_mode & 0o7022, "unsafe_source")
    fd = os.open(leaf, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=folder)
    with os.fdopen(fd, "rb") as stream:
        require(workspace._stamp(os.fstat(fd)) == before, "changed_source")
        sha = transfer(stream, info.st_size, copy)
        require(not stream.read(1) and workspace._stamp(os.fstat(fd)) == before
                and workspace._stamp(os.stat(leaf, dir_fd=folder, follow_symlinks=False)) == before,
                "changed_source")
    return dict(identity=digest(encode(before)), bytes=info.st_size, sha256=sha)


def inspect(repo, path, operation, copy=None):
    area = checkout(repo)
    with parent(repo, path) as (folder, leaf, pins):
        require(pins[0] == area["expected_directory"], "changed_checkout")
        result = dict(area, path=path, operation=operation, parents=pins)
        if operation == "read":
            result.update(_read_file(folder, leaf, copy))
        else:
            require(operation == "create" and not workspace._exists(leaf, folder), "destination_exists")
            # Include staged deletions and case aliases of a deleted file on macOS.
            require(not workspace.git(repo, "ls-files", "-z", "--cached", "--with-tree=" + area["head"],
                                      "--", ":(literal,icase)" + path),
                    "tracked_destination")
    require(checkout(repo) == area, "changed_checkout")
    return result


def recheck_source(area):
    """Only frozen bytes travel. Detect edits during the handshake or transfer too."""
    repo = Path(area["repo"])
    require(all(v == area[k] for k, v in checkout(repo).items()), "changed_checkout")
    with parent(repo, area["path"]) as (folder, leaf, pins):
        stamp = workspace._stamp(os.stat(leaf, dir_fd=folder, follow_symlinks=False))
        require(pins == area["parents"] and area["identity"] == digest(encode(stamp)), "changed_source")


def transmit(writer, copy, content):
    copy.seek(0)
    require(transfer(copy, content["bytes"], writer) == content["sha256"] and not copy.read(1), "changed_copy")
    writer.flush()


def _index_stamp(index, admin):
    """Use the worktree's own index, including when it does not yet exist."""
    directory = index.parent
    require(index.is_absolute() and index.name == "index" and directory.resolve(strict=True) == directory
            and workspace.identity_of(directory, directory.stat()) == admin, "changed_checkout")
    try:
        stamp = workspace._stamp(index.lstat())
    except FileNotFoundError:
        stamp = None
    require(not workspace._exists(directory / "index.lock"), "busy_index")
    return stamp


@contextmanager
def receive(reader, area, content):
    """Stage in the pinned parent. Only publish after the caller validates the protocol."""
    repo = Path(area["repo"])
    with parent(repo, area["path"]) as (folder, leaf, pins), ExitStack() as stack:
        require(pins == area["parents"] and area["operation"] == "create", "changed_parent")
        temp = ".whitewh-" + secrets.token_hex(16)
        fd = os.open(temp, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=folder)
        created = os.fstat(fd)
        stack.callback(workspace._cleanup, folder, temp, created)
        output = stack.enter_context(os.fdopen(fd, "w+b"))
        size, expected = content["bytes"], content["sha256"]
        require(transfer(reader, size, output) == expected, "wrong_payload")
        output.flush()
        os.fsync(fd)
        output.seek(0)
        before = workspace._stamp(os.fstat(fd))
        require(transfer(output, size) == expected and not output.read(1), "changed_copy")
        yield
        # Pin the index only across the last membership check. An earlier
        # unrelated edit is fine if the destination is still untracked.
        raw = workspace.git(repo, "rev-parse", "--path-format=absolute", "--git-path", "index")
        index = Path(os.fsdecode(raw.removesuffix(b"\n")))
        prior = _index_stamp(index, area["admin"])
        require(inspect(repo, area["path"], "create") == area, "changed_working_file")
        require(_index_stamp(index, area["admin"]) == prior, "changed_index")
        # Git may have taken time. A held descriptor can still refer to a
        # directory someone moved away while Git checked the destination.
        with parent(repo, area["path"]) as (current, _, fresh):
            require(fresh == pins and os.path.samestat(os.fstat(folder), os.fstat(current)), "changed_parent")
            require(workspace._stamp(os.fstat(fd)) == before ==
                    workspace._stamp(os.stat(temp, dir_fd=current, follow_symlinks=False)), "changed_copy")
            os.link(temp, leaf, src_dir_fd=current, dst_dir_fd=current, follow_symlinks=False)
        workspace._cleanup(folder, temp, created)
        os.fsync(folder)
        require(os.path.samestat(created, os.stat(leaf, dir_fd=folder, follow_symlinks=False)), "changed_copy")
        readback = inspect(repo, area["path"], "read")
        require(all(readback[k] == v for k, v in area.items() if k != "operation")
                and readback["sha256"] == expected and readback["bytes"] == size, "changed_copy")


def receipt(offer, approved):
    return dict(request=offer["request"], scopeSha256=approved, offerSha256=digest(encode(offer)),
                **offer["content"])


def _record(store, name, data):
    raw = encode(data)
    require(len(raw) < FRAME, "large_record")
    with ExitStack() as stack:
        folder = os.open(store, workspace.DIRECTORY)
        stack.callback(os.close, folder)
        fd = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=folder)
        with os.fdopen(fd, "wb") as stream:
            require(stream.write(raw) == len(raw), "short_write")
            stream.flush()
            os.fsync(fd)
        os.fsync(folder)


def prepare(args):
    """One private directory per request. Never recycle an offer or its evidence."""
    store = canonical(args.store, new=True)
    control.private(store.parent)
    control.outside_checkout(store)
    require(control.session_host._id(args.machine) and control.session_host._id(args.generation)
            and re.fullmatch("[0-9a-f]{32}", args.request)
            and time.time() < args.expires <= time.time() + 86400, "invalid_offer")
    area = inspect(canonical(args.repo), args.read or args.create, "read" if args.read else "create")
    require(area["head"] == args.head, "wrong_head")
    if args.read:
        require(args.sha256 is None and args.bytes is None, "unexpected_content")
        content = dict(sha256=area["sha256"], bytes=area["bytes"])
    else:
        require(re.fullmatch("[0-9a-f]{64}", args.sha256 or "") and args.bytes is not None
                and 0 <= args.bytes <= LIMIT, "invalid_content")
        content = dict(sha256=args.sha256, bytes=args.bytes)
    store.mkdir(mode=0o700)
    offer = dict(version=1, machine=args.machine, generation=args.generation, request=args.request,
                 expires=args.expires, area=area, store=str(store), directory=_identity(store.stat()),
                 runtime=runtime(), content=content)
    _record(store, "offer", offer)
    fd = os.open(store.parent, workspace.DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    return offer


def _offer(store):
    control.private(store)
    control.outside_checkout(store)
    raw = control.read(store / "offer", FRAME)
    offer = json.loads(raw)
    require(encode(offer) == raw and offer["store"] == str(store)
            and offer["directory"] == _identity(store.stat()) and offer["runtime"] == runtime(), "changed_offer")
    return offer


def frame(reader):
    raw = reader.readline(FRAME + 1)
    require(raw.endswith(b"\n") and len(raw) <= FRAME, "invalid_frame")
    item = json.loads(raw)
    require(type(item) is dict and encode(item) + b"\n" == raw, "invalid_frame")
    return item


def emit(writer, item):
    raw = encode(item) + b"\n"
    require(len(raw) <= FRAME and writer.write(raw) == len(raw), "invalid_frame")
    writer.flush()


@contextmanager
def timeout(seconds):
    def expired(*_):
        raise TimeoutError

    require(seconds > 0, "expired")
    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.setitimer(signal.ITIMER_REAL, seconds)
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


def serve(store, reader, writer):
    offer = _offer(store)
    area, content = offer["area"], offer["content"]
    emit(writer, offer)
    command = frame(reader)
    if command == {"op": "status"}:
        # Only a persisted, complete publication counts. Never infer success from a file.
        if not workspace._exists(store / "receipt"):
            emit(writer, dict(status="unknown"))
            return
        evidence = control.read(store / "receipt", FRAME)
        require(evidence == control.read(store / "intent", FRAME), "unknown")
        emit(writer, json.loads(evidence))
        return
    require(command in ({"op": "plan"}, {"op": "stage"}) and not workspace._exists(store / "intent")
            and time.time() < offer["expires"], "spent_or_expired")
    with ExitStack() as stack:
        freeze = command["op"] == "stage" and area["operation"] == "read"
        copy = stack.enter_context(tempfile.TemporaryFile(dir="/tmp")) if freeze else None
        fresh = inspect(Path(area["repo"]), area["path"], area["operation"], copy)
        require(encode(fresh) == encode(area), "changed_working_file")
        emit(writer, dict(ready=digest(encode(offer))))
        if command["op"] == "plan":
            return
        action = frame(reader)
        approved = action["scopeSha256"]
        proof = receipt(offer, approved)
        require(re.fullmatch("[0-9a-f]{64}", approved)
                and encode(action) == encode(dict(op="send", **proof))
                and _offer(store) == offer and time.time() < offer["expires"], "changed_offer")
        _record(store, "intent", proof)
        if copy is not None:
            recheck_source(area)
            transmit(writer, copy, content)
            recheck_source(area)
        else:
            with receive(reader, area, content):
                require(frame(reader) == {"op": "publish"} and _offer(store) == offer
                        and time.time() < offer["expires"], "missing_confirmation")
            _record(store, "receipt", proof)
        emit(writer, proof)


def parse(argv):
    parser = control.Parser(description=__doc__, allow_abbrev=False)
    actions = parser.add_subparsers(dest="action", required=True)
    for name in ("inspect", "prepare", "serve"):
        cmd = actions.add_parser(name, allow_abbrev=False)
        if name != "inspect":
            cmd.add_argument("--store", required=True)
        if name != "serve":
            cmd.add_argument("--repo", required=True)
            group = cmd.add_mutually_exclusive_group(required=name == "prepare")
            group.add_argument("--read")
            group.add_argument("--create")
        if name == "prepare":
            for key in ("machine", "generation", "request", "head"):
                cmd.add_argument("--" + key, required=True)
            cmd.add_argument("--expires", required=True, type=int)
            cmd.add_argument("--sha256")
            cmd.add_argument("--bytes", type=int)
    return parser.parse_args(argv)


def main(argv=None):
    try:
        args = parse(argv)
        if args.action == "serve":
            require(not sys.stdin.isatty() and not sys.stdout.isatty(), "private_pipes_required")
            with timeout(600):
                serve(canonical(args.store), sys.stdin.buffer, sys.stdout.buffer)
            return 0
        if args.action == "prepare":
            result = prepare(args)
        else:
            repo = canonical(args.repo)
            path = args.read or args.create
            result = inspect(repo, path, "read" if args.read else "create") if path else checkout(repo)
        print(encode(result).decode("ascii"))
        return 0
    except (control.Refused, workspace.ReviewError) as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
    except (OSError, ValueError, RuntimeError, TypeError, KeyError, EOFError):
        print('{"error":"inspect_original_request"}', file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
