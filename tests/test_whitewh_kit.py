"""Verify the entry points a maintainer receives in the committed source kit."""

import hashlib
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
import zipfile


ROOT = Path(__file__).resolve().parents[1]


class SourceKit(unittest.TestCase):
    def test_installed_route_and_recovery_are_reachable_in_the_export(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "kit.zip"
            subprocess.run([sys.executable, "-IB", ROOT / "examples/whitewh/export_kit.py", path],
                           cwd=work, check=True, stdout=subprocess.PIPE)
            with zipfile.ZipFile(path) as archive:
                root = "whitewh-teams/"
                names = archive.namelist()
                self.assertEqual(len(names), len(set(names)))
                files = {name.removeprefix(root): archive.read(name) for name in names}
                archive.extractall(work)
            sdk = Path(work) / root / "scripts/extensions/provider_lab"
            self.assertTrue((sdk / "display_socket.py").is_file())
            self.assertFalse({"lab.py", "lifecycle.py", "gateway.py"} & {p.name for p in sdk.iterdir()})
            # Run outside the repository. Neither the checkout nor installed
            # Python packages may supply an undeclared dependency.
            if sys.platform in ("linux", "darwin"):
                subprocess.run([sys.executable, "-ISB", "examples/whitewh/console.py", "--help"],
                               cwd=Path(work) / root, check=True, stdout=subprocess.PIPE, timeout=15)
        manifest = files.pop("SHA256SUMS").decode()
        self.assertEqual(manifest, "".join(
            f"{hashlib.sha256(content).hexdigest()}  {name}\n" for name, content in sorted(files.items())))
        guide = files["README.md"].decode()
        links = set(re.findall(r"\]\(([^ )]+)\)", guide))
        for link in links:
            if not link.startswith("https://"):
                self.assertIn(link.partition("#")[0], files)
        console = "examples/whitewh/console.md"
        for section in ("use-tools-with-an-installed-team", "recover-a-tool-result"):
            self.assertIn(console + "#" + section, links)
            self.assertIn(section.replace("-", " "), files[console].decode().lower())
        self.assertIn("examples/whitewh/console.py", files)
        self.assertIn("scripts/extensions/provider_lab/session_desktop.py", files)
        self.assertIn("new-team.html", files)
        for name in ("tool.json", "tool.py"):
            self.assertEqual(files[name], (ROOT / "examples/whitewh" / name).read_bytes())
        self.assertIn("examples/whitewh/test_tool.py", files)


if __name__ == "__main__":
    unittest.main()
