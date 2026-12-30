"""Ask an isolated policy for one advisory handout from a small native offer."""

from contextlib import closing
from pathlib import Path
import tempfile
import uuid

from bridge import digest, record, require
from replacement import _NoCalls
from scripts.extensions.provider_lab import channel


POLICY = Path(__file__).with_name("last_ready.py")
STEP = b'''
import json

def step(path, call):
    offer = json.loads(path.read_bytes())
    return dict(node=choose(offer["ready"]), member=choose(offer["members"]))
'''


def _run(offer):
    # Only the sandbox imports the policy. Pin the complete assembled guest.
    with POLICY.open("rb") as source:
        policy = source.read(65537)
    program = policy + STEP
    require(policy and len(program) <= 65536, "Invalid selector")
    host = _NoCalls(uuid.uuid4().hex, digest(program))
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        guest = root / "selector.py"
        guest.write_bytes(program)
        state = root / "state"
        state.mkdir(mode=0o700)
        record(state / "checkpoint", offer)
        with closing(channel.Worker(host, root, host.election, guest, isolate=True, state_dir=state)) as worker:
            return worker.step(host, [])


def choose(offer):
    require(type(offer) is dict and set(offer) == {"ready", "members"}, "Invalid offer")
    for ids in offer.values():
        require(type(ids) is list and len(ids) == 2
                and all(type(i) is int and 0 < i < 2**32 for i in ids) and len(set(ids)) == 2,
                "Invalid offer")
    answer = _run(offer)
    require(type(answer) is dict and set(answer) == {"node", "member"}
            and type(answer["node"]) is int and answer["node"] in offer["ready"]
            and type(answer["member"]) is int and answer["member"] in offer["members"],
            "Invalid selection")
    return answer
