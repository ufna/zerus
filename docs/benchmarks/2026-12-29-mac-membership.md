# macOS presence heartbeats and the saved session index, 2026-12-29

## What causes the extra work

Every 30 seconds the desktop service atomically replaces
`desktop-presence.json` in the same directory as the original session
bindings. Watch treats presence as volatile metadata. The index worker
must still rule out an unseen addition, removal or replacement when
that directory changes. It checks the complete roster on a pinned
reader, releases the reader, and requires native delivery through a
new marker before refreshing the directory witness.

On Dev 6614 (`1df4ad80d`), a delayed marker could exhaust both empty
drains after about 200 ms. The worker marked the index unready and
started a new census. A second delay could then exhaust the two-second
delivery deadline during the census. This is separate from the
[cache events during initial projection](2026-12-29-mac-scan-cache.md).

An independent program monitored an empty temporary directory with
the same file event flags, a private dispatch queue and 5 ms latency.
It created and synced 32 unique files one at a time. In the first
series all writes finished within 3.7 ms. Three callbacks took more
than two seconds, and a fourth missed a five-second observation window.
In three other series it created a fresh root and bindings directory
for each trial, wrote a binding, flushed the stream and renamed a
marker into the metadata directory. All 64 pairs delivered the
binding before the marker. A prior isolated Rust test had seen a
marker without the key. Event order alone cannot certify membership.

## Matched trials

Use two release CLIs built from the same base. Each private worker
starts with eight distinct saved sessions. The harness synchronizes
the two writers before each atomic heartbeat and waits 1.3 seconds
after recovery. It polls SQLite at 70 ms intervals and checks the
root modification timestamp in the ready generation. The final
addition is outside the heartbeat counters. No live agent, GUI or
personal state is needed.

```sh
python3 -B scripts/bench/listing-membership.py --hgs "$candidate" --control "$base" --rounds 14
python3 -B scripts/bench/listing-membership.py --hgs "$candidate" --overlap --rounds 12
```

In the first Mac pair, the private driver checked the snapshot count.
This intermediate candidate contained the wait change only.
The checked-in harness also verifies every source key. These timings
measure the interval to a current directory witness, including polling.
They do not measure screen latency. A reader can serve a verified
page while that witness is pending.

| 14 heartbeats | Missing-key censuses | Additional stream starts | Generation | Revision | Longest refresh | Final addition |
| --- | ---: | ---: | --- | --- | ---: | ---: |
| Dev 6614 | 10 | 1 | 2 to 13 | 16 to 104 | 6.49 s | 2.24 s |
| Wait change only | 2 | 0 | 2 to 4 | 16 to 32 | 3.97 s | 2.22 s |

Both workers reported zero copied rows. Their census counts reveal
work that the copy counter misses. During this pair an independent
32-write probe observed two delays over two seconds with a maximum
of 4.15 s. The longest write took 4.5 ms.

The final pair used Dev 6616 (`852771e77`) and a private release
build from the same commit with both changes below. The workers
completed startup at different generations. Counts start after the
initial ready observation and a two-second settling interval.

| 14 heartbeats | Missing-key censuses | Additional stream starts | Generation / revision | Heartbeats sampled unready | Median | Longest | Final addition |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| Dev 6616 | 10 | 1 | 1 / 8 to 12 / 96 | 10 | 1.27 s | 5.14 s | 2.41 s |
| Final candidate | 0 | 0 | 2 / 16 throughout | 0 | 0.92 s | 1.92 s | 2.34 s |

Neither worker cloned any rows. The main gain was retaining the
existing index while awaiting a callback. The final addition made
both indexes temporarily unready. The tests sample readiness and
cannot exclude transitions shorter than the polling interval.

On Arch the initial 12 replacements left the generation and revision
unchanged. A second run with the exact key check kept generation 1
and revision 8 for all eight replacements. It observed the ninth
session on the next poll. No Linux scheduling change was needed.
Two parallel Arch workers on Dev 6616 repeated 14 replacements each
while another build ran. Both stayed on generation 1 and revision 8,
with zero censuses, copies or observed unready samples. The longest
observed refresh was 73 ms at 70 ms polling. Host CPU, I/O and memory
PSI some percentages over the run were 1.42, 1.04 and 0 respectively.

## An addition during the heartbeat

The overlap variant waits for the marker file to change, then writes
a new session 240 ms later without notifying the index. It records
whether the directory witness was still pending on a ready generation
just before the write. A fast callback can beat the addition.

The intermediate candidate exposed a correctness issue. In a diagnostic
repeat, generation 3, revision 16 reported the new root modification
and change times while still containing eight of nine keys. A membership
clone had copied the old rows. Generation 4, revision 17 recovered the
ninth key after native notification. The benchmark rejects a current
directory stamp over an incomplete roster even if a later read recovers.

The final change forces a census when the pinned roster fails to match
and no native key explains the change. It also checks the directory
stamps sampled before sending a marker against those at the end of
each certified census or clone. A change during the scan requires a
new marker before publishing. This keeps late events in the same scan.

All 12 final overlap trials and one separate addition passed the
exact source check. Nine additions landed while the worker was
still ready with an outdated directory stamp. Eleven trials saw
an unready sample after the write. The longest wait was 5.65 s.
These writes bypass the normal publisher and deliberately remove
the proof needed for cheap reuse. Over the 12 trials the worker
recorded 10 missing-key censuses, two extra stream starts and
32 cloned rows. Correct recovery here still costs time.

## Ordinary Watch updates

A Mac smoke test ran during a test build, in control, candidate,
candidate, control order. Each trial switched eight live sessions
together eight times alongside 200 saved sessions. Independent write
noise exercised notifications. The trial used the following flags.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$binary" \
  --live 8 --events 8 --saved 200 --canonical-saved 5 --idle-before 1 \
  --stages --journal --history-events 50000 --tool-events --tool-exits \
  --hook-locks --count-clones --jitter --idle-after 7 --verbose --unrelated-write-ms 700
```

| Build | Watch median | Watch maximum | Late rows | Full Watch walks | Cloned rows |
| --- | ---: | ---: | ---: | ---: | ---: |
| Dev 6616 | 446 ms | 729 ms | 0 | 3 | 1,248 |
| Final candidate | 346 ms | 601 ms | 0 | 2 | 416 |
| Final candidate | 282 ms | 441 ms | 0 | 7 | 0 |
| Dev 6616 | 371 ms | 454 ms | 0 | 4 | 416 |

All 32 groups arrived. Both builds still did full walks under
write traffic. These small, variable trials check for stalls.
They cannot establish a typical latency gain or a UI percentile.

## Safety and trade-off

Only a verified roster with no binding keys can use the longer wait.
The worker holds neither the writer gate nor a SQLite reader during
the wait. It samples the same bounded publication inputs as idle
polling every 160 ms, outside the queue lock. Events stay queued for
the normal drain. No new marker is sent. The deadline stays anchored
to the original marker even when unrelated events keep arriving.

With a slow callback this can defer the retry until 1.8 seconds
from the marker. A writer can still publish immediately. Its binding
event wakes the worker, and a change to the publication inputs ends
the wait even if native delivery lags. The ordinary cut, directory,
gap, coverage and delivery checks decide whether reuse is safe.
Timeouts and missing proof can still force recovery.
