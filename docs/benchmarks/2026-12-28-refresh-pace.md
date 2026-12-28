# Live status after a slow Watch read, 2026-12-28

The [publication recheck](2026-12-28-live-recheck.md) can ask for live
rows promptly and still wait seconds for dispatch. A successful read
costing 800 ms normally spaces starts by 3.2 s. Subtracting the read
itself leaves 2.4 s before the next start. The
[writer wait](2026-12-27-watch-queue.md) is already excluded from that
multiplication.

## Shared host and independent sources of delay

An ordinary Dev 6580 run on Arch used 32 live sessions, 10,000 saved,
50,000 historical events, 64 foreground transitions and 359 background
cycles. Median delivery was 248 ms and p95 was 612 ms. During the
slowest group (1,554 ms), Watch spent 1,070 ms waiting for a writer.
Changing the next refresh deadline cannot remove that wait. Across
one-second samples including startup and teardown, CPU pressure ranged
from 1.53% to 38.06%, I/O pressure from 0.24% to 20.75% and memory
pressure from 0% to 2.81%. Two to seven compiler, build or linker
processes were present. These counts do not measure their share of
the delay.

Use `--host-pressure` on Linux. For CPU, I/O and memory, the driver
divides the change in each host PSI `some total` by elapsed microseconds.
It measures time with at least one task stalled on that resource across
the host, including the experiment. Read it alongside Watch and worker
CPU time. The summary covers the active run. With `--verbose`, the
driver also brackets each transition outside the delivery timer.
No PSI values are imputed on macOS.

The table shows why consecutive trials on the same Arch machine can
give misleading comparisons. These exploratory runs used the mixed
scenario below. The prototype allowed early large batches only when
no periodic check was queued. All four ended with an accepted catalog.

| Build in run order | CPU / I/O / memory pressure, % | Foreground p95, ms | Background cycles | Missed cycle slots |
| --- | --- | ---: | ---: | ---: |
| Prototype | 52.01 / 1.55 / 0.03 | 2394 | 580 | 52 |
| Dev 6580 | 20.77 / 0.76 / 2.32 | 1090 | 358 | 0 |
| Dev 6580 | 14.98 / 1.10 / 0.09 | 595 | 288 | 0 |
| Prototype | 8.79 / 4.45 / 0.00 | 474 | 242 | 0 |

## Reproducing the queue

Run a release CLI in a new private fixture for every trial. Set
`TMUX_TMPDIR` to an isolated directory. Add `--host-pressure` and
`--fixture-parent` on ext4 on Arch. On Mac use `--idle-after 10`.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$binary" \
  --live 32 --events 6 --saved 2000 --canonical-saved 5 \
  --count-tmux --delay-first-list-ms 750 --idle-before 2 --idle-after 6 \
  --stages --journal --history-events 50000 --tool-events --tool-exits \
  --hook-locks --count-clones --trace-publishers --verbose
```

The driver arms a single sleep in the private Watch tmux shim after
warmup. The first combined list-clients call consumes it. The script
checks that the delay finished by the first delivery. Record the first
Working read and the following Ready group separately. A concurrent
walk or a periodic call can take the delay, so also check the actual
refresh work. The group completes only when all 32 rows have delivered
the expected status. Times end at Watch, before desktop IPC and rendering.

On Arch Dev 6580 the initial three delayed reads took 801–826 ms with
zero writer wait. Ready then took 2,483–2,591 ms, including 2,296–2,389 ms
in the refresh queue and 84–115 ms of refresh work. In a repeat with
per-group PSI, Ready still took 2,479 ms with 2,304 ms queued at 2.80%
CPU and 0.34% I/O pressure.

The prototype reached 553 and 555 ms with `--idle-before 0`. At two
seconds, two instrumented runs showed the same sequence. The five-second
terminal check queued first. All 32 live names arrived 1,255 and 1,405 ms
after the start of the delayed read. The live batch qualified, but the
pending check prevented recovery until the ordinary deadlines at 3,192
and 3,194 ms. Neither run needed a replacement walk.

## Bounded recovery

Share the existing one-off exception between small batches and the
[verified 21–128 row path](2026-12-27-watch-batches.md). For the larger
batch require at least 500 ms of successful work, excluding lock wait,
and 500 ms of rest after completion. Allow a pending checked probe only
when its live indices, saved check object and the complete named live
set still match. Run the entire probe, including saved checks, in the
same worker. A probe alone cannot request early recovery. Preserve the
ordinary deadline, required walks, publication cursors and writer
backpressure. Recheck eligibility at dispatch. Sustained activity at
the ordinary interval cannot earn repeated early starts.

## Arch with the final change

Alternate the installed Dev 6582 (A) and a release candidate based on
Dev 6580 (C) in the order shown. The intervening resident-service change
left Watch, the listing index and the benchmark unchanged. The synthetic
fixtures did not start a resident service. All six preceding reads
recorded zero writer wait. No trial needed another walk. PSI here covers
only the Ready group.

| Build | Working read, ms | Ready, ms | Queued, ms | Refresh work, ms | CPU / I/O / memory pressure, % | Refreshes over six groups |
| --- | ---: | ---: | ---: | ---: | --- | ---: |
| A | 799.6 | 2469.5 | 2287.3 | 72.2 | 2.18 / 0.13 / 0.00 | 8 |
| C | 795.5 | 692.3 | 496.0 | 89.4 | 5.39 / 5.38 / 0.00 | 7 |
| C | 809.7 | 576.4 | 402.1 | 80.5 | 7.26 / 0.50 / 0.00 | 6 |
| A | 796.6 | 2462.7 | 2281.8 | 74.3 | 3.21 / 0.32 / 0.00 | 8 |
| A | 796.3 | 2468.4 | 2279.6 | 81.8 | 2.29 / 0.44 / 0.00 | 8 |
| C | 797.9 | 679.6 | 493.6 | 79.3 | 5.54 / 0.64 / 0.02 | 8 |

The median Ready time fell from 2,468 to 680 ms. The queue accounted
for almost all of the difference. The 500 ms rest starts when the
previous read finishes. It may already be partly over by the time the
next group queues. A later publication or competing walk can still
delay dispatch.

## Mac with the final change

Compare Dev 6580 (A) with the same Watch change on that revision (C).
The first read had zero recorded writer wait in all four trials.
The Ready refresh work below includes the lock wait in the next column.

| Build | Working read, ms | Ready, ms | Queued, ms | Refresh work, ms | Writer wait, ms | Extra walks over six groups |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 890.1 | 2841.3 | 2638.8 | 159.9 | 0.0 | 0 |
| C | 892.3 | 1008.9 | 465.6 | 502.8 | 376.0 | 0 |
| C | 889.6 | 1647.8 | 458.6 | 679.0 | 521.1 | 2 |
| A | 897.1 | 2858.6 | 2651.7 | 162.6 | 0.0 | 0 |

Earlier dispatch overlapped hook writes in both candidate runs. In the
second, the focus row arrived at 1,150 ms. A replacement for an unready
revision started during Ready and was still running when the last row
arrived. The final walk was accepted. This small sample shows the queue
improvement and the cost of competing for the writer. It cannot establish
the frequency of either problem.

## Separate lock control

On Arch replace `--delay-first-list-ms 750` with `--hold-state-ms 620`
and use 12 groups with a ten-second drain. The writer takes the lock
after the tool starts enter the journal. Both builds completed every
group without an extra walk. C recorded 18 refreshes and A recorded 19.
Both used 7.2% of one core for Watch and 5.4% for the worker. No group
accumulated 200 ms of refresh work after subtracting the recorded lock
wait. The test exercises the lock discount independently of the large
batch exception.

## Mixed workload

Remove both tmux flags and use `--events 48 --saved 10000 --idle-after 15`
and `--background-ms 100 --jitter` with the other settings above. Send one
foreground transition at a time while the other 31 terminals rotate
through one tool cycle every 100 ms. Run a longer Arch pair with 96
transitions per build after the local test build and Clippy finish.
CPU columns show process CPU seconds divided by active wall seconds
as a percentage of one core. The last column is the largest measured
per-group refresh work delta after subtracting the recorded writer wait.
These deltas can include more than one refresh.

| Host | Build | Groups | CPU / I/O / memory pressure, % | Median / p95 / max, ms | Background cycles | Extra walks | Watch / worker CPU, % | Max work, ms |
| --- | --- | ---: | --- | --- | ---: | ---: | --- | ---: |
| Arch | C | 48 | 5.73 / 1.07 / 0.58 | 201 / 427 / 576 | 224 | 0 | 22.7 / 5.9 | 215 |
| Arch | A | 48 | 5.22 / 0.59 / 0.41 | 226 / 347 / 394 | 222 | 3 | 26 / 5.6 | 176 |
| Arch | A | 48 | 2.00 / 0.43 / 0.02 | 213 / 311 / 482 | 213 | 4 | 29.7 / 4.9 | 181 |
| Arch | C | 48 | 2.67 / 1.46 / 0.18 | 236 / 426 / 480 | 229 | 0 | 23.2 / 6.3 | 204 |
| Arch | A | 96 | 3.32 / 3.11 / 0.02 | 218 / 500 / 684 | 477 | 0 | 22.6 / 5.3 | 199 |
| Arch | C | 96 | 2.12 / 0.51 / 0.00 | 208 / 433 / 502 | 448 | 0 | 22.2 / 5 | 255 |
| Mac | C | 48 | — | 325 / 647 / 773 | 286 | 7 | 7 / 50.2 | 276 |
| Mac | A | 48 | — | 275 / 488 / 1143 | 259 | 5 | 11.6 / 28.9 | 229 |

Every trial in this table completed the requested foreground groups,
skipped zero background slots and ended with an accepted catalog. The
short Arch pairs favored A on p95. The longer pair favored C under
lower I/O pressure. No compiler or build process was sampled during
the longer pair. None of the recorded per-group work deltas reached
the new 500 ms threshold. The mixed runs do not establish a general
speedup or a sustainable latency limit.

On Mac the worker used 50.2% of one core in C and 28.9% in A. The
publisher reported 15 and 3 exhausted preparation retries respectively.
The index copied 40,128 and 90,288 rows. These counts describe different
amounts of background work even with the same nominal cadence. Measure
publication retries, writer overlap and work per background cycle before
changing the ordinary refresh interval. The result supported by the
controlled runs is narrower. A single slow successful read no longer
forces the following eligible live batch to wait several more seconds.
