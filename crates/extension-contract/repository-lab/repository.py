"""Synthetic, disposable TUF repository for local client tests."""

import re
from datetime import UTC, datetime, timedelta

from securesystemslib.signer import CryptoSigner
from tuf.api.metadata import (
    DelegatedRole,
    Delegations,
    Metadata,
    MetaFile,
    Root,
    Snapshot,
    TargetFile,
    Targets,
    Timestamp,
)


def _sign(role: Root | Targets | Snapshot | Timestamp, *signers: CryptoSigner) -> bytes:
    # Pin the wire format shared by python-tuf and rust-tuf before signing.
    role.spec_version = "1.0.0"
    metadata = Metadata(role)
    for signer in signers:
        metadata.sign(signer, append=True)
    return metadata.to_bytes()


class Repository:
    """Keep signing keys in memory and return independent HTTP file maps."""

    def __init__(self) -> None:
        self._roots: dict[str, bytes] = {}
        self._keys: dict[str, CryptoSigner] = {}
        self._delegates: dict[str, CryptoSigner] = {}
        self._roles: dict[str, tuple[int, bytes]] = {}
        self._version = 0
        self.rotate_root()

    @property
    def bootstrap(self) -> bytes:
        return self._roots["/metadata/1.root.json"]

    def rotate_root(self, *, endorsed: bool = True) -> None:
        version = len(self._roots) + 1
        root = Root(
            version=version,
            expires=datetime.now(UTC) + timedelta(days=365),
            consistent_snapshot=True,
        )
        keys = {role: CryptoSigner.generate_ed25519() for role in root.roles}
        for role, signer in keys.items():
            root.add_key(signer.public_key, role)
        signers = [keys["root"]]
        if self._keys and endorsed:
            signers.append(self._keys["root"])
        self._roots[f"/metadata/{version}.root.json"] = _sign(root, *signers)
        self._keys = keys

    def publish(
        self,
        payload: bytes,
        *,
        namespace: str = "orbit",
        expired: bool = False,
        revoke: bool = False,
    ) -> dict[str, bytes]:
        if namespace in self._keys or not re.fullmatch(
            r"[a-z][a-z0-9-]{0,39}(?<!-)", namespace
        ):
            raise ValueError("namespace must be a non-reserved role label")
        if namespace not in self._delegates:
            self._delegates[namespace] = CryptoSigner.generate_ed25519()
        delegate = self._delegates[namespace]
        key = delegate.public_key
        version = self._version + 1
        now = datetime.now(UTC)
        expires = now + timedelta(days=30)
        path = f"{namespace}/catalog.json"
        target = TargetFile.from_data(path, payload, ["sha256"])
        delegated = Targets(version=version, expires=expires, targets={path: target})
        targets = Targets(version=version, expires=expires)
        if not revoke:
            role = DelegatedRole(
                namespace,
                [key.keyid],
                threshold=1,
                terminating=True,
                paths=[path],
            )
            targets.delegations = Delegations({key.keyid: key}, {namespace: role})

        # TUF rejects a snapshot that drops a previous metadata filename.
        # Revoke via top-level targets even when the delegated bytes remain.
        roles = self._roles.copy()
        roles[namespace] = (version, _sign(delegated, delegate))
        roles["targets"] = (version, _sign(targets, self._keys["targets"]))
        files = self._roots.copy()
        files[f"/targets/{target.get_prefixed_paths()[0]}"] = payload
        meta = {}
        for name, (revision, data) in roles.items():
            files[f"/metadata/{revision}.{name}.json"] = data
            meta[f"{name}.json"] = MetaFile.from_data(revision, data, ["sha256"])

        snapshot = Snapshot(version=version, expires=now + timedelta(days=7), meta=meta)
        data = _sign(snapshot, self._keys["snapshot"])
        files[f"/metadata/{version}.snapshot.json"] = data
        timestamp = Timestamp(
            version=version,
            expires=now + timedelta(days=-1 if expired else 1),
            snapshot_meta=MetaFile.from_data(version, data, ["sha256"]),
        )
        files["/metadata/timestamp.json"] = _sign(timestamp, self._keys["timestamp"])
        self._version = version
        self._roles = roles
        return files
