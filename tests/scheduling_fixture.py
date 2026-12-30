"""Offer two ready nodes and two idle members from a private Rust Teams fixture."""

import argparse
from pathlib import Path

from handover_fixture import bridge, private_owner, receive
import lead_selector


def round_trip(binary):
    with private_owner(binary, "scheduling::external_scheduling_round_trip", lead_selector.POLICY) as owner:
        offer = receive(owner, "SCHEDULE_SNAPSHOT=")
        if offer != {"ready": [1, 2], "members": [1, 2]}:
            raise AssertionError("Unexpected scheduling offer")
        choice = lead_selector.choose(offer)
        if choice != {"node": 2, "member": 2}:
            raise AssertionError("The last-ready policy selected an unexpected handout")
        output, _ = owner.communicate(input=bridge.encode(choice) + b"\n", timeout=45)
        if owner.returncode != 0 or output.splitlines().count(b"SCHEDULE_RETURNED=1") != 1:
            raise AssertionError(output[-500:])
        print("PASS private Teams handout selected by the isolated last-ready policy.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", type=Path, required=True)
    round_trip(parser.parse_args().test)
