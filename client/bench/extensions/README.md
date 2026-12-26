# Session list extension comparison

This opt-in Linux benchmark uses the client's locked dependencies, WebKitGTK
4.1, GTK 3, PyGObject and Xvfb. Run from the repository root. Allow several
GiB for the browser. The runner prints JSON to stdout and removes its private
build, browser profile and report on exit. Use `agent-tmp run --` before the
command where available.

```sh
client/node_modules/.bin/tsc --project client/bench/extensions/tsconfig.json
bash client/bench/extensions/run.sh 3
```

## Local comparison

Choose 1–5 pairs (default 3). The page mounts the production SessionList on
one synthetic catalog with 100 computers, 500 projects and 50,000 sessions.
Each pair compares the same Background package disabled and enabled, reversing
order on alternate pairs. Only the IPC boundary is simulated. The fixture
never launches the desktop app, an agent or a network peer.

Each mount warms up with 24 arrow keys. It then dispatches 48 synthetic
arrow keys in each of three states, with all computers live, 20 reconnecting,
then all restored. Every key must move selection to a visible, mounted row.
Background counts must follow 5,000 → 4,000 → 5,000. The extra view is
opened and cleared only after all the timed sequences.

- `trials` preserves each run. `pooled` summarizes individual samples per
  condition and state. Percentiles use nearest rank. Check sample counts
  and run-to-run variation before interpreting differences.
- `inputMs` measures from dispatch through the synchronous handler, the next
  animation callback and the following message task. These are synthetic
  browser timings. Xvfb cannot establish display or native input latency.
  `updateMs` times only the synchronous connection change.
- `idle` records a one-second window after settling. Any simulated command
  during this window fails the run. Each mount must issue one package read,
  hold one package subscription and release it on disposal. `setupCommands`
  includes the warm-up. Compare `viewportHeight` when the filter changes
  the number of visible rows. `inputAndConnectionCommands` excludes setup, the
  additional view check and cleanup. The browser's shared window
  visibility listener lasts for the page lifetime.

The runner's final process sample covers WebKit after the last unmount.
The command counters measure renderer requests only. No disk, network,
native service or whole-application performance can be inferred from them.

## Sustained traffic from a Mac

Run this comparison on Linux with a trusted, noninteractive SSH alias
`mac` for a **different physical computer** running Darwin. The Mac needs
`/usr/bin/python3` (tested with Python 3.9). Check the local protocol
controls, then opt in to either the short smoke test or the full run.

```sh
python3 -B -m unittest discover -s client/bench/extensions
agent-tmp run -- bash client/bench/extensions/run.sh --mac-smoke
agent-tmp run -- bash client/bench/extensions/run.sh --mac
```

The sender runs directly from SSH stdin with isolated Python settings.
No server, package, checkout or fixture is installed on the Mac. It reads
only the SSH connection information needed to reject loopback and same-IP
peers. Forwarding and connection sharing are disabled. The Linux benchmark
uses its existing private HTTP origin to relay the stream to WebKit. It
starts a fresh SSH connection for the initial catalog and each measured
phase. It accepts no address or shell command from the page. A failed
connection, unexpected frame, missing end marker, stale badge, lost
selection, missing character or unexpected desktop request fails the run.
There is no fallback to generated local traffic.

The real link carries synthetic session data. The Mac supplies the entire
50,000-row catalog in 100 batches. Each trial starts with the production
session list and a fresh package subscription. The same Background
package is installed in both conditions. Only its enabled flag changes.
The first and third pair start disabled. The middle pair starts enabled.
The full comparison uses three 20-second phases per condition per pair,
about six minutes of scheduled traffic plus setup and idle sampling. The
smoke test uses one pair and four-second phases. Allow 12 minutes for the
full browser run. Run with unrelated CPU and I/O loads quiet.

| Phase | Synthetic computers | Upserts per second |
| --- | --- | ---: |
| Live | 100 online | 500 |
| Reconnecting | 80 online, 20 reconnecting | 400 |
| Restored | 100 online | 500 |

Five times a second the sender changes one row per connected computer.
Adjacent frames flip and restore the same rows, varying the set of
projects across the trial. The browser applies each frame to the normal
catalog and grouping stores, checks the row values and reconciles both
the list counts and the enabled package's visible badge. Across the full
run this exercises 1,800 frames and 168,000 upserts after the seed.

The first half of each phase sends 72 arrow keys to the session list.
The second half types 72 characters into the production Composer using
WebKit's text insertion path. Both the actual textarea value and the
composer store must match after each character. Native composer open/edit
and voice availability are handled by the test IPC boundary. No message
is submitted. The smoke test uses 12 inputs per half. The benchmark rejects
an input phase that did not overlap enough distinct delivered frames.

### Reading the network report

- `pooled.comparisons` groups individual samples by phase, input and
  activation. `deltaPct` is the change in dispatch-to-next-animation-frame
  p95 relative to disabled. `withinFivePercent` checks the proposed ≤5%
  increase separately for each comparison. This goal is reported even
  when exceeded. Inspect all three paired trials for variability.
- `dispatchDelay` is the offset from the requested timer deadline to
  dispatch. Timer rounding can make it slightly negative. `synchronous`
  measures the handlers, `nextFrame` the next animation callback, and
  `nextTask` the following task. These are browser timings under Xvfb.
- Each trial includes per-phase input distributions, synchronous
  `applyMs`, application payload bytes and frame counts. `setupMs` runs
  from SSH launch to the first complete frame on Linux. `relativeLagMs`
  is elapsed browser time since its first frame minus elapsed Mac sender
  time. It shows a growing backlog without requiring synchronized clocks.
  Neither measure isolates wire latency.
- `idle.io` samples Linux `/proc/PID/io` for the WebKit web, network
  and GPU processes while the list is mounted and the sender is stopped.
  The sampling interval is about two seconds. `rchar` and `wchar` include
  pipes and sockets. `read_bytes` and `write_bytes` are kernel storage
  counters. The GTK host, Xvfb and native desktop are outside the sample.
  `idle.calls` must stay empty. The page also counts browser errors and
  unhandled rejections.

This is one real SSH link carrying 100 simulated computer identities.
The 20 reconnects are synthetic connection-state transitions. The test
cannot establish 100-link fan-out, native Watch or Tauri throughput,
operating-system keyboard latency or physical display performance.

### Mac to Arch run on 2026-12-26

The full run on WebKitGTK 2.54.5 under Xvfb **missed the proposed 5%
goal after reconnection**. All three navigation pairs were slower with
the Background view enabled in that phase. Two of three typing pairs
were slower there as well. The other phases varied substantially across
pairs. These measurements warrant a follow-up that separates catalog
application, extension badge updates, layout and frame scheduling before
attributing the change to a particular component.

Each cell gives disabled / enabled dispatch-to-frame p95 in milliseconds.
Each pair used 72 inputs per condition and phase. Pooled p95 uses 216
individual samples per condition and phase.

| Phase and input | Pair 1 | Pair 2 | Pair 3 | Pooled | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Live navigation | 24.96 / 40.40 | 31.04 / 21.92 | 57.90 / 20.50 | 46.38 / 22.66 | −51.1% |
| Live typing | 26.36 / 36.86 | 43.30 / 22.52 | 46.84 / 22.58 | 37.90 / 22.58 | −40.4% |
| Reconnecting navigation | 24.96 / 23.10 | 33.70 / 21.82 | 46.24 / 26.62 | 35.50 / 23.56 | −33.6% |
| Reconnecting typing | 17.44 / 16.84 | 18.90 / 16.70 | 27.30 / 29.74 | 19.98 / 20.36 | +1.9% |
| Restored navigation | 29.04 / 30.72 | 25.36 / 39.72 | 37.90 / 56.66 | 30.78 / 40.20 | +30.6% |
| Restored typing | 17.56 / 26.14 | 35.56 / 17.70 | 22.78 / 31.64 | 23.48 / 28.90 | +23.1% |

The run took 6 minutes 36 seconds. The sender delivered a 16,014,812-byte
seed and 54,296,400 bytes of changes over 356.5 seconds of active delivery.
All 1,800 update frames and 168,000 upserts passed the checks. The page
reported zero browser errors and unhandled rejections. Neither condition
issued idle IPC or changed WebKit's physical read or write counters.
Logical reads / writes totaled 34,456 / 43,144 bytes over 6.176 seconds
disabled and 34,933 / 43,736 bytes over 6.152 seconds enabled.

### Balanced input timing control

The original schedule requested each input 132.639 ms after the preceding
one, close to two thirds of the 200 ms update interval. Every three inputs
the requested time moved about 2.08 ms earlier relative to the sender.
A key that waits for a batch before dispatch can show a shorter
dispatch-to-frame measurement than a key dispatched just before a batch.
The first run's restored typing handler took about 2.1 ms at p95 in both
conditions, while the dispatch delay rose from 10.0 to 16.1 ms. The batch
and input measurements in that run were separate distributions, so they
cannot identify how often these events overlapped.

The optional balanced control records those overlaps and keeps the original
comparison available. The following commands verify the schedule with
Node 24 or later and run the control on the test Arch machine. CPU IDs
0–7 here are eight distinct physical cores sharing an L3 cache. On other
hosts choose an appropriate CPU set or omit `taskset`.

```sh
node --test client/bench/extensions/schedule.test.mjs
agent-tmp run -- taskset -c 0-7 bash client/bench/extensions/run.sh --mac-balanced
```

In each ten-second half, all 72 requested times land in distinct,
equal-width subdivisions of a 200 ms update period. The
[fixed schedule](schedule.ts) repeats twelve slots over eight sender
ticks with a six-step permutation. The permutation changes between pairs
and input modes. Each enabled / disabled pair uses identical requested
times. Actual delivery depends on the network and WebKit. Every sample
counts toward the same ≤5% dispatch-to-frame p95 goal, including delayed
inputs. Each condition must produce exactly 216 inputs per phase and mode.
The comparison preserves the real viewport difference from the extra
filter row.

Each phase includes a `trace` in milliseconds. Browser times are relative
to the first packet observed by the page.

| Array | Values in order |
| --- | --- |
| `navigation`, `typing` | Scheduled time, dispatch time, next frame callback, next task |
| `batches` | Browser arrival, application start, application end, elapsed sender time, elapsed relay time from first packet |

The pooled `overlap` counts `dueDuringApply` when the scheduled time
falls inside a synchronous batch application and `applyBeforeFrame` when
a batch starts between actual dispatch and the next frame callback.
These counts can overlap. They never filter the input samples.

### Balanced Mac to Arch run on 2026-12-26

The 6 minute 31 second control met the **pooled ≤5% goal in all six
comparisons**. The largest increase was 0.52 ms for live typing.
Individual pairs still varied, including increases above 5% for live
typing in pair 3 and restored typing in pair 1. The table retains each
pair and the same dispatch-to-frame p95 in milliseconds, disabled / enabled.

| Phase and input | Pair 1 | Pair 2 | Pair 3 | Pooled | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| Live navigation | 20.78 / 17.80 | 16.22 / 16.40 | 17.96 / 17.80 | 17.74 / 17.60 | −0.8% |
| Live typing | 15.92 / 15.92 | 15.22 / 14.14 | 15.40 / 16.24 | 15.40 / 15.92 | +3.4% |
| Reconnecting navigation | 19.08 / 18.28 | 17.92 / 16.30 | 18.12 / 18.00 | 18.12 / 17.90 | −1.2% |
| Reconnecting typing | 15.70 / 16.00 | 15.58 / 16.00 | 16.20 / 15.60 | 15.90 / 15.82 | −0.5% |
| Restored navigation | 18.80 / 18.08 | 17.58 / 16.94 | 17.94 / 18.14 | 18.12 / 18.02 | −0.6% |
| Restored typing | 15.36 / 16.24 | 16.12 / 16.16 | 16.20 / 15.26 | 16.10 / 16.02 | −0.5% |

Recomputing from the trace confirmed all 2,592 inputs, 1,800 frames,
all 12 pooled dispatch-to-frame p95 values and every overlap count.
The run applied 168,000 upserts.
The list measured 701 px disabled and 664 px enabled. Both conditions
had zero idle IPC calls and zero physical storage bytes read or written
by WebKit. Each had 6.113 seconds of mounted idle sampling. Logical
reads / writes totaled 34,904 / 43,736 bytes disabled and 34,992 /
43,848 bytes enabled. The page reported no errors or unhandled rejections.

The control used WebKitGTK 2.54.5 under Xvfb with the CPU affinity above.
Other jobs were allowed to run, including on sibling hardware threads.
The control also included changes to catalog indexing, count invalidation
and scope calculation. These code changes, CPU placement and input timing
all differed from the first run. The two runs cannot establish which
change accounts for the difference between them.
