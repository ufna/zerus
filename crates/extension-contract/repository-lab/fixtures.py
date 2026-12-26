"""Live signatures for one run or a fixed sequence of signed public test data."""

from dataclasses import dataclass
import fcntl
from hashlib import sha256
from itertools import islice
import json
import os
import stat
import time

from editions import Publisher, tool_path, verify_edition
from repository import Repository

MAX_BUNDLE = 128 << 10
LIFETIME = 12 * 60 * 60
_STAGES = ("initial.json", "updated.json", "revoked.json", "restored.json")
_ACTIONS = ("update", "revoke", "restore")


class Expired(ValueError):
    """This fixture can no longer be served."""


@dataclass(frozen=True)
class Release:
    files: dict[str, bytes]
    edition: int
    revoked: bool


class Live:
    def __init__(self, base: int = 40):
        self.base = base
        self.repo = Repository()
        self.bootstrap = self.repo.bootstrap
        self.author = Publisher()
        self.key = self.author.key
        self.payload = self.author.issue(tool_path(), base)
        self.current = Release(self.repo.publish(self.payload), base, False)

    def advance(self, command: str) -> bool:
        edition, revoked = self.current.edition, self.current.revoked
        if command == "update":
            if edition == self.base:
                self.repo.rotate_root()
            edition += 1
            self.payload = self.author.issue(tool_path(), edition)
        elif command in ("restore", "revoke"):
            revoked = command == "revoke"
        else:
            return False
        self.current = Release(self.repo.publish(self.payload, revoke=revoked), edition, revoked)
        return True


def _encode(body: dict) -> bytes:
    data = json.dumps(body, separators=(",", ":"), sort_keys=True).encode()
    return b'{"checksum":"' + sha256(data).hexdigest().encode() + b'","bundle":' + data + b'}'


def _generate(base: int = 40) -> bytes:
    # Export signed wire bytes only. No signer survives this call.
    live = Live(base)
    editions = [live.payload.hex()]
    roles = []
    for version, action in enumerate(("", *_ACTIONS), 1):
        if action:
            live.advance(action)
        files = live.current.files
        if version == 2:
            editions.append(live.payload.hex())
        roles.append({
            "timestamp": files["/metadata/timestamp.json"].hex(),
            **{name: files[f"/metadata/{version}.{name}.json"].hex()
               for name in ("snapshot", "targets", "orbit")},
        })
    return _encode({
        "schema": 1, "publisherKey": live.key, "editions": editions,
        "roots": [live.bootstrap.hex(), files["/metadata/2.root.json"].hex()],
        "roles": roles,
    })


def _decode(raw: bytes, base: int = 40) -> tuple[str, bytes, int, list[Release]]:
    try:
        body = json.loads(raw)["bundle"]
        if (
            set(body) != {"schema", "publisherKey", "editions", "roots", "roles"}
            or type(body["schema"]) is not int or body["schema"] != 1
            or len(body["roles"]) != 4 or _encode(body) != raw
        ):
            raise ValueError("Invalid bundle")
        key = body["publisherKey"]
        initial, rotated = (bytes.fromhex(value) for value in body["roots"])
        first, second = (bytes.fromhex(value) for value in body["editions"])
        # Check the window before launching the validator, so even fixtures
        # older than the edition validity period report a clear expiry.
        expires = json.loads(first)["issuedAt"] + LIFETIME
        if expires <= time.time():
            raise Expired
        for sequence, payload in [(base, first), (base + 1, second)]:
            summary = verify_edition(tool_path(), payload, "orbit", key)
            if summary["sequence"] != sequence:
                raise ValueError("Unexpected edition")

        # Reconstruct a closed set of paths. No file names or URLs are
        # accepted from the bundle. Each client verifies TUF independently.
        releases = []
        for version, roles in enumerate(body["roles"], 1):
            if set(roles) != {"timestamp", "snapshot", "targets", "orbit"}:
                raise ValueError("Unexpected metadata")
            payload = first if version == 1 else second
            files = {
                "/metadata/1.root.json": initial,
                "/metadata/timestamp.json": bytes.fromhex(roles["timestamp"]),
                f"/targets/orbit/{sha256(payload).hexdigest()}.catalog.json": payload,
            }
            if version > 1:
                files["/metadata/2.root.json"] = rotated
            for name in ("snapshot", "targets", "orbit"):
                files[f"/metadata/{version}.{name}.json"] = bytes.fromhex(roles[name])
            releases.append(Release(files, base if version == 1 else base + 1, version == 3))
        return key, initial, expires, releases
    except (TypeError, KeyError, RecursionError) as exc:
        raise ValueError("Malformed bundle") from exc


def _read(directory: int) -> tuple[int, bytes]:
    with os.scandir(directory) as entries:
        # Refuse unknown contents without listing an unbounded directory.
        (name,) = [item.name for item in islice(entries, 2)]
    index = _STAGES.index(name)
    if not stat.S_ISREG(os.stat(name, dir_fd=directory, follow_symlinks=False).st_mode):
        raise PermissionError("Expected a regular fixture")
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    try:
        info = os.fstat(fd)
        if (
            not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid()
            or stat.S_IMODE(info.st_mode) != 0o600 or info.st_nlink != 1
            or not 0 < info.st_size <= MAX_BUNDLE
        ):
            raise PermissionError("Expected a private fixture")
        raw = os.read(fd, MAX_BUNDLE + 1)
        if len(raw) != info.st_size:
            raise ValueError("Changed fixture")
        return index, raw
    finally:
        os.close(fd)


class Saved:
    """One immutable bundle. Its file name records the durable publication."""

    def __init__(self, directory: int, created: bool, base: int = 40):
        fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.directory = directory
        if created:
            raw = _generate(base)
            if len(raw) > MAX_BUNDLE:
                raise ValueError("Fixture too large")
            flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
            fd = os.open(_STAGES[0], flags, 0o600, dir_fd=directory)
            try:
                if os.write(fd, raw) != len(raw):
                    raise OSError("Incomplete fixture")
                os.fsync(fd)
            finally:
                os.close(fd)
        self.index, self.raw = _read(directory)
        self.key, self.bootstrap, self.expires, self.releases = _decode(self.raw, base)

    @property
    def current(self) -> Release:
        return self.releases[self.index]

    def advance(self, command: str) -> bool:
        if self.index >= len(_ACTIONS) or command != _ACTIONS[self.index]:
            return False
        if _read(self.directory) != (self.index, self.raw):
            raise ValueError("Changed fixture")
        os.rename(
            _STAGES[self.index], _STAGES[self.index + 1],
            src_dir_fd=self.directory, dst_dir_fd=self.directory,
        )
        self.index += 1
        return True
