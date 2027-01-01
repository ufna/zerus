# Loading sessions while a project assignment is pending

The desktop maintains the task chooser in catalog arrival order, even
when the chooser is closed. One session without a placement used to
make it scan every earlier session on every page. The missing placement
can come from the loaded archive or the default project.

The chooser now subscribes to the existing archive map while it needs a
fallback. With the same map, default project and live membership, an
append visits only the arriving rows. A different archive map or a
change in archived state triggers a full pass. If one earlier session
gets a rank alongside an append, the chooser can retain the prefix when
the exact same row is already in the destination project. This identity
check can search that project linearly. A move still updates both sides.

## Reproduction

Use the [fixed pages](../../client/bench/README.md#session-catalog-pages)
with `VITE_BENCH_REVEAL=1 VITE_BENCH_DELAY_PLACEMENT=1` and both labels.
For the control, use a9a544373 with the same change to `revealBench.ts`.
The first session stays in the default project and receives its rank
at completion. This exercises a prolonged delay. The experiment does
not estimate how often a host delays a placement.

The first 256 rows, the launch itself and the final notice are outside
the 195 synchronous append samples. For late selection, summing the
loaded sizes through 50,000 gives 4,941,904 chooser loop iterations on
the control. For early selection the launch adds one row to each of
the last 155 prefixes. Both cases now visit 49,744 new rows. These
counts exclude array copies and the work of other subscribers.

In `client`, run
`ZERUS_LIST_ROWS=10000 npx vitest run src/store/list-refresh.perf.test.ts`.
The tests check that a pending placement is not looked up again on
unrelated appends, replace the archive page alone and together with
an append, then deliver a real move. They also check the identity
of the chooser array through late ranks and ties.

## Mounted WebKitGTK on Arch

Run each window in a fresh Xvfb display. Compare adjacent control and
candidate windows, alternating which opens first. Sample the host with
`scripts/bench/host_load.py` during each run. Keep timing pairs only
when both windows pass the build, sampling gap, CPU and pressure checks.
The table gives milliseconds spent applying pages synchronously, with
the 186th value in sorted order for p95. Each window also checks the
final order of 50,001 cards and the selected badge.

| Delayed placement, late selection | Control sum | Candidate sum | Control p95 | Candidate p95 |
| --- | ---: | ---: | ---: | ---: |
| Candidate first | 2,912 | 1,862 | 25.7 | 13.7 |
| Control first | 3,778 | 1,860 | 32.2 | 14.2 |

Neither late pair had a page over 50 ms. Both early pairs and their
two repeats failed the host checks on at least one side. Each early
window passed 156 hit tests, including 155 with the neighbours held.

## Check without a delay

With on-time placements, both versions already walk the suffix.
Two of four initial early pairs qualified. Against the original
benchmark on a9a544373, the new windows spent more time applying pages
in both pairs (2,036 to 2,725 ms and 1,951 to 2,328 ms).

To separate the chooser itself from window variability, a temporary
probe ran both projections in the same reactive computation. Read
`orderedRows()` before timing either projection. Give each its own
membership reader and previous result, alternate the first projection
on each update, and compare project sizes and final keys. Count only
the 194 full appends after the first page, excluding the launch and
the last partial page. In two qualifying windows the chooser totals
went from 37.5 to 43.4 ms (early) and 39.2 to 45.8 ms (late).
This probe includes neither pending Solid work to materialize the
input nor delivery and painting. It cannot explain the larger
between-window difference.

Repeating without instrumentation using the identical benchmark source
on both sides gave three qualifying early pairs out of ten. Sums went
from 2,077 to 2,407 ms, 2,223 to 2,242 ms and 2,013 to 1,902 ms. Keep
watching normal loads. These runs show a reduction in repeated work
with delayed placements and establish no general window speedup.
