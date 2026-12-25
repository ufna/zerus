"""Synthetic, in-memory signers for the offline repository lab."""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory, TemporaryFile
import time

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


MAX_EDITION_BYTES = 256 << 10
_MAX_SEQUENCE = (1 << 32) - 1
_DAY = 86400


def tool_path() -> Path:
    """Locate the prebuilt contract example without searching PATH or invoking Cargo."""
    target = os.environ.get("CARGO_TARGET_DIR")
    root = Path(target) if target else Path(__file__).resolve().parents[1] / "target"
    return root.resolve() / "debug" / "examples" / ("catalog.exe" if os.name == "nt" else "catalog")


def _catalog(tool: Path, *args: str | Path) -> bytes:
    # Keep binary signing bytes intact. Read at most one excess byte and
    # never forward subprocess diagnostics or file paths to the caller.
    try:
        with TemporaryFile() as output:
            subprocess.run(
                [tool.resolve(), *args], stdin=subprocess.DEVNULL, stdout=output,
                stderr=subprocess.DEVNULL, check=True, timeout=10,
            )
            output.seek(0)
            data = output.read(MAX_EDITION_BYTES + 1)
    except (OSError, subprocess.SubprocessError):
        raise ValueError("Catalog operation failed") from None
    if not data or len(data) > MAX_EDITION_BYTES:
        raise ValueError("Invalid catalog output size")
    return data


class Publisher:
    """A disposable lab publisher. The private key never leaves this process."""

    def __init__(self) -> None:
        self._signer = Ed25519PrivateKey.generate()

    @property
    def key(self) -> str:
        return self._signer.public_key().public_bytes_raw().hex()

    def issue(
        self, tool: Path, sequence: int, *, namespace: str = "orbit",
        expired: bool = False, successor: Publisher | None = None,
    ) -> bytes:
        if type(sequence) is not int or not 1 <= sequence <= _MAX_SEQUENCE:
            raise ValueError("Invalid edition sequence")
        if not isinstance(namespace, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,39}", namespace):
            raise ValueError("Invalid catalog namespace")

        # The author guide's single Overview counter. Only the version
        # changes between editions from the same namespace.
        manifest = {
            "schema": 1, "id": f"{namespace}.active", "version": f"0.1.{sequence}",
            "requires": {"extensions": 1, "features": ["overview.metric/1", "overview.active/1"]},
            "contributes": [{
                "id": "active", "slot": "overview.metric/1",
                "query": "overview.active/1", "scope": "selection",
            }],
            "permissions": ["overview.active.read/1"],
        }
        issued = int(time.time()) - (2 * _DAY if expired else 60)
        with TemporaryDirectory(prefix="zerus-lab-issue-") as directory:
            package = Path(directory) / "counter.json"
            source = Path(directory) / "catalog.json"
            package.write_bytes(json.dumps(manifest).encode())
            source.write_bytes(_catalog(tool, "build", namespace, package))
            args = (source, self.key, str(sequence), str(issued), str(issued + _DAY))
            proof = [successor.key] if successor is not None else []
            message = _catalog(tool, "edition-payload", *args, *proof)
            signature = self._signer.sign(message).hex()
            if successor is not None:
                proof.append(successor._signer.sign(message).hex())
            return _catalog(tool, "edition-seal", *args, signature, *proof)


def verify_edition(
    tool: Path, payload: bytes, namespace: str, key: str, floor: int = 0, digest: str = "",
) -> dict:
    """Let the shared Rust validator check the original bytes against the previous target."""
    if not isinstance(payload, bytes) or not 0 < len(payload) <= MAX_EDITION_BYTES:
        raise ValueError("Invalid edition size")
    if type(floor) is not int or not 0 <= floor <= _MAX_SEQUENCE:
        raise ValueError("Invalid sequence floor")
    if bool(floor) != bool(digest):
        raise ValueError("Incomplete checkpoint")
    checkpoint = [str(floor), digest] if floor else []
    with TemporaryDirectory(prefix="zerus-lab-verify-") as directory:
        signed = Path(directory) / "signed.json"
        signed.write_bytes(payload)
        return json.loads(_catalog(tool, "verify-target", signed, namespace, key, *checkpoint))
