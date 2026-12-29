# Mac directory and path notification timing, 2026-12-30

## What the host delivered

Use the [standalone build command](2026-12-29-mac-feed.md) for
`scripts/bench/darwin-event-delivery.c`. Each pair creates and renames two
empty files in a private directory. Times start before the first create.
`submit_ms` includes both synchronous flushes. `first_ms` and `second_ms`
record the first FSEvents callbacks naming the two destinations. A missing
callback is printed as -1 on timeout. A loss flag or an eight-second
timeout fails the run.

`directory_ms` is the time to observe a pending kqueue directory write
immediately after the first rename. The probe clears any previous write
before the pair and polls without blocking. A -1 means no immediate hint.
Creation alone can trigger this notification. It cannot identify either
destination or prove that all earlier writes have arrived.

| Private trial | Directory hint, ms | First path, ms |
| --- | ---: | ---: |
| 12 pairs, exploratory probe with up to 100 ms for the hint | 0.43–2.47 | 267–6,027 |
| 12 pairs, immediate poll in the checked-in probe | 0.49–3.66 | 76–4,723 |

An earlier run without the directory observer timed out on pair eight.
The installed search worker had no backlog at baseline. The system
FSEvents daemon was using roughly one CPU core. These measurements
isolate a delay outside the listing worker, but cannot attribute the
daemon load to any one client. They do not measure display latency.

## Launch control

On Dev 6670, run `scripts/bench/session-start.py` with
`--saved 8 --stages --rounds 4 --settle 2` and the installed CLI.
Times are milliseconds from launch in the private fixture.

| Prior presence write | Desktop service | Index | Recovery |
| --- | ---: | ---: | --- |
| No | 412 | 2,035 | missing_keys |
| Yes | 546 | 1,900 | missing_keys |
| No | 443 | 834 | missing_keys |
| Yes | 981 | 819 | missing_keys |

All four launches retained the desktop generation. A missing key requires
discovery. Checking duplicates cannot reconstruct a key that has yet to
arrive. Keep the existing launch wait and the native delivery marker.

## Delayed duplicate pages

The [earlier 66k trials](2026-12-29-mac-feed.md) recorded full generation
copies for `feed_behind`. Their logs cannot distinguish a failed comparison
from an unchecked page. Use `rechecks` alongside `clones` and `censuses`
in the [worker sample](../reference.md) for future comparisons.

On `5e1baf7dd` the real Mac worker started `Clone(FeedBehind)` with
only 40 bindings. After an unrelated cache write and a pinned roster
check, the test filled a native page to delay the marker. It queued 256
repeat hints for one unchanged binding ahead of another 257 hints for
40 bindings. This reproduces a reason to copy before the marker arrives.
The test controls the queue order, so its runtime cannot estimate how
often that order occurs in production.

With the change, `roster_retry_rechecks_delayed_keys_before_copying_the_generation`
recorded two matched pages, one on the second drain. Neither started
a generation copy or a census. The original cut still matched. Deleting
the binding named by the queued tail produced a later generation without
that row. `burst_on_admission_uses_one_check_and_rejects_a_missing_tail`
also passed. It delivers the 40 keys after preparation, verifies the
admission counter, then removes the last file and requires ordinary
repair on the next step.

The earlier eight-second host timeout and sustained daemon load made
this a poor time for another 66k import or a 10k launch series on the
Mac. Repeat those two trials after checking host delivery again. Score
real launch detection separately from the cost of late duplicates.

## Linux control

The Arch release at `5e1baf7dd` ran `scripts/bench/listing-membership.py`
with `--saved 10000 --rounds 3 --presence-command --require-stable`.
CPU pressure (PSI some) covered about 8% of the nine-second interval.
The three witnesses took 220, 149 and 221 ms. The worker spent 100,
80 and 90 ms of CPU. The same cut stayed ready with zero copies,
censuses or feed restarts. The subsequent addition and deletion were
both reflected in the snapshot. The Mac recheck path does not run on Linux.
