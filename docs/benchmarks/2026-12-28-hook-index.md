# Process index work during tool completion, 2026-12-28

The [writer queue](2026-12-28-mac-writer-queue.md) can delay live
statuses even with [prompt Watch dispatch](2026-12-28-refresh-pace.md).
Each of 32 tools finishing together runs PostToolUse and Stop. All 64
hooks prepare the record while holding the same exclusive state lock.
An unchanged process binding still needs a checked witness.

## Work removed

The native publisher opened the same private SQLite file twice per hook.
The second connection existed just for the locator table. The owner now
uses its verified store for that table too. Point reads and sweeps pin
the locator index. An unchanged locator avoids a write during bootstrap
as well as during a hook. The locator keeps its zero busy timeout and
restores the store timeout on success and failure. No locator operation
can join an open intent transaction. Sweep pages still stop at 128 rows
or 64 KiB.

Open checks use one read transaction. A second iteration groups the
writer's epoch, publication and outstanding intent reads into one more
snapshot. This transaction ends before source I/O. A pending intent
prevents revision reuse. Changed bindings still reserve against the
current revision. The writer gate, private file checks, canonical source
result, [flush ordering](2026-12-28-hook-sync.md) and gap handling remain
in place.

In a separate Arch fixture with two live sessions, trace only the fake
agent's profiled hook commands with `strace -f -yy -e trace=openat,fcntl`.
Count read-write opens and F_SETLK calls on the advisory database itself,
excluding sidecars. Each of six PostToolUse and six Stop calls per build
gave the same counts. These include unlocks. They do not measure blocked
time.

| Release CLI | Opens per hook | F_SETLK per hook |
| --- | ---: | ---: |
| Dev 6586 | 2 | 65 |
| Shared connection and open checks | 1 | 53 |
| Also group the writer reads | 1 | 33 |

The last comparison still saw 45 F_SETLK calls on events.sqlite3 and
four on the listing index per hook in both builds.

## Timing protocol

Use the installed Dev 6586 CLI (A) and a release build with both changes
(B) on Dev 6584. The intervening change concerned Codex outbox repaint.
Use a fresh private fixture and isolated tmux socket per trial. On Arch
add `--host-pressure` and `--fixture-parent` on ext4. On macOS use APFS.
The script checks transition order, canonical tool state, exit receipts,
initial keys and late deliveries. Timing ends at Watch, before desktop
IPC and rendering.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$binary" \
  --live 32 --events 24 --jitter --idle-before 2 --idle-after 12 \
  --saved 10000 --canonical-saved 5 --stages --journal --history-events 50000 \
  --tool-events --tool-exits --hook-locks --count-clones --trace-publishers --verbose
```

For mixed traffic use 48 events, 15 seconds of final idle time and
`--background-ms 100`. One foreground session changes at a time while
the other 31 share a background cycle every 100 ms. Only the foreground
hooks are timed. In the simultaneous case each Ready group includes
64 measured hooks. Preparation includes record work up to listing
reservation. Sum durations inside the lock per group, then take medians.
Acquisition waits overlap and cannot be added to these totals. Watch
p95 includes both Working and Ready. The short trials describe variability
and cannot establish a production tail percentile.

## Controlling for concurrent builds on Arch

During the first iteration the two A trials had 20.55% and 12.28%
active CPU pressure and Watch p95 of 1,373 and 1,025 ms. The two
shared-connection trials had 52.35% and 47.02% CPU pressure and p95
of 2,200 and 3,325 ms. Comparing their elapsed times would conflate
a code change and different host conditions.

For a closer comparison use 80 transitions with the same A Watch,
worker, synthetic agents and catalog. In a private fixture copy,
give each timed stop command an arm selected by
`(session ordinal + Ready ordinal) % 2`, starting from zero. Substitute
only the executable in the fake agent's PostToolUse and Stop commands,
checking for a single exact match of the A executable path first.
Keep the arguments, input, environment and exit checks. Each group
runs 16 sessions on each build. Swap the arms on the next Ready.
Join both lock samples to the arm by run ID after delivery. This
isolates service time within a shared queue. It cannot attribute a
shared Watch delay to one arm.

Record Linux PSI `some` for the whole host, including the experiment.
The first run saw 31.73% CPU, 0.78% I/O and 0.47% memory pressure
during the active interval. One-second samples across the driver
included 5–12 build, compiler or linker processes. Their presence
does not identify the cause of an individual stall. All 80 transitions
completed. Discard one entire Ready group from the paired analysis
because the log capture truncated several of its samples. The other
39 groups contributed 1,248 hook samples per build.

Repeat with reversed initial arms. The repeat saw 7.18% CPU, 0.40%
I/O and 0.17% memory pressure, and zero to two build processes sampled.
It captured all 40 Ready groups with 1,280 samples per arm. The first
two timing columns below pool individual hooks. The last two give the
number of groups with a smaller median in B and the median of the
within-group differences in summed serial work. All times are ms.

| Run | Stage | A per hook | B per hook | Lower median in B | B minus A per 32 hooks |
| --- | --- | ---: | ---: | ---: | ---: |
| First | Prepare | 1.785 | 1.563 | 36/39 | -7.70 |
| Repeat | Prepare | 1.297 | 1.128 | 40/40 | -5.39 |
| First | Entire hold | 11.945 | 11.841 | 23/39 | -1.49 |
| Repeat | Entire hold | 7.033 | 6.988 | 23/40 | -0.74 |

The preparation saving repeats across loads. Whole-lock savings are
small relative to variation in the other stages. No lock deadline,
durability barrier or refresh interval changed.

## Separate full-build trials

Each Arch trial waited for 10-second CPU, I/O and memory PSI averages
below 6%, 2% and 1% respectively, with a cap of two minutes in the
first series and 36 seconds in the repeat. A quiet start does not imply
a quiet trial. The table gives measured active pressure. Mac load
averages cannot be interpreted as PSI. Each series is in run order.
Times are ms. The final column counts retries that ran out of time
while preparing a listing publication.

| Host | CLI | PSI % | Prepare | Reserve | Dir sync | Held | Ready | Watch p95 | Max | Exhausted |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Arch | A | 7.24 / 0.74 / 0.00 | 79.8 | 94.3 | 10.3 | 457.7 | 623.7 | 838.7 | 875.7 | 0 |
| Arch | B | 10.96 / 0.85 / 0.72 | 74.2 | 106.0 | 11.4 | 515.3 | 783.7 | 931.4 | 985.6 | 0 |
| Arch | B | 6.28 / 1.26 / 0.12 | 64.7 | 95.5 | 9.7 | 440.5 | 601.0 | 1004.0 | 1032.8 | 1 |
| Arch | A | 4.78 / 1.11 / 0.00 | 72.1 | 90.3 | 9.5 | 426.6 | 620.2 | 765.5 | 937.1 | 0 |
| Arch repeat | B | 5.70 / 0.38 / 0.06 | 66.1 | 94.7 | 10.3 | 460.3 | 720.3 | 930.0 | 987.8 | 0 |
| Arch repeat | A | 4.24 / 0.46 / 0.02 | 68.8 | 89.8 | 9.0 | 410.4 | 603.1 | 906.2 | 967.2 | 0 |
| Arch repeat | A | 2.97 / 0.91 / 0.00 | 63.9 | 77.0 | 8.6 | 373.4 | 606.8 | 672.7 | 704.6 | 0 |
| Arch repeat | B | 3.30 / 0.54 / 0.00 | 53.3 | 77.8 | 8.8 | 364.1 | 529.3 | 704.1 | 729.1 | 0 |
| Mac | B | — | 73.7 | 94.7 | 325.4 | 885.3 | 1053.1 | 1162.1 | 1353.8 | 0 |
| Mac | A | — | 82.8 | 76.5 | 318.7 | 850.4 | 1091.3 | 1194.4 | 2132.3 | 2 |
| Mac | A | — | 84.3 | 73.3 | 292.0 | 840.6 | 1192.1 | 1339.4 | 1344.1 | 0 |
| Mac | B | — | 73.6 | 98.6 | 315.9 | 839.5 | 1201.2 | 1431.9 | 1943.4 | 1 |

Arch B had higher Watch p95 in every adjacent simultaneous pair.
The first two B trials also had higher CPU pressure and peak one-second
memory pressure of 8.00% and 5.72%. The two final repeat trials saw
no sampled build processes and similar active CPU pressure. B's
median Ready was 529 vs 607 ms, while its Watch p95 was 704 vs 673 ms.
Keep this tail risk visible. The paired preparation measurement alone
does not establish an end-to-end improvement.

### Same-fixture tail check

Keep a single Arch Watch and catalog for 160 transitions. Use the same
fake-agent substitution as above, this time switching all 32 sessions
together for each Ready wave. Repeat ABBA BAAB ten times. The control
here was the installed Dev 6590, after unrelated Tasks and Telegram
changes. Only the two completion hooks alternate. Working transitions
always use the control and are excluded from this table. Report nearest
rank percentiles over 40 waves per arm.

| Hooks | Median CPU / I/O / memory PSI % | Prepare p50 | Held p50 | Ready p50 | Ready p95 | Max |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Control | 4.06 / 0.65 / 0.00 | 66.1 | 392.3 | 541.7 | 748.8 | 921.2 |
| B | 4.01 / 0.59 / 0.00 | 56.6 | 387.4 | 501.6 | 741.8 | 808.2 |

No compiler or build process was sampled. Both arms shared the same
worker. The run had no exhausted retries, generation copies or extra
walks. The higher p95 from the separate trials did not repeat here.
Seven ms between two short-run p95 values is weak evidence either way.

### Mixed traffic

| Host | CLI | PSI % | Watch p50 | p95 | Max | Cycles | Worker ms/cycle | Rows copied | Extra walks | Exhausted |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Arch | B | 2.08 / 0.63 / 0.00 | 199.2 | 410.1 | 463.6 | 224 | 5.2 | 0 | 0 | 0 |
| Arch | A | 2.54 / 0.29 / 0.76 | 246.0 | 464.1 | 548.9 | 234 | 5.5 | 0 | 1 | 0 |
| Mac | A | — | 297.6 | 604.3 | 769.7 | 278 | 41.9 | 30096 | 8 | 7 |
| Mac | B | — | 301.8 | 610.0 | 728.3 | 278 | 44.2 | 30096 | 7 | 19 |

Every full-build trial ended with an accepted catalog. All four mixed
runs skipped zero background cycle slots. Worker CPU per cycle includes
foreground work. Both Mac trials copied three generations of 10,032
rows. B recorded more exhausted retries despite similar throughput.
The earlier shared-connection-only trial also recorded 22 exhausted
retries over 289 cycles vs 6 over 270 for A. This is a reason to check
publisher contention on Mac before making further scheduling changes.

## Finding the remaining waits

In the two slowest simultaneous Mac groups, 2,132 ms in A and 1,943 ms
in B, hooks held the state lock for 2,016 and 1,826 ms respectively.
Only 81 and 75 ms went to preparation. Listing reservation took 1,244
and 1,035 ms. Directory sync took 323 and 331 ms. These intervals are
inside the holds. The listing publisher encodes the seed, retries opening
the store under the shared writer gate at up to 2 ms intervals for a
50 ms budget, then reserves a change. The budget limits retries per
publisher, not elapsed time across 64 serialized hooks. The respective
whole trials reported 1,512 and 1,369 ms of retry waits. Those totals
cannot identify which individual hook waited.

With `--watch-only --trace-publishers --verbose`, the benchmark now
prints a `publishers` line for each group. Its interval begins just before
dispatch and ends after delivery, canonical checks and optional hook
exit checks. Counts describe datagrams received in that window. The
nonblocking trace may drop events or observe them late. A background
publisher contributes to the same window. No nonce or per-session
history is retained. The final JSON still includes all observed waits,
including those between groups.

Check the window attribution with the command above using two live
sessions, 1,000 saved, 5,000 historical events, six events, no jitter,
six seconds of final idle time and `--hold-publisher-ms 220`.
On Arch only group 2 recorded exhausted retries, two totaling 99,977
microseconds. The other five groups recorded no waits. Repeating without
tracing or the injected delay left the summary's `publishers` field null.
