"""Choose one opaque handle by rendezvous hashing. No session port is needed."""

from hashlib import sha256
import json
import re


def step(path, call):
    with path.open("rb") as checkpoint:
        raw = checkpoint.read(8193)
    if len(raw) > 8192:
        raise ValueError("Oversized election")
    event = json.loads(raw)
    election, options = event["election"], event["options"]
    if (set(event) != {"election", "options"} or type(options) is not list
            or not 1 <= len(options) <= 200 or len(set(options)) != len(options)
            or not all(re.fullmatch("[0-9a-f]{32}", key) for key in [election, *options])):
        raise ValueError("Invalid election")
    winner = max(options, key=lambda key: sha256((election + key).encode()).digest())
    return dict(election=election, choice=winner)
