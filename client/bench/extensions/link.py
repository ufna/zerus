"""Bounded SSH-to-WebKit relay for the opt-in extension benchmark only."""

import json
import os
from pathlib import Path
import secrets
import select
import subprocess
import sys
import threading
import time


def packets(peer, count, deadline):
    pending = bytearray()
    seen = 0
    while True:
        if not select.select([peer], [], [], max(0, deadline - time.monotonic()))[0]:
            raise TimeoutError("peer timeout")
        data = os.read(peer.fileno(), 64 << 10)
        if not data:
            break
        pending.extend(data)
        while (end := pending.find(b"\n")) != -1:
            if seen >= count or not 0 < end <= 256 << 10:
                raise ValueError("unexpected frame")
            yield bytes(pending[:end])
            del pending[:end + 1]
            seen += 1
        if len(pending) > 256 << 10 or time.monotonic() > deadline:
            raise ValueError("stream limit")
    if pending or seen != count:
        raise ValueError("incomplete stream")


def stream(phase, seconds):
    if phase not in ("seed", "live", "reconnecting", "restored") or seconds not in (4, 20):
        raise ValueError("invalid trial")
    # One fresh connection per phase. No multiplexing, forwarding, remote
    # checkout, shell interpolation of browser input, or persistent peer files.
    command = [
        "ssh", "-T", "-x", "-S", "none", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5",
        "-o", "StrictHostKeyChecking=yes", "-o", "UpdateHostKeys=no", "-o", "ForwardAgent=no",
        "-o", "ClearAllForwardings=yes", "mac",
        f"/usr/bin/python3 -I -S -B -u - {phase} {seconds}",
    ]
    start = time.monotonic()
    with Path(__file__).with_name("sender.py").open("rb") as script, subprocess.Popen(
        command, stdin=script, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    ) as proc:
        try:
            expected = 100 if phase == "seed" else seconds * 5
            for packet in packets(proc.stdout, expected, start + seconds + 15):
                elapsed = round((time.monotonic() - start) * 1000, 3)
                yield b'{"relayMs":%g,"bytes":%d,"frame":' % (elapsed, len(packet) + 1) + packet + b"}\n"
            if proc.wait(timeout=5):
                raise ValueError("peer exit")
        finally:
            if proc.poll() is None:
                proc.kill()


def io_snapshot(processes):
    rows = {}
    for pid in processes:
        with open(f"/proc/{pid}/io", encoding="ascii") as source:
            rows[pid] = {key.rstrip(":"): int(value) for key, value in map(str.split, source)}
    return rows


def idle_sample(webkit_pids):
    # The browser already sent the request. No traffic is produced until
    # after this interval, and neither the GTK host nor ssh is included.
    start = time.monotonic()
    first = io_snapshot(webkit_pids())
    time.sleep(2)
    last = io_snapshot(webkit_pids())
    if not first or first.keys() != last.keys():
        raise ValueError("changed WebKit processes")
    return {
        "windowMs": round((time.monotonic() - start) * 1000),
        "processes": len(first),
        **{key: sum(last[pid][key] - row[key] for pid, row in first.items())
           for key in ("rchar", "wchar", "syscr", "syscw", "read_bytes", "write_bytes")},
    }


def handler(base, seconds, pairs, webkit_pids):
    if not 1 <= pairs <= 3 or seconds not in (4, 20):
        raise ValueError("invalid comparison length")
    token = secrets.token_hex(24)
    plan = iter(["seed"] + ["live", "reconnecting", "restored", "idle"] * (pairs * 2))
    guard = threading.Lock()

    class Relay(base):
        def do_POST(self):
            # Only the benchmark entry point receives this capability. No
            # page can choose a command, peer, path or number of samples.
            if self.path != "/fleet" or self.headers.get("X-Fleet") != token:
                self.send_error(404)
                return
            with guard:
                phase = next(plan, None)
                if phase is None or self.headers.get("X-Phase") != phase:
                    self.send_error(409)
                    return
                self.connection.settimeout(10)
                self.send_response(200)
                self.send_header("Content-Type", "application/x-ndjson")
                self.send_header("Connection", "close")
                self.end_headers()
                try:
                    if phase == "idle":
                        self.wfile.write(json.dumps(idle_sample(webkit_pids)).encode())
                    else:
                        for item in stream(phase, seconds):
                            self.wfile.write(item)
                        self.wfile.write(b'{"end":true}\n')
                except (OSError, ValueError, subprocess.SubprocessError) as error:
                    print(f"fleet {phase} failed ({type(error).__name__})", file=sys.stderr)
                    # The browser rejects a missing end marker.

    return Relay, {"key": token, "seconds": seconds}
