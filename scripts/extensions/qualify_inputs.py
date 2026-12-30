"""Verify the frozen ordinary binaries against an installed Zerus pair."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def verify(inputs, record, revision):
    source = record.get('sourceCommit')
    if (not record.get('verifiedAt') or record.get('sourceDirty') is not False
            or not isinstance(source, str) or not re.fullmatch('[0-9a-f]{40}', source)):
        raise ValueError('Expected a verified installation from a clean commit')
    gui = inputs / 'hgs-tray'
    if (digest(inputs / 'hgs') != record.get('cliSha256')
            or digest(gui) != record.get('guiSha256')):
        raise ValueError('The frozen CLI and desktop do not match one installation')
    info = json.loads(subprocess.check_output([gui, '--build-info'], timeout=20))
    if (info.get('sourceCommit') != source or info.get('sourceDirty') is not False
            or info.get('versionName') != record.get('guiVersionName')):
        raise ValueError('The installed desktop disagrees with its provenance')
    # An older ordinary pair is useful for upgrade tests. Identify it explicitly.
    return dict(ordinarySource=source, ordinaryVersion=info['versionName'],
                reducedSource=revision, sameSource=source == revision)


if __name__ == '__main__':
    provenance = Path.home() / '.local/share/hgs/build-provenance.json'
    print(json.dumps(verify(Path(sys.argv[1]), json.loads(provenance.read_bytes()), sys.argv[2])))
