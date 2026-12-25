"""Opt-in black-box tests for the offline author example. Uses only synthetic input."""

import json
from pathlib import Path
import re
import subprocess
import unittest


CRATE = Path(__file__).resolve().parents[1]
SAMPLES = CRATE.parents[1] / "client/src/extensions/examples"
FLEET = SAMPLES / "fleet-review.json"
FINGERPRINTS = {
    FLEET: "8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d",
    SAMPLES / "background.json": "aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe",
    SAMPLES / "inspector.json": "d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47",
    SAMPLES / "activity.json": "99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c",
    SAMPLES / "activity-groups.json": "ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6",
}


def check(*args, data=b""):
    return subprocess.run(
        ["cargo", "run", "--quiet", "--offline", "--locked", "--example", "check", "--", *args],
        cwd=CRATE,
        input=data,
        capture_output=True,
        timeout=120,
    )


class CheckPackage(unittest.TestCase):
    def rejected(self, result, code):
        self.assertEqual(result.returncode, 2 if code == "usage" else 1)
        self.assertEqual(result.stdout, b"")
        self.assertEqual(result.stderr.splitlines(), [b'{"error":"' + code.encode() + b'"}'])

    def test_quick_start_manifest_matches_the_documented_report(self):
        readme = (CRATE / "README.md").read_text(encoding="utf-8")
        manifest, report = re.findall(r"```json\n(.*?)\n```", readme, re.DOTALL)
        result = check("-", data=manifest.encode())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), json.loads(report))
        for digest in FINGERPRINTS.values():
            self.assertIn("--expect-sha256 " + digest, readme)

    def test_examples_round_trip_through_files_and_reordered_stdin(self):
        for path, digest in FINGERPRINTS.items():
            manifest = json.loads(path.read_bytes())
            expected = {
                "id": manifest["id"],
                "version": manifest["version"],
                "digest": digest,
                "features": manifest["requires"]["features"],
                "permissions": manifest["permissions"],
            }
            for result in [
                check(path),
                check("--expect-sha256", digest.upper(), "-",
                      data=json.dumps(manifest, sort_keys=True).encode()),
            ]:
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, b"")
                self.assertEqual(len(result.stdout.splitlines()), 1)
                self.assertEqual(json.loads(result.stdout), expected)

    def test_usage_and_failure_reports_do_not_echo_inputs(self):
        help_text = check("--help")
        self.assertEqual(help_text.returncode, 0)
        self.assertIn(b"--expect-sha256", help_text.stdout)
        self.rejected(check(), "usage")
        self.rejected(check("first", "private-argument"), "usage")
        self.rejected(check("--expect-sha256", "private-value", FLEET), "usage")
        self.rejected(check(CRATE / "private-missing-file.json"), "io")
        self.rejected(check(CRATE), "io")
        self.rejected(check("--expect-sha256", "0" * 64, FLEET), "digest_mismatch")
        self.rejected(check("-", data=b"private-data\xff"), "invalid")

    def test_strict_original_input_and_grants(self):
        raw = FLEET.read_bytes()
        self.rejected(check("-", data=b'{"schema":1,' + raw.lstrip()[1:]), "invalid")
        for key, value, code in [
            ("version", "01.0.0", "version"),
            ("permissions", ["private-scope"], "permissions"),
            ("requires", {"extensions": 1, "features": []}, "incompatible"),
            ("private-extra", "unknown", "invalid"),
        ]:
            manifest = json.loads(raw)
            manifest[key] = value
            self.rejected(check("-", data=json.dumps(manifest).encode()), code)

    def test_limit_counts_original_bytes_before_utf8_validation(self):
        at_cap = FLEET.read_bytes().ljust(65536)
        self.assertEqual(check("-", data=at_cap).returncode, 0)
        self.rejected(check("-", data=at_cap + b"\xff"), "limit")

    def test_activity_card_cannot_request_a_snapshot_or_extra_access(self):
        manifest = json.loads((SAMPLES / "activity.json").read_bytes())
        manifest["permissions"].append("activity.snapshot.write/1")
        self.rejected(check("-", data=json.dumps(manifest).encode()), "permissions")
        manifest["permissions"].pop()
        manifest["contributes"][0]["snapshot"] = {"private-field": "private-value"}
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")

    def test_activity_rules_change_the_fingerprint_without_new_permissions(self):
        source = SAMPLES / "activity-groups.json"
        manifest = json.loads(source.read_bytes())
        rules = manifest["contributes"][0]["rules"]
        rules["display"] = "counts"
        rules["groups"].append({"id": "interrupts", "kinds": ["Interrupt"]})
        updated = json.dumps(manifest).encode()
        self.rejected(check("--expect-sha256", FINGERPRINTS[source], "-", data=updated),
                      "digest_mismatch")
        result = check("-", data=updated)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["permissions"], ["activity.groups.render/1"])
        rules["groups"][-1]["kinds"] = ["AgentMessage"]
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")
        rules["groups"][-1]["kinds"] = ["private-kind"]
        self.rejected(check("-", data=json.dumps(manifest).encode()), "invalid")


if __name__ == "__main__":
    unittest.main()
