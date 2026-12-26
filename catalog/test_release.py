"""Offline publication tests. All release writes stay in a private fixture."""

import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest

import release


OFFERS = ["batch-watch-1.1.0.json", "fleet-pulse-1.0.0.json", "shift-handoff-1.0.0.json"]
RETIRED = ["batch-watch-1.0.0.json"]


def verify_submissions(root):
    """Include new publishers in CI without executing publisher-supplied scripts."""
    for folder in root.iterdir():
        if folder.is_symlink():
            raise ValueError(f"linked catalog entry: {folder}")
        if not folder.is_dir() or folder.name == "__pycache__":
            continue
        history, versions = release.verify(folder)
        if not versions:
            raise ValueError(f"missing release: {folder}")
        expected = {f"{package.partition('.')[2]}-{number}.json"
                    for package, number in history["digests"]}
        if {path.name for path in (folder / "manifests").iterdir()} != expected:
            raise ValueError(f"unreviewed manifest in {folder}")


class CatalogReleases(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.folder = Path(scratch.name) / "kiln"
        self.manifests = self.folder / "manifests"
        self.history = self.folder / "releases"
        self.source = release.ROOT / "kiln"
        shutil.copytree(self.source / "manifests", self.manifests)

    def test_all_submitted_namespaces_are_reproducible(self):
        verify_submissions(release.ROOT)

    def test_new_namespace_cannot_bypass_release_review(self):
        other = self.folder.parent / "ember"
        self.folder.rename(other)
        with self.assertRaisesRegex(ValueError, "missing release"):
            verify_submissions(other.parent)
        for path in (other / "manifests").iterdir():
            path.write_bytes(path.read_bytes().replace(b"kiln.", b"ember."))
        release.create(other, "1.0.0", OFFERS, RETIRED)
        verify_submissions(other.parent)
        (other / "manifests" / "extra.json").write_text("{}")
        with self.assertRaisesRegex(ValueError, "unreviewed manifest"):
            verify_submissions(other.parent)

    def test_release_is_reproducible_without_an_app_build(self):
        _, versions = release.verify(self.source)
        self.assertEqual(versions[0].name, "1.0.0")
        result = release.create(self.folder, "1.0.0", OFFERS, RETIRED)
        for name in ("kiln.json", "review.json"):
            self.assertEqual((versions[0] / name).read_bytes(), (result / name).read_bytes())
        metadata = json.loads((result / "review.json").read_bytes())
        self.assertEqual([row["requires"] for row in metadata["packages"]], [
            {"session.inspector/1": 2}, {"overview.metric/1": 0}, {"session.inspector/1": 1},
        ])
        self.assertEqual(metadata["withdrawn"][0]["version"], "1.0.0")

    def test_invalid_or_reused_names_do_not_replace_a_release(self):
        for number in ("00.1.0", "latest", "../1.0.0", "1.0.4294967296"):
            with self.assertRaises(ValueError):
                release.create(self.folder, number, OFFERS, RETIRED)
        for name in ("review", "bad.namespace"):
            path = self.folder.parent / name
            path.mkdir()
            with self.assertRaises(ValueError):
                release.create(path, "1.0.0", [], [])
        stage = self.folder / ".publishing"
        stage.mkdir()
        with self.assertRaises(FileExistsError):
            release.create(self.folder, "1.0.0", OFFERS, RETIRED)
        self.assertTrue(stage.is_dir())

    @unittest.skipIf(os.name == "nt", "symlink creation may require privileges")
    def test_refuses_linked_source_or_output_directories(self):
        for path in (self.manifests, self.history):
            if path.exists():
                path.rename(self.folder / "preserved")
            path.symlink_to(self.folder.parent, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "local directory"):
                release.verify(self.folder)
            path.unlink()

    def test_publication_checks_history_and_preserves_existing_bytes(self):
        target = release.create(self.folder, "1.2.0", OFFERS[:1], RETIRED)
        original = (target / "kiln.json").read_bytes()
        for number in ("1.2.0", "1.1.9"):
            with self.assertRaisesRegex(ValueError, "must advance"):
                release.create(self.folder, number, OFFERS, RETIRED)
        with self.assertRaisesRegex(ValueError, "missing earlier withdrawal"):
            release.create(self.folder, "1.10.0", OFFERS, [])
        self.assertEqual(list(self.history.iterdir()), [target])
        self.assertEqual((target / "kiln.json").read_bytes(), original)
        result = release.create(self.folder, "1.10.0", OFFERS, RETIRED)
        report = result / "review.json"
        report.write_bytes(report.read_bytes() + b"\n")
        with self.assertRaisesRegex(ValueError, "inconsistent review"):
            release.verify(self.folder)
        (result / "kiln.json").write_bytes(original)
        with self.assertRaisesRegex(ValueError, "inconsistent review"):
            release.verify(self.folder)

    def test_higher_catalog_version_cannot_reintroduce_an_older_package(self):
        release.create(self.folder, "1.0.0", OFFERS[:1], [])
        with self.assertRaisesRegex(ValueError, "downgrade"):
            release.create(self.folder, "2.0.0", RETIRED, [])
        with self.assertRaisesRegex(ValueError, "invalid manifest name"):
            release.create(self.folder, "2.0.0", ["../kiln.json"], [])


if __name__ == "__main__":
    unittest.main()
