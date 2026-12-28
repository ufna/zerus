# Hook publication during index work, 2026-12-28

The [process index measurements](2026-12-28-hook-index.md) found
occasional long reservations inside a serialized burst. A hook can hold
the state lock while retrying the listing writer gate every 2 ms. A
worker that releases and immediately retakes the gate can get through
several pages before a single hook gets a turn. The existing
[macOS backoff](2026-12-28-mac-writer-queue.md) applies when the worker
itself loses the gate after establishing coverage.

## Reproduction

Use the release CLI on a private disk-backed fixture. A is the verified
Dev 6598 CLI, built from `6c7cf09de`. The trials use separate synthetic
sessions, real hook processes, an isolated tmux server and a foreground
certified worker with accounting. Except for the final desktop trials,
the timer stops at Watch. It excludes desktop IPC, WebKit and display
presentation.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$cli" \
  --saved 10000 --canonical-saved 5 --live 32 --history-events 50000 \
  --journal --tool-events --tool-exits --hook-locks --count-clones \
  --trace-publishers --stages --verbose --jitter --idle-before 2 \
  --events 12 --during-copy --idle-after 20
```

On Arch add `--fixture-parent "$short_ext4_path" --host-pressure`.
CPU, I/O and memory columns use the host's PSI some counters over
the active interval. They include other programs. A separate sampler
counted compiler and build processes once per second. Mac uses APFS
without Linux PSI.

* Each pair starts 32 tools, then completes all 32 with 64 PostToolUse
  and Stop invocations. Before each Ready wave the driver waits for
  a published generation with no active scan. It stages byte-identical
  replacements of 40 saved bindings, exceeding the 32-key point proof.
  It waits for a newer generation copying an existing base, with actual
  cursor progress. This read ends before the hooks start. It does not
  pin the worker to a phase during delivery. Setup time is outside the
  per-wave timer and inside active wall time.
* For ordinary synchronized traffic replace the last line with
  `--events 24 --idle-after 12`. For mixed traffic use
  `--events 48 --background-ms 100 --idle-after 15`. Here only one
  session is timed. The other 31 share one full cycle per 100 ms.
* Serialized lock time and the reservation portion come from the 64
  hook receipts per synchronized Ready wave. Concurrent acquisition
  waits overlap and must never be summed. Publisher retry totals are
  separate best-effort datagrams, including Working and any background
  writes. They can arrive late. The benchmark checks journal order,
  exit receipts, live state, index progress and late deliveries.

## Arch

One exploratory control with four Ready waves reached 4,543 ms while
four to seven build processes were sampled and one second reached
39.47% I/O pressure. A repeat with six waves and no build processes
sampled still reached 4,029 ms at active PSI 2.67/1.14/0%. Its six
Ready intervals accumulated 2,431 ms of publisher retries. The
slowest wave reached Watch 3,185 ms after the focus hook exited.
Faster writers can only address part of that delay.

For the following series, wait up to two minutes for ten-second PSI
averages below 6/2/1% before each trial, then record actual pressure.
No compiler or build process was sampled in these four trials. The
highest one-second CPU pressure was 11.49%. Each trial observed six
copies, 60,192 rows in total, triggered by the key limit. None needed
a new census. All four ended with an accepted catalog.

C probes the existing state lock with a 5 ms budget after a productive
unfinished copy step. D uses 20 ms at the same point. Both have already
committed the page and released the writer gate. Neither sleeps when
the probe succeeds immediately.

| Trial | CPU / I/O / memory PSI % | Ready p50 / max ms | Held p50 ms | Reserve p50 ms | Last Stop exit p50 ms | Retry sum ms | Exhausted | Worker CPU / active wall s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| D | 4.86 / 0.38 / 0 | 567 / 2226 | 450 | 120 | 470 | 525 | 0 | 2.66 / 13.00 |
| A | 2.41 / 0.45 / 0 | 1077 / 2756 | 815 | 515 | 833 | 2725 | 1 | 3.15 / 14.71 |
| C | 2.23 / 0.44 / 0 | 848 / 3660 | 613 | 310 | 626 | 1709 | 0 | 2.92 / 15.72 |
| D | 2.52 / 0.53 / 0 | 620 / 1649 | 423 | 125 | 435 | 513 | 0 | 2.41 / 11.88 |

The two D runs bracket the control. Both reduced time inside the
exclusive state lock and the time until all hooks exited. These are
six-wave samples. The slowest Ready still arrived 1,795 and 1,202 ms
after the last Stop exit in D. These are separate maxima. A different
control run with CPU/I/O pressure of 3.80/0.53% saw a Working group take
7,617 ms with just 6.6 ms of publisher retries. The walk queue counter
advanced by 7,227 ms during that group. Counters can cover overlapping
work. This is a reason to measure replacement scheduling separately.

No page copies occurred during the ordinary 24-group trials or
48-group mixed trials on Arch. In order, synchronized p95 was
663 ms in A and 628 ms in D at CPU/I/O pressure of 3.08/0.51% and
3.80/0.57%. Mixed p95 was 354 ms in D and 322 ms in A at 2.16/10.97%
and 1.54/0.32%. Even without a sampled compiler the D trial had a
one-second I/O pressure peak of 45.73%. All four trials ended with
accepted catalogs, zero exhausted publisher retries and no skipped
background slots. The mixed trials completed 204 and 212 background
cycles. These runs exercise the path where no scheduling change is
expected. They do not establish an ordinary traffic speedup.

## Mac

An initial experiment checked for state writers before opening the
store for any prepared batch. In 24 synchronized groups the summed
publisher wait dropped from 2,672 to 1,376 ms, but the worker copied
40,128 rows instead of 20,064. Overall median delivery rose from
797 to 950 ms. Mixed retries cost 8,395 ms against 5,736 ms in A.
Discard this broader preflight.

The next experiment used C only between unfinished copy pages.
These are whole runs in order. The 12-group trials used the controlled
copy trigger, the 24-group trials used ordinary synchronized traffic
and the 48-group trials used mixed traffic. All eight ended with
accepted catalogs. Neither mixed run skipped any background slots.

| Trial | Groups | Watch p95 ms | Retry sum ms | Exhausted | Copied rows | New censuses | Worker CPU s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 12 | 3212 | 243 | 0 | 60192 | 0 | 3.16 |
| C | 12 | 1139 | 253 | 0 | 60192 | 1 | 4.42 |
| C | 24 | 2203 | 2493 | 4 | 50160 | 2 | 7.16 |
| A | 24 | 1144 | 527 | 2 | 50160 | 0 | 3.46 |
| A | 48 | 817 | 7630 | 11 | 70224 | 4 | 12.10 |
| C | 48 | 571 | 4406 | 5 | 60192 | 3 | 9.21 |
| C | 12 | 1155 | 335 | 0 | 63653 | 30 | 12.79 |
| A | 12 | 1218 | 257 | 0 | 70224 | 1 | 4.86 |

C still saw 1,130 ms of retries in one synchronized Ready wave.
The two 24-group trials copied the same number of rows but did
different amounts of recovery work. The outlying 12-group C trial
had 30 native feed restarts. The other censuses in the table were
settlement scans. Matching the number of copies alone does not
isolate writer contention on this platform.

### Measuring the holder

For diagnosis only, keep A for Watch and all hooks. Run one private
release worker with temporary timing around the certified gate.
Record wall times just after acquisition and just after releasing the
guard. Associate each finished interval with the step counters returned
to the worker. After each Ready group, intersect these intervals with
the 64 receipt intervals for reservation. Estimate each start from
acquisition plus held time minus publication time plus preparation.
Timing, incomplete steps and clock alignment limit precision. The
diagnostic build and its timing output are outside the product.

Use 32 synchronized groups, followed by mixed trials in reverse order.
The experimental worker offers 20 ms while the state lock is held
after an unfinished step that processed entries. It retains the existing
160 ms fallback on a lost gate. These measurements precede the Watch
change below.

| Worker | Non-copy work overlap ms | Copy overlap ms | Ready p50 / max ms | Overall p95 ms | Exhausted | Worker CPU / active wall s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A policy | 1547 | 89 | 1065 / 2213 | 1664 | 6 | 7.93 / 36.55 |
| 20 ms | 891 | 284 | 1030 / 1449 | 1397 | 0 | 7.56 / 36.12 |

Non-copy work here counts steps with entries, excluding completed
publications and continuation passes. Both runs reported two settlement
censuses. In A's worst wave, publishers reported 1,192 ms of retries.
About 1,138 ms of reservation overlapped non-copy work and none
overlapped copying. This explains why yielding only after a copied page
missed the largest wait. The median serialized time across 64 hooks
actually rose from 833 to 858 ms. The improvement was in the tail.

With mixed traffic the 20 ms worker ran first. Across 241 background
cycles it recorded 1,671 ms of retry waits, three exhausted retries and
404 ms foreground p95. A had 265 cycles, 6,980 ms of waits, five
exhausted retries and 480 ms p95. Both accepted the final catalog
and skipped zero slots. The 20 ms run copied 30,096 rows against
60,192 in A. Both needed four censuses. Worker CPU was 8.08 of
24.18 s and 11.35 of 26.63 s respectively. The worst foreground
samples were close at 746 and 730 ms. These trials do not isolate
CPU savings or establish a universal speedup.

Use the 20 ms budget on Linux copy pages and on macOS unfinished
steps with entries. A continuously occupied state lock can slow
index progress. A copy of 10,032 rows in 79 full or partial steps
could spend about 1.6 s on these probes under continuous contention.
This estimate excludes scheduling delay, other backoff and restarts.
Larger seeds can require more pages. The worker always returns to
normal admission after the bounded probe. No reader or hook deadline
is relaxed.

## Mixed live and saved names

In an Arch run with the 20 ms copy policy, a Ready wave took 4,653 ms.
A private diagnostic build counted the changed names, logged the
missing terminal class and recorded the remaining replacement delay.
A batch contained 32 live and 40 saved names. The reader tried to find
a terminal for a saved row and returned unavailable 38 ms before the
wave began. The mandatory walk still had 4,473 ms of pacing left.

Use 20 groups with `--during-copy`. The two diagnostic controls (D)
include the writer change. Restricting the split to packed saved rows
missed the five canonical records. Checking for full coverage of the
live set handled both kinds. An intermediate version still lost the
opportunity to sample new activity while waiting to replace the roster.
The final version (G) keeps that opportunity until a conflicting
invalidation. It cancels the optional deferral of a publication retry
and keeps the mandatory walk. It uses the ordinary live read and
structure checks. The periodic probe still runs.

| Trial | CPU / I/O / memory PSI % | Overall p95 / max ms | Ready p50 ms | Terminal reads unavailable | Full walks | Watch CPU / active wall s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| D | 2.34 / 0.62 / 0.01 | 2539 / 2990 | 568 | 6 | 9 | 3.85 / 20.95 |
| D | 2.28 / 0.53 / 0 | 2764 / 4653 | 644 | 7 | 9 | 4.63 / 24.30 |
| G | 4.06 / 0.82 / 0 | 797 / 831 | 648 | 0 | 6 | 2.05 / 14.61 |
| G | 3.47 / 0.87 / 0 | 758 / 793 | 636 | 0 | 6 | 2.55 / 14.98 |

Each run copied 100,320 rows and ended with the final live binding
stamps published and the last catalog accepted. The second D and
both G runs overlapped build work. The controls preceded G and had
extra diagnostic counters. These short trials support avoiding the
failed terminal read and reducing the observed tail. They cannot
establish a latency bound for other traffic or for a rendered frame.

## Selected badge in WebKit on Arch

Use the same 10,032-row fixture and 50,000-event history under a
private 1600 × 1080 Xvfb display. Replace `--watch-only` with
`--gui "$private_client" --select`, omit both idle arguments and
sample host PSI externally. The verified Dev 6600 GUI is fixed.
The control CLI is Dev 6600, which added unrelated extension changes
after 6598. G uses the release CLI with both changes on 6598.

The [badge probe](../../client/src/perf/liveStatus.ts) requires the
selected status to match, be inside the viewport and pass a hit test
on two consecutive animation callbacks. This is a real WebKit window
on a virtual display. It cannot measure physical presentation.
All 32 live keys must also match in the service before advancing.
The selected badge can arrive before the last of the other keys.

The 16-group trials used the same copy trigger through the desktop
driver's pre-dispatch callback. Each copied 80,256 rows. For 16
observations nearest-rank p95 is the maximum. Pressures here cover
the whole fixture process including setup and teardown. No compiler
was sampled in these four trials.

| CLI | Groups | CPU / I/O PSI % | Watch p95 ms | Selected badge p50 / p95 ms | Ready badge p50 ms | Apply p95 ms |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| G | 16 | 2.02 / 1.00 | 889 | 527 / 973 | 636 | 25 |
| Control | 16 | 1.88 / 0.37 | 3625 | 986 / 3743 | 1036 | 28 |
| Control | 16 | 1.83 / 0.45 | 2674 | 929 / 2759 | 986 | 18 |
| G | 16 | 2.01 / 0.48 | 630 | 500 / 726 | 635 | 31 |
| Control | 32 | 5.67 / 0.79 | 1584 | 998 / 1667 | 1315 | 28 |
| G | 32 | 9.29 / 0.55 | 1382 | 688 / 1487 | 830 | 43 |

The longer pair used the committed `--during-copy` driver with final
stamp checks. The host was busier during G, averaging 63% CPU busy
against 40% during the control. G copied 160,512 rows. The control
also copied a generation after a gap, for 170,544 rows. Its maximum
visible latency was 4,669 ms against 1,938 ms in G. The foreground
median improved in each comparison. The longer pair still exceeded
one second at p95 and saw slower batch application under higher
pressure. Neither the effect of host load nor the cost of the extra
generation can be separated from this pair alone.
