"""Offline author CLI tests using only synthetic files in an isolated folder."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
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

    def test_independent_release_artifacts(self):
        subprocess.run(
            [sys.executable, "-B", CRATE.parents[1] / "catalog/test_release.py"],
            check=True, timeout=300,
        )

    def test_author_trial_reproduces_the_reviewed_offline_listing(self):
        directory = CRATE / "examples" / "batch-watch"
        old, new = (directory / f"{version}.json" for version in ("1.0.0", "1.1.0"))
        before, after = (json.loads(path.read_bytes()) for path in (old, new))
        self.assertEqual(before["permissions"], ["activity.groups.render/1"])
        self.assertEqual(after["permissions"], [*before["permissions"], "session.progress.render/1"])
        built = catalog("build", "kiln", new, "--withdraw", old)
        self.accepted(built)
        listing = CRATE.parents[1] / "client/src/extensions/examples/catalogs/kiln.json"
        self.assertEqual(built.stdout, listing.read_bytes())
        self.assertEqual(self.accepted(catalog("check", listing)), {
            "namespace": "kiln", "packages": [pin(after)], "withdrawn": [pin(before)],
        })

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

    def openssl(self, *args):
        return subprocess.run(
            ["openssl", *args], cwd=self.root, input=b"", check=True, capture_output=True, timeout=30,
        ).stdout

    def signing_key(self, name):
        # Only OpenSSL accesses the disposable test key. The public DER must
        # be an Ed25519 SubjectPublicKeyInfo with a 32-byte raw public key.
        self.openssl("genpkey", "-algorithm", "ED25519", "-out", name)
        der = self.openssl("pkey", "-in", name, "-pubout", "-outform", "DER")
        self.assertEqual(len(der), 44)
        self.assertEqual(der[:12].hex(), "302a300506032b6570032100")
        return der[12:].hex()

    def sign(self, name, payload):
        (self.root / "payload.bin").write_bytes(payload)
        signature = self.openssl("pkeyutl", "-sign", "-rawin", "-inkey", name,
                                 "-in", "payload.bin").hex()
        self.assertEqual(len(signature), 128)
        return signature

    def test_external_signer_and_separate_publisher_key_cover_the_whole_catalog(self):
        document = self.accepted(catalog("build", "orbit", self.save(self.second),
                                         "--withdraw", self.save(self.first)))
        path = self.root / "orbit.json"
        path.write_text(json.dumps(document, sort_keys=True, indent=2), encoding="utf-8")
        payload = catalog("payload", path)
        self.assertEqual(payload.returncode, 0, payload.stderr)
        self.assertEqual(payload.stdout, b"zerus-extension-catalog/v1\n" + compact(document))
        key = self.signing_key("test.pem")
        signature = self.sign("test.pem", payload.stdout)

        # Sealing and verifying tolerate whitespace changes and key order.
        path.write_bytes(compact(document))
        envelope = self.accepted(catalog("seal", path, key, signature))
        self.assertEqual(envelope, dict(schema=1, kind="zerus-signed-catalog", catalog=document,
                                        signature=signature))
        sealed = self.root / "orbit-signed.json"
        sealed.write_text(json.dumps(envelope, sort_keys=True), encoding="utf-8")
        summary = self.accepted(catalog("verify", sealed, key))
        self.assertEqual(summary, dict(namespace="orbit", publisherKey=key, packages=[pin(self.second)],
                                       withdrawn=[pin(self.first)]))

        wrong_key = self.signing_key("unrelated.pem")
        self.rejected(catalog("verify", sealed, wrong_key))
        self.rejected(catalog("seal", path, wrong_key, signature))
        if key.upper() != key:
            self.rejected(catalog("verify", sealed, key.upper()))
        if signature.upper() != signature:
            self.rejected(catalog("seal", path, key, signature.upper()))
        self.rejected(catalog("check", sealed))
        self.rejected(catalog("payload", sealed))
        self.rejected(catalog("verify", path, key))
        sealed.write_bytes(compact(dict(envelope, publisherKey=key)))
        self.rejected(catalog("verify", sealed, key))

        # Changing a withdrawn fingerprint still produces a valid unsigned catalog.
        # Both signed paths must reject the change even with identical listings.
        changed = dict(document, withdrawn=[dict(pin(self.first), digest="d" * 64)])
        path.write_bytes(compact(changed))
        self.accepted(catalog("check", path))
        self.rejected(catalog("seal", path, key, signature))
        sealed.write_bytes(compact(dict(envelope, catalog=changed)))
        self.rejected(catalog("verify", sealed, key))

    def edition_source(self):
        document = self.accepted(catalog("build", "orbit", self.save(self.second),
                                         "--withdraw", self.save(self.first)))
        path = self.root / "unsigned.json"
        path.write_text(json.dumps(document, sort_keys=True, indent=2), encoding="utf-8")
        return path, document, self.signing_key("issuer.pem")

    def test_editions_can_be_prepared_offline_but_verify_only_during_their_window(self):
        path, document, key = self.edition_source()
        now = int(time.time())
        sealed = self.root / "edition.json"
        for issued, expires, current in [
            (now - 3600, now + 3600, True),
            (now - 7200, now - 3600, False),
            (now + 3600, now + 7200, False),
        ]:
            args = [path, key, "7", str(issued), str(expires)]
            fields = dict(sequence=7, issuedAt=issued, expiresAt=expires)
            payload = catalog("edition-payload", *args)
            self.assertEqual(payload.returncode, 0, payload.stderr)
            self.assertEqual(payload.stdout, b"zerus-extension-catalog/v2\n" +
                             compact(dict(publicKey=key, **fields, catalog=document)))
            signature = self.sign("issuer.pem", payload.stdout)
            edition = self.accepted(catalog("edition-seal", *args, signature))
            self.assertEqual(edition, dict(schema=2, kind="zerus-signed-catalog", catalog=document,
                                           **fields, signature=signature))
            sealed.write_bytes(compact(edition))
            result = catalog("verify", sealed, key)
            if current:
                self.assertEqual(self.accepted(result), dict(namespace="orbit", publisherKey=key,
                                 packages=[pin(self.second)], withdrawn=[pin(self.first)], **fields))
            else:
                self.rejected(result)

    def test_repository_target_requires_the_selected_source_and_exact_checkpoint(self):
        path, _, key = self.edition_source()
        now = int(time.time())
        args = [path, key, "8", str(now - 60), str(now + 600)]
        signature = self.sign("issuer.pem", catalog("edition-payload", *args).stdout)
        sealed = self.root / "target.json"
        sealed.write_bytes(catalog("edition-seal", *args, signature).stdout)
        digest = hashlib.sha256(sealed.read_bytes()).hexdigest()
        summary = self.accepted(catalog("verify", sealed, key))
        target = ["verify-target", sealed, "orbit", key]
        for last in [[], ["7", "0" * 64], ["8", digest]]:
            self.assertEqual(self.accepted(catalog(*target, *last)), summary)
        for last in [["0", digest], ["08", digest], ["8", "0" * 64], ["9", digest],
                     ["7", "ab"], ["7", "A" * 64]]:
            self.rejected(catalog(*target, *last))
        self.rejected(catalog("verify-target", sealed, "other", key))
        self.rejected(catalog(*target, "8"), "usage")
        sealed.write_bytes(sealed.read_bytes().rstrip())
        self.rejected(catalog(*target, "8", digest))

    def test_handover_requires_both_signatures_on_the_same_edition(self):
        path, document, key = self.edition_source()
        successor = self.signing_key("next.pem")
        now = int(time.time())
        args = [path, key, "8", str(now - 3600), str(now + 3600)]
        fields = dict(sequence=8, issuedAt=now - 3600, expiresAt=now + 3600, nextKey=successor)
        payload = catalog("edition-payload", *args, successor)
        self.assertEqual(payload.returncode, 0, payload.stderr)
        self.assertEqual(payload.stdout, b"zerus-extension-catalog/v2\n" +
                         compact(dict(publicKey=key, **fields, catalog=document)))
        old = self.sign("issuer.pem", payload.stdout)
        new = self.sign("next.pem", payload.stdout)
        self.rejected(catalog("edition-seal", *args, old, successor), "usage")
        self.rejected(catalog("edition-seal", *args, old))
        self.rejected(catalog("edition-seal", *args, old, successor, old))
        self.rejected(catalog("edition-seal", *args, new, successor, old))
        signed = self.accepted(catalog("edition-seal", *args, old, successor, new))
        self.assertEqual(signed, dict(schema=2, kind="zerus-signed-catalog", catalog=document,
                                      **fields, signature=old, nextSignature=new))
        sealed = self.root / "handover.json"
        sealed.write_text(json.dumps(signed, sort_keys=True), encoding="utf-8")
        self.assertEqual(self.accepted(catalog("verify", sealed, key)),
                         dict(namespace="orbit", publisherKey=key, packages=[pin(self.second)],
                              withdrawn=[pin(self.first)], **fields))
        self.rejected(catalog("verify", sealed, successor))
        for changed in [dict(signed, sequence=9), dict(signed, expiresAt=now + 7200),
                        dict(signed, nextSignature=old), dict(signed, catalog=dict(document, withdrawn=[]))]:
            sealed.write_bytes(compact(changed))
            self.rejected(catalog("verify", sealed, key))

    def test_edition_argument_and_time_bounds(self):
        path, _, key = self.edition_source()
        end, span = 253402300799, 30 * 86400
        args = [path, key, "4294967295", str(end - span), str(end)]
        self.assertEqual(catalog("edition-payload", *args).returncode, 0)
        self.rejected(catalog("edition-payload", *args, key))
        self.rejected(catalog("edition-payload", *args[:-1]), "usage")
        self.rejected(catalog("edition-payload", *args, key, key), "usage")
        self.rejected(catalog("edition-seal", *args), "usage")
        for seq in ("0", "01", "+1", "-1", "4294967296", "private-value"):
            self.rejected(catalog("edition-payload", path, key, seq, "1", "2"))
        for issued, expires in [(0, 1), (2, 1), (2, 2), (1, span + 2), (end, end + 1), ("01", 2), (1, "+2")]:
            self.rejected(catalog("edition-payload", path, key, "1", str(issued), str(expires)))

    def test_signing_commands_reject_ambiguous_arguments_and_oversized_input(self):
        key, signature = "a" * 64, "b" * 128
        path = self.root / "private-catalog.json"
        path.write_bytes(compact(self.accepted(catalog("build", "orbit", self.save(self.first)))))
        for args in [
            ["payload"], ["payload", "-"], ["payload", path, key],
            ["seal", path, signature], ["seal", path, key, signature, "private-extra"],
            ["verify", path], ["verify", path, key, signature],
        ]:
            self.rejected(catalog(*args), "usage")
        for public, sig in [(key.upper(), signature), (key, signature.upper()),
                            (key[:-1], signature), (key, signature[:-1]), (signature, key)]:
            self.rejected(catalog("seal", path, public, sig))
        path.write_bytes(b" " * (256 << 10) + b"\xff")
        self.rejected(catalog("payload", path), "limit")
        self.rejected(catalog("seal", path, key, signature), "limit")
        self.rejected(catalog("verify", path, key), "limit")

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
