"""Producer invariants independent of downloader and client cache behavior."""

import unittest

from tuf.api.exceptions import UnsignedMetadataError
from tuf.api.metadata import Metadata

from repository import Repository


class ProducerTests(unittest.TestCase):
    def test_namespace_keys_and_paths_are_isolated_and_snapshots_keep_history(self):
        repository = Repository()
        first = repository.publish(b"first")
        previous = Metadata.from_bytes(first["/metadata/1.targets.json"]).signed
        files = repository.publish(b"second", namespace="nova")
        current = Metadata.from_bytes(files["/metadata/2.targets.json"]).signed
        orbit = previous.delegations.roles["orbit"]
        nova = current.delegations.roles["nova"]
        self.assertEqual(orbit.paths, ["orbit/catalog.json"])
        self.assertEqual(nova.paths, ["nova/catalog.json"])
        for path, data in files.items():
            if path.startswith("/metadata/"):
                self.assertEqual(Metadata.from_bytes(data).signed.spec_version, "1.0.0")
        self.assertTrue(set(orbit.keyids).isdisjoint(nova.keyids))
        self.assertFalse(current.targets)
        self.assertEqual(list(current.delegations.roles), ["nova"])
        self.assertEqual(
            files["/metadata/1.orbit.json"], first["/metadata/1.orbit.json"]
        )
        snapshot = Metadata.from_bytes(files["/metadata/2.snapshot.json"]).signed
        for name, revision in [("orbit", 1), ("nova", 2), ("targets", 2)]:
            entry = snapshot.meta[f"{name}.json"]
            self.assertEqual(entry.version, revision)
            self.assertEqual(list(entry.hashes), ["sha256"])
            data = files[f"/metadata/{revision}.{name}.json"]
            self.assertEqual(entry.length, len(data))
            entry.verify_length_and_hashes(data)

    def test_root_rotation_replaces_all_roles_and_keeps_intermediate_proofs(self):
        repository = Repository()
        bootstrap = repository.bootstrap
        previous = Metadata.from_bytes(bootstrap)
        repository.rotate_root()
        repository.rotate_root(endorsed=False)
        files = repository.publish(b"third")
        self.assertEqual(bootstrap, files["/metadata/1.root.json"])
        self.assertEqual(bootstrap, repository.bootstrap)
        for version in [2, 3]:
            current = Metadata.from_bytes(files[f"/metadata/{version}.root.json"])
            self.assertEqual(current.signed.version, version)
            self.assertTrue(current.signed.consistent_snapshot)
            self.assertEqual(len(current.signed.keys), 4)
            self.assertTrue(set(current.signed.keys).isdisjoint(previous.signed.keys))
            args = ("root", current.signed_bytes, current.signatures)
            current.signed.verify_delegate(*args)
            if version == 2:
                previous.signed.verify_delegate(*args)
            else:
                with self.assertRaises(UnsignedMetadataError):
                    previous.signed.verify_delegate(*args)
            previous = current

    def test_namespace_cannot_overwrite_top_level_roles_or_escape_its_directory(self):
        repository = Repository()
        for name in ["root", "timestamp", "snapshot", "targets", "../orbit", "a/b", ""]:
            with self.subTest(name=name), self.assertRaises(ValueError):
                repository.publish(b"bad", namespace=name)
        self.assertIn("/metadata/1.orbit.json", repository.publish(b"first"))
