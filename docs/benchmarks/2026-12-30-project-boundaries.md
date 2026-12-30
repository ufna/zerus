# Launching at a project boundary, 2026-12-30

## What changed on screen

The [rank gap measurements](2026-12-30-rank-gaps.md) counted new DOM
elements after the first visible selection. Some belong to the virtual
list's offscreen buffer. Others are cards that replace visible neighbours
as the catalog fills. A successful hit test on the selection alone cannot
distinguish the two.

The arrival benchmark now samples the card rectangles in the scroll
container at the first successful hit and on animation frames through
the final hit. It keeps only the last visible order. A card intersecting
the viewport counts even if only partially visible. The selected card is
excluded from the neighbour counts. Only aggregate counters leave WebKit.

- `frames` counts samples. `changed` counts changes to the ordered sequence
  of neighbour keys. Recreating the same DOM nodes in the same visual
  order leaves this count unchanged.
- `entered` counts keys visible now and absent in the previous sample.
  A re-entry counts again. `otherProject` counts entries from projects
  other than the one containing the selection.
- `missing` counts samples without the selected card in view. `moved`
  counts samples where its top differs from its first position by more
  than one CSS pixel.
- `native_neighbours` records a nonempty hint list. Its row count is
  available only when the launch requested a named page and the service
  identified the response as a window. An ordinary page and a filter
  response do not count as launch neighbours.

These are WebKit observations. They cannot establish which individual
frames reached a display. Measuring rectangles also adds work in the
benchmark. Ordinary app windows do not run the observer.

## Reproduction

On Arch with a warm desktop service, a fresh WebKitGTK window per launch
and 50,000 saved rows, ten control launches with a single project produced
four neighbour entries in total. The first launch of each series mounted
six new row elements without a visible neighbour change.

We then placed the launches explicitly in a short project after the
large project, using a private catalog and synthetic sessions. In the
initial four-launch series with randomly ordered names at 10,000 rows,
180 of 182 entries came from another project. At 50,000 rows, 2,081 of
2,082 did. The selection stayed visible at its original height. Earlier
measurements without this probe cannot be retroactively classified.

The request used to stop at the current project header. While the
preceding project's last cards were pending, each batch could put a
different set of cards just above that header. The renderer queue also
rejected candidates from other projects even if a named page contained
them.

## Delivery limits

The existing project membership lookup now stores header positions.
A read walks at most 24 saved member positions in total, looking back
through at most 24 earlier headers. It skips collapsed sections and
filters stale project assignments and other machines without refilling
the budget. The renderer queue checks the current project order and
layout again before it promotes any pending rows. There is still just
one optional named window on the current cursor. User demand, journal
replay and the ordinary page budget retain their priority.

The test covers a reorder, a collapse between hint and pull, an empty
header run, stale membership, remote and archived members and a full
drain without duplicates. With no saved order the final tail of a
growing project can still be unknown. The launch does not wait for it.

## Interleaved comparison

The driver seeds both project headers and names the new sessions in
descending order so that the launch stays near the boundary. All
launches in a block share a private catalog. The first window starts
without saved ranks. Compare it separately from later openings. The
control and candidate have the same probes. The release control is
based on Dev 6806. The candidate adds the project lookup and the queue
check. A subsequent guard against stale assignments is covered by the
core tests and the installed build checks.

```sh
xvfb-run -a -s "-screen 0 1600x1080x24" python3 -B scripts/bench/session-start.py \
  --hgs "$cli" --gui "$candidate" --control-gui "$control" \
  --window-state arrival --saved 50000 --rounds 8 --settle 2 \
  --stages --isolated-presence --launch-project
```

For each size we ran the command twice, reversing the binaries for the
second block. Each block used the driver's ABBABAAB order with a new
private home. The table excludes the first window of each block, leaving
seven openings with saved ranks per build and size. Counts are sums
except for the medians in the last four rows.

| Repeated openings | 10k control | 10k change | 50k control | 50k change |
| --- | ---: | ---: | ---: | ---: |
| Samples | 414 | 437 | 2,863 | 3,193 |
| Changes of visible order | 81 | 0 | 707 | 1 |
| Neighbour entries | 493 | 0 | 4,595 | 7 |
| Openings with unchanged visible neighbours | 0/7 | 7/7 | 0/7 | 6/7 |
| New row mounts | 159 | 0 | 1,178 | 2 |
| CPU pressure, some (%) | 12.79 | 34.67 | 18.45 | 18.87 |
| Dispatch to visible selection (ms) | 751 | 1,152 | 845 | 1,016 |
| Dispatch to full roster (ms) | 3,180 | 5,271 | 24,952 | 21,939 |

There were no missing or moved selection samples. Both hits and full
membership were required. The seven remaining entries were in one
sample. In that run the native pull followed the journal push by 2 ms.
The launch and the named response can reach different pulls.

The timings are sensitive to concurrent work. In particular, CPU pressure
at 10k ranged from 33.05% to 74.91% in one block and from 3.16% to 14.73%
in the other. The extra opening on the more heavily loaded host falls
on the candidate after excluding the first window. At 50k, median time
to the service write completing was 431 versus 519 ms. The median
interval from there to the visible selection was 425 versus 498 ms.
Medians of individual stages need not add up to the median total.

On the first window without saved ranks the 10k control and candidate
recorded 83 and 14 entries respectively. At 50k they recorded 866 and
399. The first named queries had no future tail to return. These single
observations do not establish an improvement on an empty layout.

## Timing follow-up

A third block at 50k started at lower load and used the control first.
The first window recorded 250 entries. On repeat, the three control
windows recorded 1,751 entries over 297 changes. The four candidate
windows recorded zero entries and zero changes. Median time to the
visible selection went in the opposite direction, 1,061 versus 818 ms.
The service write completed at 625 versus 365 ms, and the remaining
interval was 468 versus 430 ms. CPU pressure rose again during this
block, with medians of 55.67% and 24.26% respectively. One control
launch took 2,039 ms just to reach the service write.

Across the three 50k blocks the visible neighbour order stayed unchanged
in ten of eleven repeat openings with the patch and zero of ten without
it. This supports a narrower claim about stability at project boundaries.
The samples do not establish a general first-frame speedup or rule out
a latency regression. There is no added wait for the named response.
