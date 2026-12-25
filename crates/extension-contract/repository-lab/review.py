"""One fixed synthetic source. Return review bytes only on a fresh success."""

import fcntl
import json
import os
import re
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

from tuf.api import exceptions
from tuf.ngclient import Updater, UpdaterConfig

from editions import MAX_EDITION_BYTES, tool_path, verify_edition
from loopback import LocalFetcher

TARGET = "orbit/catalog.json"


class Refused(Exception):
    """The stage where a rehearsal stopped. Never retry by changing trust."""


def _last(path: Path, identity: str) -> tuple[int, str]:
    # Only the last accepted edition number and digest survive a restart.
    # An expired edition must not block a later release or erase the floor.
    try:
        with path.open("rb") as stream:
            data = stream.read(513)
    except FileNotFoundError:
        if (path.parent / "metadata").exists():
            raise Refused("history") from None
        return 0, ""
    try:
        row = json.loads(data)
        if len(data) <= 512 and isinstance(row, dict) and set(row) == {"source", "sequence", "sha256"}:
            if row["source"] != identity:
                raise Refused("source")
            n, digest = row["sequence"], row["sha256"]
            if type(n) is int and n == 0 and digest == "":
                return 0, ""
            if (type(n) is int and 0 < n <= 0xFFFFFFFF
                    and isinstance(digest, str) and re.fullmatch("[0-9a-f]{64}", digest)):
                return n, digest
    except ValueError:
        pass
    raise Refused("history")


def _record(path: Path, identity: str, sequence: int, digest: str) -> None:
    with TemporaryDirectory(dir=path.parent) as staging:
        pending = Path(staging) / path.name
        pending.write_text(json.dumps({"source": identity, "sequence": sequence, "sha256": digest}))
        os.replace(pending, path)


def refresh(home: Path, origin: str, bootstrap: bytes, publisher_key: str) -> bytes:
    """The caller supplies a private test home and two independent anchors."""
    # The file lock protects the TUF cache as well as the edition checkpoint.
    with (home / "writer.lock").open("a+b") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise Refused("busy") from exc
        identity = sha256(bootstrap).hexdigest() + ":" + publisher_key
        receipt = home / "last.json"
        floor, previous = _last(receipt, identity)
        if not receipt.exists():
            _record(receipt, identity, 0, "")
        metadata = home / "metadata"
        metadata.mkdir(mode=0o700, exist_ok=True)
        stage = "metadata"
        try:
            # Always start at the independent bootstrap. The library replays
            # intermediate roots from its own cache before trying the mirror.
            client = Updater(
                str(metadata), origin + "/metadata/",
                target_base_url=origin + "/targets/",
                fetcher=LocalFetcher(origin),
                bootstrap=bootstrap,
                config=UpdaterConfig(
                    max_root_rotations=8, max_delegations=4,
                    root_max_length=32 << 10, timestamp_max_length=8 << 10,
                    snapshot_max_length=32 << 10, targets_max_length=64 << 10,
                ),
            )
            client.refresh()
            target = client.get_targetinfo(TARGET)
            if target is None:
                raise Refused("delegation")
            if (target.path != TARGET or not 0 < target.length <= MAX_EDITION_BYTES
                    or set(target.hashes) != {"sha256"}):
                raise Refused("limits")
            stage = "download"
            with TemporaryDirectory(dir=home) as staging:
                path = Path(staging) / "candidate.json"
                client.download_target(target, filepath=str(path))
                payload = path.read_bytes()
                digest = sha256(payload).hexdigest()
                # Revalidate even an unchanged file. Reissuing the same
                # sequence with different bytes is a conflicting publication.
                stage = "publisher"
                summary = verify_edition(
                    tool_path(), payload, "orbit", publisher_key,
                    floor, previous,
                )
                if digest == previous:
                    return payload
                stage = "commit"
                _record(receipt, identity, summary["sequence"], digest)
                return payload
        except (exceptions.RepositoryError, exceptions.DownloadError, ValueError, OSError) as exc:
            raise Refused(stage) from exc
