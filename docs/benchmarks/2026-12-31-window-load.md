# Checking competing work during session launches, 2026-12-31

The [cold project comparison](2026-12-31-cold-project.md) exposed large
differences in visible row churn. Other builds and tests made small timing
differences hard to interpret. On the shared Arch host we also observed
several concurrent Cargo jobs with ten-second CPU pressure below 15%.
A load average or a single check at dispatch cannot rule out compilation.

## Repeating the comparison

Use two release windows, the same CLI and one disposable service. Finish
local builds and tests first. On macOS run the command without Xvfb on an
unlocked desktop.

```sh
xvfb-run -a -s "-screen 0 1600x1080x24" python3 -B scripts/bench/session-start.py \
  --hgs "$cli" --gui "$candidate" --control-gui "$control" \
  --window-state arrival --saved 50000 --rounds 8 --settle 2 \
  --stages --isolated-presence --launch-project --cold-layout --quiet-host
```

The optional guard runs only in the driver. It checks service warmup
(`startup.host`) separately from each window (`host`). Each phase waits
up to five minutes for four consecutive half-second intervals without
recognized build or test processes, with mean CPU use below 20% and
each sample below 40%. The wait stays outside launch timing.
`wait_build_scans` counts detections before the interval.

A background sampler checks until the trial exits, with a final scan on
exit. Keep every result for correctness checks. Compare timings only for
`clean: true` phases. For an A/B comparison repeat an interrupted block
to retain the original order and alternating presence writes. A detection
during the trial, a gap of one second or more, mean CPU use of at least
30% or a peak of at least 40% disqualifies the phase. On Linux the guard
also requires interval PSI `some` below 20% for CPU, 10% for I/O and 1%
for memory during both the wait and the trial.

Linux uses aggregate CPU tick deltas, excluding idle and I/O wait. The
peak omits a final fraction shorter than 250 ms. macOS uses the sum of
smoothed process CPU percentages from `ps` divided by logical CPU count.
CPU figures include the fixture itself. Compare within each platform.
The sampler checks executable names only and reports aggregate counts.
Short jobs between scans, renamed tools and work inside a generic
runtime can escape detection. A quiet sample gives no guarantee of
exclusive access to the machine.

## Observations

In a diagnostic 50k opening on Arch the preflight saw no builds. A build
then appeared in 10 of 28 runtime samples with 6.59% CPU pressure. The
next launch reached the five-minute limit with 577 build detections.
We excluded the timing series. Two service-only launches on macOS with
10k saved rows completed without a detected build. The screen was
locked, so these checks cover the service only.

The mounted boundary test gives a separate, deterministic check of
renderer work. Two pages filled gaps and added 275 cards above the
selected row. The scroll correction was exactly 25,850 pixels. With
the original motion code one stationary neighbour incurred four
`getBoundingClientRect` reads. Accounting for the predicted scroll
position reduced this to zero. All mounted keys must survive with the
same screen positions and heights. A visible reorder or an interrupted
animation still goes through the geometry path. This test establishes
the reduction in DOM reads. It cannot quantify frame latency.
