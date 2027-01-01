"""Assemble a reviewable Session Workflow provider without importing guest code."""

import argparse
import hashlib
import json
from pathlib import Path


def build(slots=1, *, sources=None):
    if type(slots) is not int or not 1 <= slots <= 8:
        raise ValueError("Choose 1 to 8 approved sessions")
    header = dict(api="provider.session/1", id="whitewh.workflow", name="Session Workflow",
                  targets=str(slots), maxTextBytes="1024", resultTextBytes="384")
    files = ("flow_engine.py", "flow_provider.py")
    if sources is None:
        sources = {f: Path(__file__).with_name(f).read_bytes() for f in files}
    parts = [("# zerus-provider: " + json.dumps(header, separators=(",", ":"))).encode(),
             f"SLOT_COUNT = {slots}".encode(), *(sources[f] for f in files)]
    program = b"\n\n".join(parts)
    if len(program) > 524288:
        raise ValueError("Program too large")
    return program


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--slots", type=int, default=1, choices=range(1, 9))
    args = parser.parse_args()
    program = build(args.slots)
    with args.destination.open("xb") as file:
        file.write(program)
    print(hashlib.sha256(program).hexdigest())
