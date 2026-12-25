"""Offline author CLI tests using only synthetic files in an isolated folder."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


CRATE = Path(__file__).resolve().parents[1]


def catalog(*args, data=b""):
    return subprocess.run(
        ["cargo", "run", "--quiet", "--offline", "--locked", "--example", "catalog", "--", *args],
        cwd=CRATE,
        input=data,
        capture_output=True,
        timeout=120,
    )


def compact(value):
    return json.dumps(value, separators=(",", ":")).encode()


def pin(manifest):
    return dict(id=manifest["id"], version=manifest["version"],
                digest=hashlib.sha256(compact(manifest)).hexdigest())


class CheckCatalog(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix="zerus-catalog-")
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        readme = (CRATE / "README.md").read_text(encoding="utf-8")
        counter = json.loads(re.search(r"```json\n(.*?)\n```", readme, re.DOTALL)[1])
        self.first = dict(counter, id="orbit.active")
        self.second = dict(self.first, version="0.2.0")

    def save(self, manifest):
        path = self.root / f"{manifest['id']}-{manifest['version']}.json"
        # Reordering the source keys must preserve the compact schema-order digest.
        path.write_text(json.dumps(manifest, indent=2, sort_keys=True), encoding="utf-8")
        return path

    def accepted(self, reply):
        self.assertEqual(reply.returncode, 0, reply.stderr)
        self.assertEqual(reply.stderr, b"")
        result = json.loads(reply.stdout)
        self.assertEqual(reply.stdout, compact(result) + b"\n")
        return result

    def rejected(self, reply, code="invalid"):
        self.assertEqual(reply.returncode, 2 if code == "usage" else 1)
        self.assertEqual(reply.stdout, b"")
        self.assertEqual(reply.stderr, compact(dict(error=code)) + b"\n")

    def test_build_and_check_documented_update(self):
        old, current = self.save(self.first), self.save(self.second)
        reply = catalog("build", "orbit", current, "--withdraw", old)
        document = self.accepted(reply)
        expected = dict(
            schema=1, kind="zerus-extension-catalog", namespace="orbit",
            packages=[dict(manifest=self.second, digest=pin(self.second)["digest"])],
            withdrawn=[pin(self.first)],
        )
        self.assertEqual(reply.stdout, compact(expected) + b"\n")
        path = self.root / "orbit.json"
        path.write_bytes(reply.stdout)
        expected = dict(namespace="orbit", packages=[pin(self.second)], withdrawn=[pin(self.first)])
        self.assertEqual(self.accepted(catalog("check", path)), expected)
        self.assertEqual(self.accepted(catalog("check", "-", data=json.dumps(document, sort_keys=True).encode())),
                         expected)
        self.assertEqual(path.read_bytes(), reply.stdout)

    def test_withdrawal_only_and_multiple_older_versions(self):
        old, current = self.save(self.first), self.save(self.second)
        latest = self.save(dict(self.second, version="1.0.0"))
        for args in [[], [latest]]:
            reply = catalog("build", "orbit", "--withdraw", old, *args, "--withdraw", current)
            body = self.accepted(reply)
            self.assertEqual(len(body["packages"]), len(args))
            self.assertEqual(body["withdrawn"], [pin(self.first), pin(self.second)])
            self.assertEqual(self.accepted(catalog("check", "-", data=reply.stdout))["withdrawn"],
                             body["withdrawn"])

    def test_counts_are_bounded_before_reading_any_file(self):
        packages = [self.save(dict(self.second, id=f"orbit.p{i}")) for i in range(16)]
        withdrawals = []
        for i in range(32):
            withdrawals.extend(["--withdraw", self.save(dict(self.first, version=f"0.1.{i}"))])
        body = self.accepted(catalog("build", "orbit", *packages, *withdrawals))
        self.assertEqual((len(body["packages"]), len(body["withdrawn"])), (16, 32))
        self.rejected(catalog("build", "orbit", *packages, "private-missing"), "limit")
        self.rejected(catalog("build", "orbit", *withdrawals, "--withdraw", "private-missing"), "limit")
        self.rejected(catalog("build", "orbit", *packages, *withdrawals, "extra"), "limit")
        self.rejected(catalog("check", "a" * 4097), "limit")

    def test_preserves_manifest_validation_and_counts_bytes_before_decoding(self):
        path = self.save(self.first)
        raw = path.read_bytes()
        path.write_bytes(raw.ljust(65536))
        reply = catalog("build", "orbit", path)
        self.accepted(reply)
        text = reply.stdout.ljust(256 << 10)
        self.accepted(catalog("check", "-", data=text))
        self.rejected(catalog("check", "-", data=text + b"\xff"), "limit")
        self.rejected(catalog("check", "-", data=b"private\xff"))
        path.write_bytes(raw.ljust(65536) + b"\xff")
        self.rejected(catalog("build", "orbit", "--withdraw", path), "limit")
        path.write_bytes(b'{"id":"private.value",' + raw[1:])
        self.rejected(catalog("build", "orbit", path))
        path.write_bytes(compact(dict(self.first, permissions=["private.scope"])))
        self.rejected(catalog("build", "orbit", "--withdraw", path), "permissions")

    def test_reserved_names_collisions_and_invalid_catalogs(self):
        first, second = self.save(self.first), self.save(self.second)
        for namespace in ("studio", "zerus", "orbit.extra"):
            path = self.save(dict(self.first, id=f"{namespace}.active"))
            self.rejected(catalog("build", namespace, path))
        self.rejected(catalog("build", "orb", first))
        self.rejected(catalog("build", "orbit", first, second))
        self.rejected(catalog("build", "orbit", first, "--withdraw", first))
        self.rejected(catalog("build", "orbit", "--withdraw", first, "--withdraw", first))
        valid = self.accepted(catalog("build", "orbit", second, "--withdraw", first))
        listing = valid["packages"][0]
        for document in [
            dict(valid, packages=[], withdrawn=[]),
            dict(valid, packages=[self.first]),
            dict(valid, packages=[dict(listing, digest="f" * 64)]),
            dict(valid, withdrawn=[dict(pin(self.first), digest=listing["digest"])]),
            dict(valid, url="https://example.invalid/private"),
            dict(valid, packages=[dict(listing, command="private-value")]),
        ]:
            self.rejected(catalog("check", "-", data=compact(document)))
        self.rejected(catalog("check", "-", data=b'{"schema":1,' + compact(valid)[1:]))

    def test_help_usage_and_private_io_errors(self):
        help_text = catalog("--help")
        self.assertEqual(help_text.returncode, 0)
        self.assertIn(b"--withdraw", help_text.stdout)
        for args in [
            [], ["build", "orbit"], ["build", "orbit", "--withdraw"],
            ["build", "orbit", "-"], ["check", "-", "private-extra"],
            ["check", "https://example.invalid/private"], ["check", "//example.invalid/private"],
        ]:
            self.rejected(catalog(*args), "usage")
        self.rejected(catalog("check", self.root), "io")
        self.rejected(catalog("build", "orbit", self.root / "private-missing.json"), "io")


if __name__ == "__main__":
    unittest.main()
