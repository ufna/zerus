# Launch delivery during catalog replacement, 2026-12-31

The [receipt checks](2026-12-31-launch-hints.md) cover the interval
between detecting a new file and starting a replacement. Traces with
10,000 saved sessions showed two more places where a launch can wait.
These examples use diagnostic builds from Dev 6848 and deliberately
vary dispatch relative to the ordinary poll. They give no estimate of
how often either delay occurs.

## Watch and the listing reader

On macOS one launch took 561 ms to reach the service. The last receipt
check at 307 ms missed an event first observed at 313 ms. Watch read the
ID at 342 ms. Its revision reader then checked 10,032 directory entries
and compared 6,792 source rows between 346 and 511 ms before rejecting
the publication. Launch verification started at 513 ms and finished at
550 ms. This synchronous check does not appear in the listing worker's
census counter.

When a replacement is already queued and Watch has evidence of a launch,
a revision page can now pass only with identical directory stamps and
all the usual freshness checks. On a mismatch the required listing owns
membership verification. The reader test changes a directory timestamp
without changing the roster. A full check can still accept it. The short
check rejects all three freshness claims.

On Arch, a replacement was already running when a launch arrived. The
ordinary sample at 128 ms preceded the first session event at 153 ms.
The next sample ran at 378 ms. Verification completed at 407 ms, the
service write at 408 ms and the selected badge became visible at 551 ms.
A replacement can now check the journal between pulses while the live
read slot is free. The first snapshot, confirmation, resync and a busy
output queue stay out of this path. The ordinary sample keeps its own
version and retry. A journal name alone can never publish a row.

## Selection in WebKitGTK

In two balanced blocks with the same warm service and 10,000 saved
sessions, the original reveal took two animation callbacks after
selection in all eight launches. A cancellable microtask took one in
all eight. Selection to the first successful badge hit took a median
129 ms (124–142) and 108 ms (96–129) respectively. These measurements
isolate the reveal experiment. They do not measure the Watch changes.

The list now waits for the current batch to finish, rechecks selection
and rank and scrolls before the next paint. An unmeasured viewport still
waits for a frame. A manual scroll keeps its existing priority over late
rank changes.

## Reproduction

Use an isolated release CLI and its matching GUI. Passing the same CLI
twice varies dispatch timing over one warm service. Run each build in
its own fixture. Repeat without the GUI and window options to isolate
service delivery. Use `arrival` instead of `ready` to test selection
during initial paging.

```sh
python3 -B scripts/bench/session-start.py --hgs "$CLI" --control-launcher "$CLI" \
  --gui "$GUI" --window-state ready --rounds 16 --saved 10000 --settle 2 \
  --isolated-presence --stages --quiet-host --journal-hint
```

Record failed trials separately and apply the [load guard](2026-12-31-window-load.md)
before comparing completed timings. In a Dev 6869 control on Arch, one
trial reached desktop idle at 223 ms and still had the correct selection
at the ten-second timeout, but no matching mounted badge. The timeout
report now records scroll position, viewport and content height, mounted
row count and whether a reveal remains pending. It includes no session
identity or content. A timeout alone cannot identify the cause.
