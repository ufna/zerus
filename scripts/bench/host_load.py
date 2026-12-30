"""Optional Linux and macOS load guard for session launch comparisons."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import os
from pathlib import Path
import subprocess
import sys
from threading import Event
import time
from typing import NamedTuple


# Linux truncates comm to 15 bytes. Do not collect command lines or paths.
TOOLS = {
    b"rustc", b"cargo", b"cc", b"gcc", b"g++", b"cc1", b"cc1plus", b"ld", b"lld",
    b"ld.lld", b"ld.gold", b"mold", b"ninja", b"make", b"cmake", b"swiftc",
    b"xcodebuild", b"go", b"compile", b"link", b"javac", b"esbuild", b"tsc", b"vite",
    b"hgs-test", b"npm ci", b"npm install", b"pnpm install", b"pytest",
}
PREFIXES = (b"cargo-", b"clang", b"swift-frontend", b"vitest", b"npm run build",
            b"npm run test", b"npm run check", b"pnpm run build")
PERIOD = .5


class Sample(NamedTuple):
    at: float
    building: bool
    ticks: int | None
    used: float


def build_tool(name):
    return name in TOOLS or name.startswith(PREFIXES) or name.endswith(b".test")


def compiling(proc):
    with os.scandir(proc) as processes:
        for entry in processes:
            if not entry.name.isdecimal():
                continue
            try:
                with open(entry.path + "/stat", "rb") as stream:
                    stat = stream.read(256)
            except (FileNotFoundError, ProcessLookupError):
                continue  # Exited between enumeration and stat.
            end = stat.rindex(b")")
            name = stat[stat.index(b"(") + 1:end]
            if stat[end + 2:end + 3] != b"Z" and build_tool(name):
                return True
    return False


def mac_sample():
    # -c limits comm to the executable name. macOS ps reports smoothed
    # per-process CPU percentages with 100% representing one logical CPU.
    data = subprocess.check_output(["/bin/ps", "-A", "-c", "-o", "state=,pcpu=,comm="],
                                   env={"LC_ALL": "C"}, timeout=2)
    tools = False
    used = 0
    if not data.strip() or not (cpus := os.cpu_count()):
        raise RuntimeError("Missing macOS CPU sample")
    for line in data.splitlines():
        state, cpu, name = line.split(None, 2)
        if not state.startswith(b"Z"):
            tools |= build_tool(name.strip())
            used += float(cpu)
    return Sample(time.monotonic(), tools, None, used / cpus)


def linux_sample(proc=Path("/proc")):
    tools = compiling(proc)
    with (proc / "stat").open() as stream:
        cpu = stream.readline(512).split()
    if len(cpu) < 9 or cpu[0] != "cpu":
        raise RuntimeError("Missing aggregate CPU counters")
    # Guest ticks already count towards user and nice. Exclude idle and iowait.
    ticks = list(map(int, cpu[1:9]))
    return Sample(time.monotonic(), tools, sum(ticks), sum(ticks) - sum(ticks[3:5]))


sample = mac_sample if sys.platform == "darwin" else linux_sample


def busy(start, end):
    if end.ticks is None:
        return end.used
    ticks = end.ticks - start.ticks
    used = end.used - start.used
    if not 0 <= used <= ticks or not ticks:
        raise RuntimeError("Invalid host CPU sample")
    return 100 * used / ticks


def pressure_ok(pressure):
    return not pressure or (pressure["cpu_some_pct"] < 20 and pressure["io_some_pct"] < 10
                            and pressure["memory_some_pct"] < 1)


def pressure_start(live):
    return live["pressure_sample"]() if sys.platform == "linux" else None


def pressure_end(live, start):
    return live["pressure_percent"](start, live["pressure_sample"]()) if start else {}


def preflight(live, timeout=300):
    start = time.monotonic()
    builds = 0
    while time.monotonic() - start < timeout:
        previous = sample()
        if previous.building:
            builds += 1
            time.sleep(PERIOD)
            continue
        pressure = pressure_start(live)
        total = 0
        for _ in range(4):
            time.sleep(PERIOD)
            current = sample()
            builds += int(current.building)
            if current.building or current.at - previous.at >= 2 * PERIOD:
                break
            load = busy(previous, current)
            if load >= 40:
                break
            total += load
            previous = current
        else:
            if total / 4 < 20 and pressure_ok(pressure_end(live, pressure)):
                return current, dict(wait_ms=round(1000 * (current.at - start)), wait_build_scans=builds)
    raise RuntimeError(f"No quiet host interval before launch ({builds} build samples)")


def monitor(stop, first):
    previous = first
    scans = 1
    builds = int(first.building)
    peak = gap = weighted = 0
    while True:
        done = stop.wait(PERIOD)
        current = sample()
        scans += 1
        builds += int(current.building)
        elapsed = current.at - previous.at
        gap = max(gap, elapsed)
        # A partial final interval can be only a few ticks long.
        if elapsed >= PERIOD / 2 or current.ticks is None:
            load = busy(previous, current)
            peak = max(peak, load)
            weighted += load * elapsed
        if done:
            break
        previous = current
    average = busy(first, current) if current.ticks is not None else weighted / (current.at - first.at)
    return dict(scans=scans, build_scans=builds, max_gap_ms=round(1000 * gap),
                busy_pct=round(average, 2), peak_pct=round(peak, 2),
                clean=not builds and gap < 2 * PERIOD and average < 30 and peak < 40)


@contextmanager
def quiet_host(live):
    first, info = preflight(live)
    stop = Event()
    with ThreadPoolExecutor(1) as pool:
        pending = pool.submit(monitor, stop, first)
        try:
            pressure = pressure_start(live)
            yield info
        finally:
            stop.set()
        psi = pressure_end(live, pressure)
        info.update(pending.result(), **psi)
        info["clean"] &= pressure_ok(psi)
