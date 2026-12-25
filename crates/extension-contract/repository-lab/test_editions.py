"""Verify disposable publishers against the real Rust catalog example."""

from hashlib import sha256
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

from editions import MAX_EDITION_BYTES, Publisher, tool_path, verify_edition


class EditionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tool = tool_path()
        cls.publisher = Publisher()
        cls.key = cls.publisher.key
        cls.first = cls.publisher.issue(cls.tool, 1)

    def test_successive_packages_and_exact_summary(self):
        second = self.publisher.issue(self.tool, 2)
        for sequence, encoded in enumerate((self.first, second), 1):
            envelope = json.loads(encoded)
            package, = envelope["catalog"]["packages"]
            self.assertEqual(package["manifest"]["permissions"], ["overview.active.read/1"])
            summary = verify_edition(self.tool, encoded, "orbit", self.key, sequence - 1,
                                     sha256(self.first).hexdigest() if sequence > 1 else "")
            self.assertEqual(summary, {
                "namespace": "orbit", "publisherKey": self.key, "sequence": sequence,
                "issuedAt": envelope["issuedAt"], "expiresAt": envelope["expiresAt"],
                "packages": [{
                    "id": "orbit.active", "version": f"0.1.{sequence}",
                    "digest": package["digest"],
                }],
                "withdrawn": [],
            })

    def test_namespace_key_and_edition_floor_are_independent_constraints(self):
        alternate = self.publisher.issue(self.tool, 3, namespace="alternate")
        summary = verify_edition(self.tool, alternate, "alternate", self.key)
        self.assertEqual(summary["packages"][0]["id"], "alternate.active")
        with self.assertRaises(ValueError):
            verify_edition(self.tool, alternate, "orbit", self.key)
        with self.assertRaises(ValueError):
            verify_edition(self.tool, self.first, "orbit", Publisher().key)
        for floor in (1, 2, -1, False, 2**32):
            with self.subTest(floor=floor), self.assertRaises(ValueError):
                verify_edition(self.tool, self.first, "orbit", self.key, floor, "c" * 64)
        for sequence in (0, True, 2**32):
            with self.subTest(sequence=sequence), self.assertRaises(ValueError):
                self.publisher.issue(self.tool, sequence)

    def test_native_validation_receives_original_bytes(self):
        altered = json.loads(self.first)
        altered["sequence"] += 1
        invalid = {
            "changed": json.dumps(altered).encode(),
            "duplicate": b'{"schema":2,' + self.first[1:],
            "malformed": b"\xff",
            "expired": self.publisher.issue(self.tool, 2, expired=True),
        }
        for reason, encoded in invalid.items():
            with self.subTest(reason=reason), self.assertRaises(ValueError):
                verify_edition(self.tool, encoded, "orbit", self.key)

    def test_valid_dual_signature_does_not_change_authority(self):
        successor = Publisher()
        transition = self.publisher.issue(self.tool, 2, successor=successor)
        self.assertEqual(json.loads(transition)["nextKey"], successor.key)
        with self.assertRaises(ValueError):
            verify_edition(self.tool, transition, "orbit", self.key, 1, sha256(self.first).hexdigest())

    def test_valid_unnumbered_signed_catalog_is_refused(self):
        def catalog(*args):
            return subprocess.run(
                [self.tool, *args], stdin=subprocess.DEVNULL, capture_output=True,
                timeout=10, check=True,
            ).stdout

        signer = Ed25519PrivateKey.generate()
        key = signer.public_key().public_bytes_raw().hex()
        with TemporaryDirectory() as directory:
            path = Path(directory) / "catalog.json"
            path.write_bytes(json.dumps(json.loads(self.first)["catalog"]).encode())
            signature = signer.sign(catalog("payload", path)).hex()
            signed = catalog("seal", path, key, signature)
        with self.assertRaises(ValueError):
            verify_edition(self.tool, signed, "orbit", key)

    def test_byte_cap_before_verification_and_bounded_timeout(self):
        padded = self.first.ljust(MAX_EDITION_BYTES, b" ")
        self.assertEqual(verify_edition(self.tool, padded, "orbit", self.key)["sequence"], 1)
        with patch("editions.subprocess.run", side_effect=subprocess.TimeoutExpired("catalog", 10)) as run:
            with self.assertRaises(ValueError):
                verify_edition(self.tool, padded + b" ", "orbit", self.key)
            run.assert_not_called()
            with self.assertRaises(ValueError):
                verify_edition(self.tool, self.first, "orbit", self.key)
            run.assert_called_once()
            self.assertEqual(run.call_args.kwargs["timeout"], 10)


if __name__ == "__main__":
    unittest.main()
