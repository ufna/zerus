"""Synthetic Mac peer. Executed from stdin with the system Python, no local data."""

import ipaddress
import json
import os
import sys
import time


def computer(host):
    return "example-" + str(host) if host else ""


def row(host, project, flip):
    number = host * 500 + project
    background = ((host + project) % 10 == 0) != flip
    return {
        "computer": computer(host), "key": "run:" + str(number),
        "row": {
            "name": "claude/sample-project/t" + str(number), "agent": "claude",
            "state": "running", "phase": "idle", "unread": False, "activity": "idle",
            "machine": computer(host) or "workstation", "project": "p" + str(project),
            "run_id": "run-" + str(number), "conversation_id": "conv-" + str(number),
            "updated_at": 1793000000 + number,
            "status": "background" if background else "ready", "background": int(background),
        },
    }


def frame(phase, seq):
    computers = []
    if phase == "seed":
        rows = [row(seq, project, False) for project in range(500)]
        expected = 0
    else:
        down = phase == "reconnecting"
        count = 80 if down else 100
        if seq == 0:
            computers = [
                {"computer": computer(h), "status": "reconnecting" if down else "live",
                 "attempt": int(down)} for h in range(80, 100)
            ]
        # Flip one row per connected host and restore it on the next tick.
        # Odd frames restore the exact initial catalog for the next trial.
        rows = [row(h, (h * 13 + (seq // 2) * 17) % 500, seq % 2 == 0) for h in range(count)]
        expected = count * 50
        if seq % 2 == 0:
            expected += sum(1 if r["row"]["background"] else -1 for r in rows)
    return {"seq": seq, "phase": phase, "computers": computers, "upserts": rows, "background": expected}


def main(phase, seconds):
    if sys.platform != "darwin" or phase not in ("seed", "live", "reconnecting", "restored") or seconds not in (4, 20):
        raise SystemExit(2)
    remote, _, local, _ = os.environ["SSH_CONNECTION"].split()
    if remote == local or any(ipaddress.ip_address(ip).is_loopback for ip in (remote, local)):
        raise SystemExit(2)
    started = time.monotonic()
    for seq in range(100 if phase == "seed" else seconds * 5):
        packet = frame(phase, seq)
        if phase != "seed":
            time.sleep(max(0, started + seq / 5 - time.monotonic()))
        packet["elapsedMs"] = round((time.monotonic() - started) * 1000, 3)
        print(json.dumps(packet, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main(sys.argv[1], int(sys.argv[2]))
