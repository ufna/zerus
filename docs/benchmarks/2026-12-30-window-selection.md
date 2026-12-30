# First session selection and creation cards, 2026-12-30

For launches selected as soon as the key arrives, see the
[window arrival follow-up](2026-12-30-session-arrival.md).

## Pending creation during catalog loading

The desktop used to examine the accumulated catalog every time the next
page arrived while a dispatched launch was unresolved. Each examination
also subscribed the creation store to unrelated rows.

The regression case in [creations.test.ts](../../client/src/store/creations.test.ts)
uses the real catalog and a recorded bridge. It selects a dispatched card,
appends 100 pages of 100 unrelated launches, then appends the matching row.
The counters cover just the creation store's calls to the session and order
accessors. They exclude the work of updating the catalog itself.

| Version | Session reads | Order requests |
| --- | ---: | ---: |
| Dev 6724 source | 515,002 | 102 |
| Existing index reused | 3 | 0 |

Run `cd client && npm test -- src/store/creations.test.ts`. Unrelated
pages leave card placement stable. A change to a row's identity or archive
membership can now wake a waiting selection even if the row count stays
fixed. The index tracks current launches and names. A same-host collision
still uses catalog order for the last eligible match. The tests cover
reindexing an earlier key and identical names across computers.

## First selection in WebKitGTK

A temporary Vite fixture rendered SessionList and SessionDetail with 150
synthetic saved rows and mocked IPC. It inserted and revealed a new live
row at the bottom, then repeated the selection with another insertion.
The only variable was the UI font fallback order. On the test host Noto
Sans was available and the preceding Windows and Apple faces were absent.
The first Activity geometry read forced layout while subscribing the
virtualizer to container size changes.

| Trial order | Linux first | Original | Linux first | Original | Linux first |
| --- | ---: | ---: | ---: | ---: | ---: |
| First synchronous update (ms) | 63 | 102 | 62 | 102 | 67 |
| Of which first geometry read (ms) | 26 | 66 | 22 | 63 | 24 |
| Second synchronous update (ms) | 11 | 8 | 12 | 15 | 10 |

At 1440 × 940 all trials showed 15 rows, a 1056 × 922 detail panel,
640 × 603 Activity viewport and 608 × 213 composer. The bundled Linux
UI stack now tries Noto Sans before Segoe UI, preserving Fjord's Inter
prefix. This may change the selected face on Linux installations with
both fonts. Paper, imported themes and other platforms keep their order.

## Complete desktop window

Repeat the [launch fixture](2026-12-29-session-start.md) with a fresh
window for each launch and a warm service. Use release binaries and a
visible desktop on Mac. On Linux prepend
`xvfb-run -a -s '-screen 0 1600x1080x24'` to the command.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --gui "$gui" \
  --window-state ready --saved 10000 --rounds 3 --settle 2 --stages --isolated-presence
```

The driver starts the scripted agent through the real CLI. It selects
the expected local row through the probe. The GUI creation dialog and
its pending cards are covered separately above. The endpoint is the first
of two animation callbacks with the selected, matching badge inside the
viewport and passing a hit test. Physical display scanout is unmeasured.

Arch used Dev 6724 (`bb51335d5`) as A and the same CLI with the Linux
font and launch probe changes as B. Three launches per group ran in BAAB
order at 150 and ABBA order at 10,000, with an opening trial between
the two halves. Mac used Dev 6724 with an unlocked screen. Times are
medians in ms. CPU pressure is the observed range of Linux PSI some
from dispatch until the driver confirmed launch and visibility, including
concurrent work on the host.

| Ready window | Runs | Dispatch to badge | Service write to badge | Selection to badge | CPU pressure |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arch 150 A | 6 | 717 | 336 | 292 | 3–28% |
| Arch 150 B | 6 | 647 | 259 | 220 | 3–36% |
| Arch 10,000 A | 6 | 666 | 280 | 224 | 3–12% |
| Arch 10,000 B | 6 | 529 | 192 | 158 | 1–8% |
| Mac 150 A | 3 | 590 | 98 | 88 | — |
| Mac 10,000 A | 4 | 562 | 106 | 83 | — |

The probe also switched from a linear search to the name index before
selection. CPU pressure differed between groups. The isolated experiment
above separates the font effect. These small samples cannot establish a
tail latency guarantee. Under load even the new 150-row Arch trial reached
484 ms after service delivery.

With `--window-state opening --rounds 4`, the full-roster check delays the
probe's selection. At 10,000 saved sessions on Arch B the target first
appeared at 8,237–8,496 rows and 1,141–1,475 ms after dispatch.
The probe waited another 842–1,101 ms for the other rows and reached
the badge at 2,133–2,624 ms. Ready trials had zero roster wait. Mac A
opening took 1,010–1,417 ms overall and predates the arrival marker.
Use `arrival_ms`, `arrival_rows` and `roster_wait_ms` to separate that
test condition from the first observed batch containing the target.
The production selection path has no such benchmark barrier.

## Loading projects with linked sessions

The previous placement code could only reuse a tree ending at a project
block boundary with at least one further block. A whole project often
fits in one block. Appending unrelated rows to a short tree then repeated
parent placement and descendant counting across the entire project.

The desktop now splits immediately after the last verified child or parent
in project rank order. It retains the tree while those ordered session
objects and their links stay the same. A growing block can contribute both
tree rows and ordinary cards. Header and footer counts still cover each
row once. The general algorithm still handles missing or external parents,
deeper links, cycles, collapsed teams, rosters and filtered placement.

For comparison against `a0a926090`, a temporary variant of
`list-refresh.perf.test.ts` used 10,000 mixed sessions in 100 projects.
Each project had one child linked to its preceding parent among the
first three rows. The driver applied 128 upserts and their assignments
per batch and read the visible count and ordered list. Counting the input
lengths of linked sections' calls to `groupRows` gave these totals.

| Arrival order | Old tree rows | New tree rows | Old calls | New calls |
| --- | ---: | ---: | ---: | ---: |
| Project by project | 10,864 | 300 | 175 | 100 |
| Round robin across projects | 12,448 | 300 | 1,220 | 100 |

These are visits during tree construction. Every incoming row still needs
catalog insertion, counters and presentation. Parent lookup still runs
when another page can introduce a later match.

The timing runs used the same fixture without counting visits. Bounded
ordering keeps the first 128 keys in arrival order, then sorts successive
windows of up to 8,192 keys by project. Each line shows two runs per build
in old, new, new, old order. Times in ms include only the reactive model,
without DOM, IPC or an agent. CPU time is the Node process user plus
system delta during the load, including its helper threads.

| Host and order | Old elapsed | New elapsed | Old CPU | New CPU |
| --- | ---: | ---: | ---: | ---: |
| Mac bounded | 814, 819 | 648, 649 | 1,004, 1,010 | 817, 811 |
| Mac round robin | 1,245, 1,205 | 1,054, 1,033 | 1,684, 1,630 | 1,468, 1,433 |
| Arch bounded | 5,151, 3,595 | 3,649, 2,532 | 3,575, 3,402 | 2,746, 2,434 |
| Arch round robin | 5,800, 5,267 | 4,831, 4,643 | 5,685, 5,181 | 5,041, 4,391 |

Arch was under substantial concurrent load. Its elapsed times vary even
within a single build. Use the independent Mac runs and the work counts
when judging the effect. The committed regression in
`client/src/store/list-refresh.perf.test.ts` verifies reuse across a growing
block and compares placement with a full traversal after rank, membership,
parent and status changes.

The [mounted benchmark](../../client/bench/README.md#session-catalog-pages)
on WebKitGTK used `VITE_BENCH_PAGES=10000`,
`VITE_BENCH_PAGE_PROJECTS=100`, `VITE_BENCH_LOOKAHEAD=8192`, and
`VITE_BENCH_MIXED=1 VITE_BENCH_LIVE=1 VITE_BENCH_SCATTER=1 VITE_BENCH_ADAPTIVE=1`.
The two builds differed only in the session list model. Each run checked
the visible badge on successive pages and a project move after loading.
All 16 runs passed. They alternated in ABBA BAAB and BAAB ABBA order
on private Xvfb. The observed CPU PSI some values fell into two bands
with no samples between 13.3% and 37.8%. The table splits them after
measurement to avoid combining very different loads.

| CPU pressure | Model | Runs | Median load (s) | Load range (s) | Synchronous batches over 50 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| 4–14% | Old | 4 | 1.72 | 1.16–2.12 | 3/206 |
| 4–14% | New | 5 | 1.19 | 1.07–1.28 | 1/214 |
| 37–65% | Old | 4 | 6.09 | 4.74–7.62 | 161/316 |
| 37–65% | New | 3 | 5.06 | 3.21–6.88 | 72/230 |

This synthetic list has shallow trees near the beginning of each project.
Later endpoints leave less work to skip. The small samples and varying
contention limit the timing comparison. The busy runs still show large
frame delays. They do not measure service delivery or physical scanout.

## Page assembly and chooser counts

After the tree change in `1b35052e7`, even an unmounted session model
joined the complete visible order on each page. The panel and strip now
resolve just the mounted keys in the measured sections. Empty sections
can move without changing any heights, so content lookup always uses the
latest measurement. Whole-order commands can still request the cached
array. Pending launches and adopted sessions retain the placement pass.
The machine, account and project choosers reduce changed blocks within
each project before combining project totals in first-seen order.

The fixed-page probe used the mixed `projectListFixture` and the
`apply` helper in `client/src/store/list-refresh.perf.test.ts`. After the
first 128 keys, it grouped each successive window of 8,192 by project,
preserving rank within projects. Each 128-row batch included the matching
assignments. The probe checked the shown count on every page, then compared
the complete order and tree metadata to `rowsAllOpen()` and the counters
to a fresh traversal. The following counts are from temporary instrumentation
of the model on Arch, before the final full-order request.

| Sessions / projects | Pages | Row references copied before | After | Chooser blocks before | After | Project totals read after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 / 100 | 79 | 412,268 | 0 | 13,990 | 729 | 7,900 |
| 100,000 / 500 | 782 | 39,563,300 | 0 | 2,391,271 | 48,184 | 375,812 |

These are counts of the final join and chooser reductions only. The
catalog still admits each row and the viewport still indexes sections.
On the Mac, separate ABBA Node runs measured synchronous processing of
the same pages, excluding fixture construction, DOM and IPC.

| Sessions / projects | Before (s) | After (s) |
| --- | --- | --- |
| 10,000 / 100 | 0.666, 0.667 | 0.664, 0.673 |
| 100,000 / 500 | 15.99, 16.21 | 13.91, 13.91 |

A second 100,000-row series varied the two changes independently, then
reversed the order. The original took 15.87 and 17.45 s, deferred joining
alone 15.24 and 16.19 s, project totals alone 14.45 and 15.27 s, and both
together 13.69 and 13.83 s. With 10,000 rows in round-robin order almost
every project changed per page. Times overlapped at 1.06–1.09 s before
and 1.01–1.11 s after.

The mounted WebKitGTK runs used the 10,000-row adaptive setup above on
private Xvfb, in ABBA BAAB and BAAB ABBA order. Both builds used the
same probe, which stopped explicitly requesting the full order in timed
appends. All 16 runs checked the live badge after each update and the
selected session after moving projects. The second series also counted
joins in the mounted panel, with 45–66 per run before and zero after.

| Version | Runs | CPU PSI some, median (range) | Median load | Synchronous batches over 50 ms |
| --- | ---: | --- | ---: | ---: |
| Before | 8 | 13.9% (4.2–40.1%) | 1.68 s | 7/387 |
| After | 8 | 7.8% (3.2–36.9%) | 1.17 s | 5/374 |

Host contention differed enough that the elapsed gap cannot be attributed
to the change alone. The timings cover the ordinary list without a
pending card. A separate mixed 100,000-row snapshot with
`VITE_BENCH_MENU=1` also exercised project menu wrapping, compact rows,
scrolling, multi-selection and strip mode. The menu probe now targets
the accessible project label. The old positional selector opened the
machine menu after the speed filter was added.
