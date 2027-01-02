"""Export the reviewed Foundry provider and its local desktop companion."""

import argparse
from hashlib import sha256
import os
from pathlib import Path


HERE = Path(__file__).resolve().parent
SDK = HERE.parents[1] / "scripts/extensions/provider_lab"
HEADER = b'# zerus-provider: {"id":"example.foundry","name":"Foundry","api":"provider.session/1","targets":"5"}\n'
MODULES = ("channel", "checkpoint", "desktop", "mac_worker", "protocol",
           "session_desktop", "session_events", "session_host", "session_renewal", "session_update", "session_views", "views")


def export(destination):
    files = {"foundry.py": HEADER + (HERE / "foundry.py").read_bytes(),
             "tool.json": (HERE / "tool.json").read_bytes(),
             "tool.py": (HERE / "tool.py").read_bytes(),
             "provider_lab/__init__.py": b""}
    for module in MODULES:
        files[f"provider_lab/{module}.py"] = (SDK / f"{module}.py").read_bytes()
    destination.mkdir(mode=0o700)
    (destination / "provider_lab").mkdir(mode=0o700)
    sums = []
    for path, data in sorted(files.items()):
        with (destination / path).open("xb") as file:
            file.write(data)
        sums.append(f"{sha256(data).hexdigest()}  {path}\n")
    manifest = "".join(sums).encode()
    with (destination / "SHA256SUMS").open("xb") as file:
        file.write(manifest)
    return sha256(manifest).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the kit")
    os.umask(0o077)
    print("Tool SHA-256", export(parser.parse_args().destination))
