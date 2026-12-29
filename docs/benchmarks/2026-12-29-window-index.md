# New sessions during window startup and index publication, 2026-12-29

The [previous trial](2026-12-29-session-start.md) showed two different
delays. The desktop could already have the new row while the window was
loading. The index worker could still be copying the saved catalog after
the person saw the row. These tests keep the two costs separate.

## Reproduction

Use the isolated scripted Codex fixture with a warm desktop service, a
live anchor and 10,000 saved sessions with short distinct transcripts.
Each invocation creates its own home, server and counted index worker.
Every other launch also races an atomic presence heartbeat. Use release
binaries with the same benchmark probes in both windows.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 10000 --rounds 6 --settle 6
for stage in opening ready
do
  xvfb-run -a -s '-screen 0 1600x1080x24' python3 -B scripts/bench/session-start.py \
    --hgs "$cli" --gui "$gui" --window-state "$stage" --saved 10000 --rounds 3 --settle 4
done
```

The default window delay remains two seconds. With `opening` the driver
can launch as soon as the probe reports its initial row count. With
`ready` it waits for the full prior row count and two consecutive frames
with a hit-tested badge. `catalog_ms` and `ready_ms` start at probe
initialization, excluding process startup. `launch_ms` includes the
heartbeat delay where applicable. The selected frame time starts at
launch. It requires the complete expected row count, selection and a
matching visible badge under the hit test on two consecutive frames.
It reports the first of those frames. A partial list may be usable earlier.

The window reports cumulative batch counts and row deliveries, including
repeats, JSON decode, scheduling delay and synchronous application time
for batches with upserts or replacement rows. `long` counts applications
over 50 ms. It excludes layout after the call and unrelated browser tasks.
Only a matching batch has per-row transport timing. The final roster
can complete in a different batch from the one delivering the new key.

## Arch index

Two six-launch series per release CLI in candidate, control, control,
candidate order. The control was Dev 6624 (`bb250523e`). This comparison
isolated the index change before the additional Watch guard. The worker
counts include background work sampled through 700 ms after each launch
check completed. Neither build needed a census or changed the desktop
source generation in the sampled intervals.

| 12 launches per build | Copied rows | Median idle to index | Median launch to index | Median launch to desktop | Longest to desktop | CPU PSI some |
|---|---:|---:|---:|---:|---:|---:|
| Dev 6624 | 120,042 | 381 ms | 762 ms | 497 ms | 2,038 ms | 1.07–13.42% |
| Single insertion | 0 | 6 ms | 405 ms | 554 ms | 908 ms | 0.97–20.02% |

The improvement is in background work and index freshness. The desktop
median did not improve. It can already display a verified early launch.
A separate compatibility check kept the old Watch and desktop with the
new debug worker for four launches. All four avoided copying and retained
the visible source generation. Holding back a required receipt for 190 ms
in a small fixture forced the expected fallback on both launches.

## WebKitGTK

An isolated production SessionList with one project, 10,000 paused rows
in ascending rank and adaptive pages took 4,093 and 4,956 ms on the
control, 1,874 and 1,556 ms with block reuse. Synchronous single insertion
took 71 and 68 ms versus 7 and 9 ms. Order was control, candidate,
candidate, control. CPU PSI some over each run was 17–27%. This test used
decoded rows. With shuffled ranks, more blocks can change.

The complete Xvfb windows used the same Dev 6624 CLI for both variants,
the same build configuration and a fresh window per launch. Each of the
four runs in the same order used three launches per window state. The
candidate also reported the final project header count. Eleven of its
twelve trials ended with two headers, where both versions can already
reuse project blocks. All trials started with zero rows.

| Six trials each | Median time to ready | Median launch to selected frame | Range to frame | Launch CPU PSI some |
|---|---:|---:|---:|---:|
| Opening, control | | 2,571 ms | 1,520–3,317 ms | 5–13% |
| Opening, block reuse | | 2,487 ms | 1,588–3,600 ms | 4–28% |
| Ready, control | 2,319 ms | 990 ms | 774–1,115 ms | 6–22% |
| Ready, block reuse | 3,024 ms | 1,028 ms | 992–4,058 ms | 7–75% |

Two ready trials overlapped severe host contention. CPU PSI some during
window load was 75% and 77%, time to ready 9.61 and 11.52 s, and launch
to frame 4.06 and 2.69 s. The other four candidate windows took 2.28–3.13 s
to become ready and 992–1,037 ms to show the selected row. The full-window
sample does not establish a general speedup. It still shows long apply
calls. Keep host pressure and project layout in future comparisons.

With both changes together, five launches during startup took 2.54–5.71 s
to the selected frame, compared with 0.75–1.10 s for five launches after
the list was ready. One heartbeat trial at 40% CPU pressure copied 10,003
rows for a membership check. The new binding was already indexed at 732 ms
and the selected frame arrived at 5,462 ms. The count alone cannot show
that this background copy caused the delay.

A second comparison used the revised CLI for both windows and reversed
the order to candidate, control, control, candidate. All 24 launches had
zero copied rows. The opening medians were 2,296 ms for the candidate
and 2,051 ms for the control. CPU PSI some reached 16% and 6% respectively.
Ready launches took 768 and 757 ms at the median, with prior window
readiness at 1,955 and 1,957 ms. The two-header path remained broadly
similar. The one-project benefit should be evaluated separately.

## Mac

The installed Dev 6624 CLI copied 70,029 rows in six launches at 10,000
saved sessions. A first candidate still copied 100,050 in eight launches.
The native stream often delivered a key without the matching marker by
the second drain. An experiment gave a pending single-key marker up to
850 ms from creation outside the gate. There were still five intervals
with a feed behind, two missing-key censuses and one index delay over
eight seconds. The extra wait was dropped.

One subsequent eight-row fixture in that experiment reported a missing
or changed key after its first launch had appeared at 411 ms. The check
did not distinguish those cases at the time. Repeating 24 launches on
each binary did not reproduce it. A separate review found that a walk
could forget a launch sent before it started or after a pending admission.
The first complete result now checks these additions too. A conflicting
result is retried once with sampling closed so an exit can still be shown.
A deterministic test covers this sequence. The single Mac observation
does not identify which path lost the key.

A temporary release probe on the revised worker logged drain counts and
rejection reasons. With other work running, 10 launches at 10,000 saved
sessions had three copies (30,010 rows) and seven missing-key censuses.
Two failed redrains had one key and only zero or four entries. The event
page was far from full. Median desktop delivery was 1,106 ms and median
index publication 3,004 ms. All ten keys and another 15 in a small
fixture retained their identity and desktop generation at the checks.
The census cost precludes claiming a Mac index speedup.

Use the unbundled local build for Mac window trials. Its separate
identity lets the installed GUI keep its exclusive instance. The control
with the original two-second delay and concurrent work showed four
selected rows in 1.09–1.37 s. The first appeared at 1.37 s while index
publication took 15.75 s with three additional stream starts.

With the new probe and list code, the control CLI, a single project
header and a concurrent build, four Mac windows became ready in
1.37–2.16 s from probe start. The next launch took 1.45–4.99 s to a
visible selected row, including 1.29–4.62 s before the service showed
the row. Service to frame took 157–369 ms. Each interval included a
missing-key census. The slowest had three additional stream starts
and 21.73 s to the current index. These are contention measurements.
Readiness begins after the fixture's initial desktop snapshot and
excludes that warmup, which itself can take over a minute.

The Mac locked again during the 10,000-row opening probes. Both reached
the desktop service but timed out without a verified frame. Exclude these
attempts from frame comparisons.

During native test failures the system event daemon occupied about one
core with over 5 GB resident. A separate C probe opened a private stream
with file events, watch-root and no-defer flags, 5 ms latency and a serial
dispatch queue. It renamed a new empty marker, flushed the stream and
waited for a callback, five times with 70 ms gaps. Stream startup took
191 ms. The writes took 0.4–0.6 ms and the callbacks arrived after
1,217, 260, 241, 301 and 291 ms. This reproduces late notification
without running Zerus inside the probe. It does not identify the source
of system load. Check the native stream independently before attributing
future outliers to the window or changing the writer deadline.
