import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from qualify_inputs import digest, verify


class Installation(unittest.TestCase):
    def setUp(self):
        fixture = tempfile.TemporaryDirectory()
        self.addCleanup(fixture.cleanup)
        self.root = Path(fixture.name)
        for name in ('hgs', 'hgs-tray'):
            (self.root / name).write_bytes(name.encode())
        self.source = 'a' * 40
        self.stamp = dict(sourceCommit=self.source, sourceDirty=False, versionName='example')
        self.record = dict(sourceCommit=self.source, sourceDirty=False, verifiedAt=1,
                           guiVersionName='example', guiSha256=digest(self.root / 'hgs-tray'),
                           cliSha256=digest(self.root / 'hgs'))

    def test_identifies_upgrade_and_same_source(self):
        with patch('subprocess.check_output', return_value=json.dumps(self.stamp)):
            self.assertTrue(verify(self.root, self.record, self.source)['sameSource'])
            upgrade = verify(self.root, self.record, 'b' * 40)
            self.assertFalse(upgrade['sameSource'])
            self.assertEqual(upgrade['ordinarySource'], self.source)

    def test_refuses_partial_installation_before_running_desktop(self):
        with patch('subprocess.check_output') as read:
            for change in (dict(cliSha256='bad'), dict(guiSha256='bad'), dict(verifiedAt=None),
                           dict(sourceDirty=True), dict(sourceCommit='unknown')):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    verify(self.root, self.record | change, self.source)
            read.assert_not_called()

    def test_refuses_conflicting_desktop_identity(self):
        for change in (dict(sourceCommit='b' * 40), dict(sourceDirty=True), dict(versionName='other')):
            with self.subTest(change=change), patch('subprocess.check_output', return_value=json.dumps(self.stamp | change)):
                with self.assertRaises(ValueError):
                    verify(self.root, self.record, self.source)


if __name__ == '__main__':
    unittest.main()
