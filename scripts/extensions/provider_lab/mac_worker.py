"""macOS confinement for reviewed desktop display and session modules."""

import os
from pathlib import Path
import sys


SANDBOX = Path("/usr/bin/sandbox-exec")
DEVELOPERS = (Path("/Applications/Xcode.app/Contents/Developer"),
              Path("/Library/Developer/CommandLineTools"))

# Pass paths as parameters. A path containing quotes must remain data.
# The loader opens / itself, Python needs entropy and SQLite opens /dev/null.
# No fork, external IPC, network, or access to the rest of the profile.
READ_ONLY_PROFILE = """
(version 1)
(deny default (with no-log))
(allow process-exec (literal (param "PYTHON")))
(allow file-read* file-map-executable (subpath (param "RUNTIME")))
(allow file-read-data (literal "/") (literal "/dev/null"))
(allow file-read* (literal "/dev/urandom") (subpath (param "KIT")))
(allow file-read* (subpath (param "STATE")))
"""
PROFILE = READ_ONLY_PROFILE + '(allow file-write* (subpath (param "STATE")))\n'


def command(code, state, *, read_only=False):
    # /usr/bin/python3 selects an Apple developer framework. Execute its
    # interpreter directly so the guest needs neither xcrun nor its services.
    version = sys.version_info
    runtime = Path(sys.base_prefix)
    suffix = f"Library/Frameworks/Python3.framework/Versions/{version.major}.{version.minor}"
    if (version < (3, 9) or runtime not in (root / suffix for root in DEVELOPERS)
            or not SANDBOX.is_file() or not os.access(SANDBOX, os.X_OK)):
        return None
    python = runtime / "Resources/Python.app/Contents/MacOS/Python"
    if not python.is_file() or python.resolve() != python or not os.access(python, os.X_OK):
        return None
    return [
        str(SANDBOX), "-D", f"PYTHON={python}", "-D", f"RUNTIME={runtime}",
        "-D", f"KIT={code}", "-D", f"STATE={state}", "-p", READ_ONLY_PROFILE if read_only else PROFILE,
        str(python), "-ISB", str(code / "channel.py"),
    ]
