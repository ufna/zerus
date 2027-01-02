#!/usr/bin/env python3
"""Compare a real detached launch, its first desktop row and the certified snapshot."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, ExitStack, nullcontext
import json
import os
from pathlib import Path
from queue import Empty
import runpy
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
live = runpy.run_path(str(HERE / "live-status.py"))
scale = runpy.run_path(str(HERE / "watch-scale.py"))
quiet_host = runpy.run_path(str(HERE / "host_load.py"))["quiet_host"]


def heartbeat(state, isolated):
    # The service owns the presence fence. Simulate the same file event
    # in either location and exercise CLI writes in listing-membership.py.
    folder = state / "presence-v1" if isolated else state
    marker = state / "listing-metadata/.hgs-display-barrier"
    before = marker.stat().st_mtime_ns if sys.platform == "darwin" and not isolated else None
    with tempfile.NamedTemporaryFile(mode="w", dir=folder, delete=False) as temp:
        json.dump(dict(idle_seconds=500, locked=True, written_at=time.time()), temp)
    Path(temp.name).replace(folder / "desktop-presence.json")
    if before is not None:
        live["wait_for"](lambda: marker.stat().st_mtime_ns != before, [], timeout=10)
    time.sleep(.24)


def launch(fixture, tag, token, executable):
    fixture.hgs("codex", "p", "--new", "-n", tag, "-d", "--launch-id", token, executable=executable)
    return time.monotonic()


def control_turn(number):
    # Balance launch order and alternating presence writes in each block.
    return "ABBABAAB"[number % 8] == "A"


def catalog_row(db, key):
    return db.execute("""SELECT g.rows, r.json, s.generation FROM desktop_catalog_sources s
        JOIN desktop_catalog_generations g ON g.id=s.visible
        LEFT JOIN desktop_catalog_rows r ON r.generation=g.id AND r.key=?
        WHERE s.computer='' AND s.complete=1""", (key,)).fetchone()


def background_turn(fixture, db, children):
    """Make two distinct changes to a listed run before launching the new one."""
    name = "codex/p/anchor"
    key = "run:" + fixture.binding(name)["run_id"]

    def observed(activity):
        row = catalog_row(db, key)
        if not row or not row[1]:
            return False
        value = json.loads(row[1])
        if value["name"] != name or "run:" + value["run_id"] != key:
            raise RuntimeError("Unexpected background session identity")
        return value.get("activity") == activity

    live["wait_for"](lambda: observed("idle"), children)
    for state in ("busy", "idle"):
        fixture.t("send-keys", "-t", "=" + name + ":", state, "Enter")
        live["wait_for"](lambda: observed(state), children)


def journal_hint(db, session):
    """First durable event under this launch's new, unique session identity."""
    return db.execute("SELECT 1 FROM events INDEXED BY events_session WHERE name=? LIMIT 1",
                      ("session:" + session,)).fetchone() is not None


def delay_first_event(script):
    """Only delay the synthetic provider's initial hook, after CLI setup."""
    start = 'event("SessionStart")\nfor line in sys.stdin:'
    if script.count(start) != 1:
        raise RuntimeError("Cannot locate the private agent's first event")
    return script.replace(start, 'time.sleep(int((home / "boot-delay-ms").read_text()) / 1000)\n' + start)


def source(db):
    row = db.execute("SELECT generation, complete FROM desktop_catalog_sources WHERE computer=''").fetchone()
    return row or (None, False)


def frame_times(event, wall):
    """Only attach batch timing when the WebKit probe matched the exact row."""
    result = {"frame": round(event["first"] - wall, 1), "applied": round(event["applied"] - wall, 1)}
    if batch := event.get("batch"):
        for key in ("received", "decoded", "applying"):
            result[key] = round(batch[key] - wall, 1)
        if "rows" in batch or "ms" in batch:
            rows, ms = batch.get("rows"), batch.get("ms")
            if type(rows) is not int or rows < 1 or type(ms) is not int or ms < 0:
                raise RuntimeError("Invalid launch batch measurement")
            result.update(batch_rows=rows, batch_ms=ms)
    if "totals" in event:
        result["to_frame"] = event["totals"]
    if "arrival" in event:
        arrival = event["arrival"]
        if not (wall <= arrival["at"] <= event["applied"] and 0 < arrival["rows"] <= event["rows"]):
            raise RuntimeError("Unexpected launch arrival")
        result["arrival_ms"] = round(arrival["at"] - wall, 1)
        result["arrival_rows"] = arrival["rows"]
        result["roster_wait_ms"] = event.get("selectedAt", event["applied"]) - arrival["at"]
    return result


def native_arrival(sample, wall):
    """Local native timestamps are independent of WebKit's first callback."""
    phases = ("advanced", "baseline", "journal", "push", "pull")
    if type(sample.get("pages")) is not int or sample["pages"] < 0:
        raise RuntimeError("Missing native page count")
    values = {k: sample.get(k) for k in phases if sample.get(k) is not None}
    if ("push" not in values or "pull" not in values or
            any(type(n) is not int or n <= 0 for n in values.values()) or
            values["push"] + 1 < wall or values["push"] > values["pull"] or
            values.get("journal", 0) > values["push"]):
        raise RuntimeError("Invalid native launch sequence")
    # The window may have started its walk before the driver launched.
    counts = {"pages": sample["pages"]}
    if "checks" in sample or "prefix" in sample:
        checks, prefix = sample.get("checks"), sample.get("prefix")
        if (type(checks) is not int or not 0 <= checks <= 2 or
                type(prefix) is not int or not 0 <= prefix <= 128 or (prefix and not checks)):
            raise RuntimeError("Invalid native early read counts")
        counts.update(checks=checks, prefix=prefix)
    return {**counts, **{k: round(n - wall, 1) for k, n in values.items()}}


def visible_neighbours(sample):
    """Keep only aggregate counts, with no row identities in the report."""
    fields = ("frames", "missing", "changed", "entered", "otherProject", "moved")
    if (not isinstance(sample, dict)
            or any(type(sample.get(k)) is not int or sample[k] < 0 for k in fields)
            or sample["frames"] <= sample["changed"]
            or sample["missing"] + sample["moved"] > sample["frames"]
            or sample["otherProject"] > sample["entered"]
            or (not sample["changed"] and sample["entered"])):
        raise RuntimeError("Invalid visible neighbour counters")
    if "held" in sample or "loading" in sample:
        held, loading = sample.get("held"), sample.get("loading")
        if type(held) is not int or type(loading) is not int or not 0 <= held <= loading <= sample["frames"]:
            raise RuntimeError("Invalid project tail counters")
        fields += ("held", "loading")
    return {k: sample[k] for k in fields}


def native_neighbours(sample):
    """Only attribute a named page to the launch if the service honored it."""
    offered = sample.get("available")
    requested, searched = sample.get("requested"), sample.get("searched")
    rows = sample.get("rows")
    if (type(offered) is not int or not 1 <= offered <= 24
            or type(requested) is not bool or type(searched) is not bool
            or type(rows) is not int or not 0 <= rows <= 128
            or (requested and searched and rows > offered)):
        raise RuntimeError("Invalid launch window counters")
    return dict(available=offered, requested=requested, rows=rows if requested and searched else None)


def window_frame(event, result, state, count, wall):
    """Keep the first hit and require a second proof once all rows arrive."""
    if event["status"] == "missing":
        raise RuntimeError("Launched session was removed")
    if not event.get("selected") or event["first"] < wall:
        raise RuntimeError("Unexpected window selection")
    if state == "arrival":
        if (type(event.get("full")) is not bool or not 0 < event["rows"] <= count
                or event["full"] != (event["rows"] == count)
                or not wall <= event["arrival"]["at"] <= event["selectedAt"] <= event["applied"] <= event["first"]):
            raise RuntimeError("Invalid launch arrival or final roster")
        if "mounted" in event or "below" in event:
            mounted, below = event.get("mounted"), event.get("below")
            if (type(mounted) is not int or mounted < 0 or type(below) not in (int, float)
                    or not -1 <= below <= count * 10000):
                raise RuntimeError("Invalid launch viewport counters")
            result.setdefault("below_px", below)
            if event["full"]:
                result.setdefault("mounted", mounted)
                result.setdefault("full_below_px", below)
        if event["full"]:
            result.setdefault("full_frame", round(event["first"] - wall, 1))
            if "totals" in event:
                result.setdefault("to_full", event["totals"])
            if "badgeY" in event:
                result.setdefault("full_badge_y", event["badgeY"])
        elif "full_frame" in result:
            raise RuntimeError("Lost rows after the final roster")
    elif event["rows"] != count:
        raise RuntimeError("Unexpected window row count")
    if "frame" not in result:
        result.update(frame_times(event, wall))
        result["frame_rows"] = event["rows"]
        if "badgeY" in event:
            result["badge_y"] = event["badgeY"]


def window_signal(event, result, state, expected):
    """Wait for the requested stage before sending a launch to the CLI."""
    if event.get("started"):
        result["initial_rows"] = event.get("rows")
        if state != "delay" and "at" not in event:
            raise RuntimeError("The client lacks the window readiness probe")
        result["probe_start"] = event.get("at", live["now"]())
        return state != "ready"
    if "ready" in event and state == "ready" and "probe_start" in result:
        if event["rows"] != expected - 1 or not result["probe_start"] <= event["complete"] <= event["ready"]:
            raise RuntimeError("Unexpected pre-launch catalog")
        result["catalog_ms"] = event["complete"] - result["probe_start"]
        result["ready_ms"] = event["ready"] - result["probe_start"]
        result["to_ready"] = event["totals"]
        return True
    raise RuntimeError("Unexpected pre-launch window signal")


def cold_layout(root):
    """Remove only the previous window's rank file in the disposable fixture."""
    base = root / ("Library/Application Support" if sys.platform == "darwin" else ".local/share")
    removed = 0
    for bundle in ("com.hgdev.hgs-tray", "com.hgdev.hgs-tray.local", "dev.zerus.next"):
        path = base / bundle / "organization-layout.json"
        if path.exists():
            if not path.resolve().is_relative_to(root.resolve()) or path.is_symlink():
                raise RuntimeError("Layout outside the disposable home")
            path.unlink()
            removed += 1
    return removed


def window(args, fixture, tag, count, client):
    if not client:
        return nullcontext((None, None))
    phase = "" if args.window_state == "delay" else ":" + args.window_state
    return live["process"](fixture, [client], ZERUS_CLIENT_HGS=str(args.hgs),
                           ZERUS_CLIENT_DESKTOP_SERVICE="1", ZERUS_CLIENT_PERF="live-status",
                           ZERUS_CLIENT_PERF_LABEL=f"{tag}:{count}:select{phase}")


def check_visible(db, seen):
    """Keep earlier launches visible while slower walks replace the catalog."""
    if not seen:
        return
    placeholders = ",".join("?" for _ in seen)
    rows = db.execute(f"""SELECT r.key, json_extract(r.json, '$.name')
        FROM desktop_catalog_sources s JOIN desktop_catalog_rows r ON r.generation=s.visible
        WHERE s.computer='' AND r.key IN ({placeholders})""", tuple(seen))
    current = dict(rows)
    if current != seen:
        missing = len(seen) - len(current)
        renamed = sum(seen[key] != name for key, name in current.items())
        raise RuntimeError(f"A delivered launch disappeared or changed identity "
                           f"(missing={missing}, renamed={renamed}, source={source(db)})")


def service_times(event, wall, number):
    queue = event["queue_us"] / 1000
    write = event["write_us"] / 1000
    end = event["end_us"] / 1000 - wall
    watch = end - write - queue
    if event.get("launch") != number or min(watch, queue, write) < 0:
        raise RuntimeError("Unexpected launch delta or clock discontinuity")
    return dict(watch=round(watch, 1), service_queue=queue, service_write=write, service_end=round(end, 1))


def service_observation(reports, wall, number, optional):
    # Called only after desktop_idle and the certified row were observed.
    # A full replacement can deliver this key without a timed delta.
    try:
        report = reports.get(timeout=2)
    except Empty as error:
        if optional:
            return {"missing_watch_delta": True}
        raise RuntimeError("Missing Watch launch delta") from error
    return service_times(report, wall, number)


def trial(args, fixture, db, index, children, seen, number, token, reports, tag, journal=None):
    state = fixture.root / "state"
    name = "codex/p/" + tag
    count = args.saved + 2 + number
    race = number % 2 == 1
    receipt = state / "launches" / (token + ".json")
    held = state / "held-receipt.json"
    saved = None
    result = {"heartbeat": race}
    if args.agent_delay_ms:
        delay = args.agent_delay_ms[number % len(args.agent_delay_ms)]
        result["agent_delay_ms"] = delay
        (fixture.root / "boot-delay-ms").write_text(str(delay))
    if args.launch_project:
        result["launch_project"] = True
    executable = args.hgs
    if args.control_launcher:
        # Vary dispatch relative to the 250 ms pulse, outside the timed interval.
        time.sleep(.075 * (number // 4))
        control = control_turn(number)
        if control:
            executable = args.control_launcher
        result["launcher"] = "control" if control else "candidate"
    client = args.gui
    if args.control_gui:
        if control_turn(number):
            client = args.control_gui
        result["client"] = "control" if client == args.control_gui else "candidate"
    if args.cold_layout:
        result["removed_layouts"] = cold_layout(fixture.root)
    with window(args, fixture, tag, count, client) as (gui, messages), ThreadPoolExecutor(1) as pool:
        if gui:
            result["window_state"] = args.window_state
            startup_pressure = live["pressure_sample"]() if sys.platform == "linux" else None
            live["wait_for"](lambda: not messages.empty() and
                             window_signal(messages.get_nowait(), result, args.window_state, count), [gui], 60)
            if args.window_state == "delay":
                time.sleep(2)
            if args.background_turn:
                background_turn(fixture, db, children + [gui])
                result["background_turn"] = True
            if startup_pressure:
                result["startup_pressure"] = live["pressure_percent"](startup_pressure, live["pressure_sample"]())
        if race:
            heartbeat(state, args.isolated_presence)
        result["load"] = round(os.getloadavg()[0], 1)
        result["generation"], complete = source(db)
        result["complete_at_start"] = bool(complete)
        pressure = live["pressure_sample"]() if sys.platform == "linux" else None
        start = time.monotonic()
        wall = live["now"]()
        if gui:
            result["launch_ms"] = round(wall - result.pop("probe_start"), 1)
        task = pool.submit(launch, fixture, tag, token, executable)
        next_check = start

        def elapsed(at=None):
            return round(1000 * ((at if at is not None else time.monotonic()) - start), 1)

        def observe():
            nonlocal next_check, saved
            if time.monotonic() >= next_check:
                check_visible(db, seen)
                generation, complete = source(db)
                if not complete:
                    result.setdefault("incomplete", elapsed())
                if generation is not None and generation != result["generation"]:
                    result.setdefault("reconnected", elapsed())
                next_check = time.monotonic() + .1
            if task.done():
                result["cli"] = elapsed(task.result())
            # Fault injection in the private fixture only. Delay the proof
            # without a second journal event or changing the binding.
            if saved is not None and held.exists() and "idle" in result and elapsed() - result["idle"] >= args.hold_receipt_ms:
                held.rename(receipt)
                result["released"] = elapsed()
            if held.exists():
                record = saved
            elif not receipt.is_file():
                return
            else:
                record = json.loads(receipt.read_bytes())
            if not record.get("initial_run_id"):
                return
            if (record["name"], record["launch_id"]) != (name, token):
                raise RuntimeError("Wrong launch receipt")
            run = record["initial_run_id"]
            result.setdefault("receipt", elapsed())
            if journal and "hint" not in result and journal_hint(journal, record["session_id"]):
                result["hint"] = elapsed()
            if args.hold_receipt_ms and saved is None and task.done():
                saved = record
                receipt.rename(held)
            key = "run:" + run
            row = catalog_row(db, key)
            if row and row[1]:
                session = json.loads(row[1])
                if session["name"] != name or session["run_id"] != run:
                    raise RuntimeError("Unexpected desktop identity")
                seen[key] = name
                result.setdefault("desktop", elapsed())
                result.setdefault("delivered_generation", row[2])
                if row[0] == count and session.get("activity") == "idle":
                    result.setdefault("desktop_idle", elapsed())
            if gui:
                while not messages.empty():
                    event = messages.get_nowait()
                    if event.get("timeout"):
                        raise RuntimeError(event)
                    if "neighbours" in event:
                        if args.window_state != "arrival":
                            raise RuntimeError("Unexpected neighbour sample")
                        result.setdefault("neighbours", visible_neighbours(event["neighbours"]))
                    if "native_neighbours" in event:
                        if args.window_state != "arrival" or "native_neighbours" in result:
                            raise RuntimeError("Unexpected launch window sample")
                        result["native_neighbours"] = native_neighbours(event["native_neighbours"])
                    if "native" in event:
                        if args.window_state != "arrival" or "native" in result:
                            raise RuntimeError("Unexpected native launch sample")
                        result["native"] = native_arrival(event["native"], wall)
                    if "frame" in event:
                        window_frame(event, result, args.window_state, count, wall)
            try:
                path = live["binding_file"](state, name, record | {"run_id": run})
            except RuntimeError:
                return
            result.setdefault("binding", elapsed())
            binding = json.loads(path.read_bytes())
            if binding.get("activity") != "idle" or not binding.get("conversation_id"):
                return
            result.setdefault("idle", elapsed())
            stamp = live["binding_stamp"](path.stat())
            if not live["certified"](index, path.relative_to(state).as_posix(), run, "idle", stamp):
                return
            result.setdefault("index", elapsed())
            return ("cli" in result and "desktop_idle" in result and (not gui or "frame" in result)
                    and (args.window_state != "arrival" or "full_frame" in result)
                    and (not args.hold_receipt_ms or "released" in result))

        try:
            live["wait_for"](observe, children + ([gui] if gui else []), 90)
        except Exception:
            print("Incomplete", result, file=sys.stderr, flush=True)
            raise
        if pressure:
            result.update(live["pressure_percent"](pressure, live["pressure_sample"]()))
        if args.stages or args.optional_stages:
            result.update(service_observation(reports, wall, number, args.optional_stages))
        return result


def run(args, fixture):
    root = fixture.root
    state = root / "state"
    # Keep the new launch near the top of the second project when the
    # organization orders members by name. Retain a unique probe suffix.
    tags = [f"latency-{255 - i:02x}{secrets.token_hex(5)}" if args.launch_project
            else "latency-" + secrets.token_hex(6) for i in range(args.rounds)]
    if args.launch_project:
        projects = [dict(id="ungrouped", name="General", folders=[], sessions=[]),
                    dict(id="example", name="Example", folders=[],
                         sessions=[f"test\ncodex/p/{tag}" for tag in tags])]
        organization = dict(projects=projects, project_order=["ungrouped", "example"])
        subprocess.run([args.hgs, "swarm", "initialize"], input=json.dumps(organization),
                       env=fixture.env, text=True, stdout=subprocess.DEVNULL, check=True, timeout=30)
    anchor = fixture.start("codex", "anchor")
    binding = fixture.binding(anchor)
    if args.agent_delay_ms:
        agent = fixture.bin / "codex"
        agent.write_text(delay_first_event(agent.read_text()))
    scale["generator"](HERE.parents[1]).generate(root, args.saved, 0, with_jobs=False, distinct_transcripts=True)
    scale["disable_worker"](args.hgs, fixture.env, root)
    metadata = state / "listing-metadata"
    (metadata / "enabled").unlink(missing_ok=True)
    (metadata / "disabled").unlink()
    env = dict(fixture.env, ZERUS_WATCH_PROFILE="1")
    tokens = [str(uuid.uuid4()) for _ in range(args.rounds)]
    profile = {}
    if args.stages or args.optional_stages:
        profile["ZERUS_DESKTOP_LIVE_PROFILE"] = "launches:" + ",".join(tokens)

    def guard():
        return quiet_host(live) if args.quiet_host else nullcontext()

    with ExitStack() as stack:
        with guard() as startup_host:
            started = time.monotonic()
            worker, log = stack.enter_context(scale["counted_worker"](args.hgs, env, root, 120, prepared=True))
            service, reports = stack.enter_context(live["process"](
                fixture, [args.hgs, "desktop", "serve", "--background"], **profile))
            children = [worker, service]
            live["wait_for"](lambda: json.loads(fixture.hgs("desktop", "status", "--json"))["running"], children)
            paths = [state / "desktop/state.sqlite3", metadata / "certified/index.sqlite3"]
            live["wait_for"](lambda: all(p.is_file() for p in paths), children)
            db, index = [stack.enter_context(closing(sqlite3.connect(p.as_uri() + "?mode=ro", uri=True)))
                         for p in paths]
            startup = {}

            def warm():
                # The first accounting sample only proves the worker started.
                # A non-null cut follows an actual committed publication.
                if "publication_ms" not in startup:
                    report = scale["last_counter"](log, scale["WORKER_ACCOUNTING"])
                    if report and report["cut"]:
                        startup["publication_ms"] = round(1000 * (time.monotonic() - started), 1)
                row = catalog_row(db, "run:" + binding["run_id"])
                if row and row[0] == args.saved + 1 and row[1]:
                    startup.setdefault("catalog_ms", round(1000 * (time.monotonic() - started), 1))
                    return "publication_ms" in startup
            live["wait_for"](warm, children, 180)
            live["index_position"](fixture, {anchor: binding}, "idle")
            time.sleep(1)

        if startup_host:
            startup["host"] = startup_host

        def work():
            report = scale["last_counter"](log, scale["WORKER_ACCOUNTING"])
            return scale["listing_work"](report)

        startup.update(worker_cpu_ms=round(1000 * live["process_cpu"](worker)), work=work())
        journal = None
        if args.journal_hint:
            path = state / "events.sqlite3"
            journal = stack.enter_context(closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=.01)))
        seen = {}
        for i, token in enumerate(tokens):
            with guard() as host:
                before = work()
                cpu = live["process_cpu"](worker)
                result = trial(args, fixture, db, index, children, seen, i, token, reports, tags[i], journal)
            if host:
                result["host"] = host
            for _ in range(7):
                time.sleep(.1)
                check_visible(db, seen)
            result["work"] = scale["counter_delta"](before, work())
            result["worker_cpu_ms"] = round(1000 * (live["process_cpu"](worker) - cpu))
            if i == 0:
                result["startup"] = startup
            print(json.dumps(result), flush=True)
        for _ in range(10 * args.settle):
            time.sleep(.1)
            check_visible(db, seen)
        if len(seen) != args.rounds:
            raise RuntimeError("Missing or repeated launch key")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hgs", type=Path, required=True)
    control = parser.add_mutually_exclusive_group()
    control.add_argument("--control-launcher", type=Path,
                         help="Alternate only the launch command in one warm service (8 or 16 rounds)")
    control.add_argument("--control-gui", type=Path,
                         help="Alternate two client builds against one warm service (8 or 16 rounds)")
    parser.add_argument("--gui", type=Path)
    parser.add_argument("--cold-layout", action="store_true",
                        help="Start each window without saved ranks in the private home")
    parser.add_argument("--quiet-host", action="store_true",
                        help="Wait for a quiet Linux or macOS host and flag trials with builds or heavy load")
    stages = parser.add_mutually_exclusive_group()
    stages.add_argument("--stages", action="store_true", help="Require a timed Watch delta for each launch")
    stages.add_argument("--optional-stages", action="store_true",
                        help="Record a missing timed delta separately after verifying delivery")
    parser.add_argument("--journal-hint", action="store_true",
                        help="Measure the first journal event by exact session ID in the private fixture")
    parser.add_argument("--isolated-presence", action="store_true",
                        help="Simulate presence writes in the indexed worker's private directory")
    parser.add_argument("--window-state", choices=("delay", "ready", "opening", "arrival"), default="delay",
                        help="Dispatch after two seconds, once ready, or at opening. Arrival selects as soon as the key arrives")
    parser.add_argument("--saved", type=int, default=8)
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--agent-delay-ms", type=int, nargs="+",
                        help="Cycle through synthetic provider delays before the first session event")
    parser.add_argument("--launch-project", action="store_true",
                        help="Place the launches in a separate project after the saved rows")
    parser.add_argument("--background-turn", action="store_true",
                        help="Observe an existing agent go busy and idle while the arrival window loads")
    parser.add_argument("--settle", type=int, default=10, help="Seconds to check the final roster after all launches")
    parser.add_argument("--hold-receipt-ms", type=int, default=0,
                        help="Withhold the fixture receipt until this long after the idle binding appears")
    args = parser.parse_args()
    if args.quiet_host and sys.platform not in ("linux", "darwin"):
        parser.error("--quiet-host requires Linux with PSI or macOS")
    if args.cold_layout and not args.gui:
        parser.error("--cold-layout requires --gui")
    if args.background_turn and args.window_state != "arrival":
        parser.error("--background-turn requires --window-state arrival")
    if args.window_state != "delay" and not args.gui:
        parser.error("--window-state requires --gui")
    if not 0 <= args.settle <= 120:
        parser.error("Use 0–120 seconds of final observation")
    if not 0 <= args.hold_receipt_ms <= 2000:
        parser.error("Use 0–2000 ms of receipt delay")
    if args.agent_delay_ms and (len(args.agent_delay_ms) > args.rounds
                                or not all(0 <= delay <= 5000 for delay in args.agent_delay_ms)):
        parser.error("Use at most one delay per round, each 0–5000 ms")
    if not 0 <= args.saved <= 100000 or not 1 <= args.rounds <= 20:
        parser.error("Use 0–100000 saved rows and 1–20 launches")
    args.hgs = args.hgs.resolve(strict=True)
    if (args.control_launcher or args.control_gui) and args.rounds not in (8, 16):
        parser.error("Use 8 or 16 rounds for a balanced comparison")
    if args.control_launcher:
        args.control_launcher = args.control_launcher.resolve(strict=True)
    if args.gui:
        args.gui = args.gui.resolve(strict=True)
    if args.control_gui:
        args.control_gui = args.control_gui.resolve(strict=True)
        if not args.gui or args.gui.samefile(args.control_gui):
            parser.error("--control-gui requires a distinct --gui")
    tempfile.tempdir = "/private/tmp" if sys.platform == "darwin" else "/tmp"
    with live["private_fixture"](args.hgs, args.gui) as fixture:
        # A window can start a private content-search pass. Its 120 s
        # budget can outlive the last frame on large fixtures. Preserve
        # the usual teardown grace and wait for actual helper exit.
        if args.gui:
            fixture.HELPER_TIMEOUT += 120
        run(args, fixture)


if __name__ == "__main__":
    main()
