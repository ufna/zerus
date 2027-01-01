# Project assignments during catalog loading

The [fixed-page check](2027-01-01-catalog-order.md) kept each row and
its project assignment together. In a real window the project controller
can publish during the walk, while many rows are still queued in Rust.

## Reproduction

Repeat the [launch comparison](2026-12-31-window-arrival.md#window-reproduction)
with 50,000 saved sessions, a cold layout and one CLI. Use the same
[host checks](2026-12-31-window-load.md) for all builds. Check the first
visible selection and the final one, the intervening positions, and
`to_full.long`, `to_full.longestMs` and `to_full.applyMs`. The time
spent applying a batch includes synchronous reactive work.

In a diagnostic build based on 113039533, we also recorded row and
assignment counts per slow batch, the start of the membership suffix
and timestamps before and after the store writes and reactive flush.
In two qualifying openings, one 256-row page arrived with 7,954 or
4,498 assignments. Those pages took 135 and 137 ms. Store writes ended
after 21 and 13 ms respectively. Both recomputed membership from row
zero despite rebuilding only 512 rows of ranked blocks.

## Regression checks

* In the core, publish the same revision and sync state with 512
  assignments waiting and take 128 rows. The old implementation sent
  all 512 assignments. Each page now gets its own 128, even when the
  sync notice changes. A real revision still publishes outstanding
  moves together, including changes outside the page with identical
  project headers.
* In the renderer, deliver one new row and 4,200 assignments. All
  ranks are retained. The change set for the loaded list includes
  only the one new row. A subsequent rank change for a future row
  takes effect when the row arrives. The 4,096-key limit still applies
  to changes affecting loaded members.
* Deliver 127 new rows while assigning a rank to one previously
  displayed row. In three of four diagnostic candidate windows this
  happened near row 48,000. The list located the same proxy in its
  destination project, searched the sorted remainder and merged
  the suffix. Searching for the proxy and copying the array are linear.
  The 10,000-member test needs fewer than 17 rank reads per repair.
  An absent proxy, a tie with an existing rank, more than one earlier
  row or an uncertain change sequence retains the canonical pass.
  The task chooser still has its own arrival order and archive fallback.

Run the core checks with `cargo test --locked --lib swarm::grouping::`
in `client/core`. In `client`, run
`ZERUS_LIST_ROWS=10000 npx vitest run src/store/list-refresh.perf.test.ts`
for the model, task chooser and comparison against a full sort.

## Arch window check

In a separate eight-window diagnostic comparison, both builds recorded
renderer timings. The candidate also counted single-row repairs.
In the four reference windows
an advance assignment burst caused a full membership pass every time.
All four candidate windows processed such a burst from the suffix.
The three qualifying candidate bursts carried 3,906, 3,915 and 5,270
assignments with 256 rows and took 24, 25 and 30 ms. No complete
diagnostic pair qualified for a speed comparison.

Then we compared Dev 7175 and the candidate without the temporary
timers in ABBA BAAB order. The selected badge stayed in place across
all eight openings. Only one adjacent pair passed both host checks.
In that pair the count of applications over 50 ms went from six to
three, the longest from 185 to 91 ms and the first visible selection
from 412 to 421 ms. A subsequent qualifying candidate opening with the
order reversed had a 248 ms maximum and a membership copy of 50,002
rows in the worker. A reference diagnostic opening also showed both
events. We have no causal attribution for that coincidence.

These are reproducible changes in the work performed by the list.
The timings do not establish a bound on pauses or a faster first paint.
The first atomic batch and occasional long applications of ordinary
pages remain separate investigation targets.
