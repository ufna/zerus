# Presence writes and new launches, 2026-12-30

## What changed after a Mac restart

The [native delivery probe](2026-12-30-mac-event-latency.md) ran on
the same Mac with the same Dev 6682 CLI and no pending search work.
Across twelve pairs before and twelve after restart, median time to the
first path fell from 769.77 to 13.56 ms. The corresponding directory
hint moved from 0.82 to 0.92 ms. This isolates a reversible host delay.
The probe cannot establish its cause.

After startup settled, eight private presence updates with 66k saved
sessions kept the same generation through a 30-second pause. Each took
1,694–1,926 ms to verify, including 1,520–1,610 ms of worker CPU.
There were no copies, fresh censuses or feed restarts. At 10k saved,
four checks took 383–469 ms with 230–280 ms of worker CPU. Replacing
a root file changed the directory stamp shared by saved bindings.
The worker had to compare membership and versions even though the
presence record itself could never be a binding.

## Isolating the publication

The certified worker prepares the destination and legacy writer lock
before the first census. The shared writer fence, bounded private reads,
atomic replacement, listing payload and two-minute expiry still apply.
Real additions, deletions and legacy root writes still require the
ordinary directory checks.

In a paired Arch release trial on 10k saved rows, both workers used
private homes and the same CLI operation on each round. CPU pressure
(PSI some) covered about 3% of the interval. Each sample includes a
check of all expected snapshot keys. The CPU column includes the
following 1.3 seconds to catch work postponed past the first sample.

| Worker | Root changed | Time to verify, ms | Worker CPU through settling, ms |
| --- | ---: | --- | --- |
| Installed control | 4/4 | 146, 147, 148, 147 | 80, 80, 70, 70 |
| Private presence directory | 0/4 | 6, 6, 5, 6 | 10, 20, 20, 10 |

At 66k on Arch, the control changed the root on every write and took
534–687 ms with 450–530 ms of worker CPU through settling. The candidate
preserved the stamp on all four writes and took 42–61 ms with 10–20 ms
of worker CPU. CPU pressure covered about 7% of the interval. These
paired runs used temporary homes on tmpfs with other builds active.

Both workers kept the same cut during the writes. A real addition and
deletion then matched the expected keys. The comparison includes polling
and the driver's own SQLite read. It does not time UI frames.

On the Mac, a simultaneous comparison of Dev 6696 and Dev 6698 at 66k
used eight CLI writes per worker with a 30-second pause after four.
Verification fell from 1,704–1,790 ms to 42–55 ms (medians 1,730 and
44.5 ms). Worker CPU through settling fell from 1,600–1,710 ms to
10–20 ms. All eight previous writes changed the root stamp and all
eight new writes preserved it. A separate disposable desktop service
published two consecutive samples without changing the root stamp.
Directly adding or deleting a saved file without a launch receipt still
took about six seconds per change on both versions.

## Launch retry

On Dev 6682 after restart, all 32 private launches on a 10k catalog
retained the desktop generation. Median time to the first desktop row
was 496 ms, p95 was 611 ms and maximum was 626 ms. Two `missing_base`
copies delayed the certified index to 691 and 953 ms. Their desktop rows
took 518 and 398 ms. A generation copy alone does not explain the slowest
desktop row.

A separate release probe of `e76f32cf1` recorded the worker pass, startup
flags and launch waits. In 16 launches at 10k saved and 12 at 16 saved,
all four `missing_base` copies first observed one unknown binding on a
continuation, before any launch wait. The initial pass had been spent
on native delivery. The worker now distinguishes this case from having
already waited for that launch. Tests fill a native page before the
marker, then check both a completed binding and a persistent unknown.
The wait never authorizes an insertion. The receipt, versions, delivery
and complete writer history are checked again.

The Mac release CLI from Dev 6702 completed 44 launches without copies,
censuses, feed restarts or changes of desktop generation. There were
16 launches per presence layout at 10k saved and 12 on a small catalog.
Median time to the desktop row was 498 ms across the 44 launches.
The tests do not show a reduction in median time to the desktop row.

## Linux launch notifications

On Arch with 66k saved, four fresh catalogs with eight launches each
showed two `missing_base` copies. Both occurred on the first launch.
The desktop rows took 335 and 591 ms while the index took 1,980 and
3,071 ms. CPU pressure during those launches was 1.18% and 11.92%
respectively. The first launch matters more than a long warm series
for reproducing this case.

An observer saw two unknown binding publications about 2 ms apart
followed by idle about 55 ms later. A trial allowing one extra read
still copied three of 32 times. A separate instrumented release run
showed why. Two same-key notifications reached separate drains only
0.19 ms apart. Both reads saw the startup state. The second notification
ended the wait and forced a copy of 66,001 rows.

The Linux waiter can now inspect two notifications for the same key.
They share one 300 ms deadline, the normal 256-event budget and up to
512 KiB charged to the next slice. Repeated unknowns still end in
ordinary repair. The final publication retains the original identity,
route, receipt, source history and delivery checks.

The final Arch release candidate completed four fresh 66k catalogs with
eight launches each and no copies, censuses, interrupted desktop sources
or feed restarts. Index times ranged from 145 to 169 ms. The median
time to the desktop row was 306 ms, close to the prior 305 ms. CPU
pressure was lower (0.34–2.65% per launch). The sample supports the
specific race fix but cannot establish a latency bound under contention.
With the receipt deliberately withheld until 400 ms after idle, all
three small-fixture launches still took ordinary repair.

## Reproduction

Use the release CLI in a disposable fixture. Add `--control "$previous"`
to the membership command for a paired comparison with the previous CLI.
For a legacy root write omit `--presence-command` and `--require-isolated`.
The launch test alternates plain launches and launches after a simulated
presence write. The running service holds the writer fence, so only the
membership test uses the real CLI writer. Omit `--isolated-presence` from
the launch test to race a legacy directory update.

```sh
python3 -B scripts/bench/listing-membership.py --hgs "$cli" --saved 66000 \
  --rounds 8 --quiet-after 4 --presence-command --require-stable --require-isolated
python3 -B scripts/bench/session-start.py --hgs "$cli" --saved 10000 \
  --rounds 16 --stages --settle 2 --isolated-presence
```
