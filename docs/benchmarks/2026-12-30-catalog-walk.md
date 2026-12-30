# Measuring a launch during the first local walk

The [arrival test](2026-12-30-session-arrival.md) distinguishes a visible
selection from the complete roster. Use the same command and the same
Dev CLI for both windows. The native sample is specific to the local
synthetic launch in `--window-state arrival`. Its times and the window
and service times use the same host clock, relative to CLI dispatch.

| Field | Event |
| --- | --- |
| `service_end` | The service finished the launch write |
| `native.advanced` | First checked baseline page with a newer revision |
| `native.baseline` | Last checked baseline page, if reached before the pull |
| `native.journal` | Validated upsert submitted to the serial view drain |
| `native.push` | Admitted row about to enter the pump |
| `native.pull` | The renderer's batch has taken the row |
| `received` | The webview received the response |
| `frame` | First of two consecutive matching badge hits |
| `full_frame` | The same proof after the last row, without another reveal |

`native.pages` counts the checked local baseline pages at the pull.
A newer revision can be unrelated to the target. An absent journal time
can mean the target was already in the baseline. The sample contains
only counts and times. It does not collect names, keys or content.

## Initial observation

On Arch with 10,000 saved sessions, the client at `882adcb52` plus the
probe needed 79 pages. In three launches the first observed revision
advance was 12–46 ms after the service write. The remaining pages took
275–879 ms, followed by 4–6 ms to submit the upsert and 9–29 ms from
admission to pull. All three checks ran on Xvfb with CPU PSI some
between 3% and 8%.

Moving the validated relay response out of its envelope avoids cloning
the entire JSON page. A separate ABBA BAAB check with only that change
showed overlapping times to the visible badge, medians 1,060 and
1,079 ms. The copy was unnecessary but its removal alone did not
resolve the wait for the remaining pages.

## Early local change

The initial online local walk can issue one independent change read at
the first revision advance with baseline pages still pending. It uses
the same relay and original revision. It never advances the baseline
cursor or the source's progress. A paginated answer closes its separate
cursor. A refused, stale or mixed answer leaves the ordinary replay in
charge. Loading previews, last-known snapshots, refreshes and remote
walks do not use this path.

The only eligible answer is a single upsert at the current head for an
unseen run key matching the payload, with live runtime and a projected
running process. A row outside the visited prefix can already exist in
the catalog. Later pages still deliver current values and cannot precede
the retained revision. The complete journal from the original start must
begin with that exact change. It still accounts for the key, replacement
names and removals. A mismatch invalidates the walk. The renderer skips
the duplicate upsert. Manual ranks still apply. A row without an assigned
rank can appear earlier in arrival order.

The page tail at the time of the early read can be far from the final
neighbours. When replay confirms the change and a later baseline page
has not covered it, the drain gives the existing bounded priority queue
one more chance to find pending neighbours. The hint contains only the
key. It cannot publish a row or cause an extra renderer pull.

## Selection at completion

Two exploratory launches passed the early hit test and then missed the
viewport by one or two 94 px card heights relative to their original
position. In both, the first revision advance preceded the launch and the
target reached the pump after page 79. The issue also matters when early
delivery does not apply. Both failures are excluded from paired timings.

The geometry test reproduces this displacement when nearby rows settle
above the selected card as a page arrives or ranks change without growth.
The original anchor abandoned the card if the displacement exceeded
the entire page growth. Now it tolerates this extra downward movement
only within the last viewport of a non-shrinking list. The reveal must
still own the scroll position. Changing filters, manual scrolling and
distant reordering release it. This test isolates a sufficient cause,
without identifying the exact rank sequence of those two runs.

## Cost of a rank gap

The first paired check with the anchor and neighbour hint gave an
earlier hit in eight of eight pairs (median 1,168 to 714 ms), but the
complete roster took longer in seven (median 3,562 to 4,271 ms).
One early high-ranked row can make every ordinary page overlap the
existing project. The append path was sorting the entire project each
time. Both inputs are already sorted, so merge from the back and stop
as soon as the new page is exhausted. Ties still favour old rows.
Moves, removals and changed assignments retain the full grouping path.

An isolated rank lookup count on Node 26.15.1 started with one row at
rank N, then appended ranks 0 through N−1 in pages of 128. For 10,000
rows, sorting called the rank function 812,456 times and the suffix
merge called it 20,060 times. At 100,000 rows the counts were 78,421,290
and 202,872. Both produced the same order. The joined array still copies
references, and interleaved pages can overlap a whole project. This is
a count of rank reads. The joined array and rendering have separate costs.

## Final Arch comparison

Use the [arrival command](2026-12-30-session-arrival.md#end-to-end-check)
with 10,000 saved sessions, then swap the two clients and repeat.
Both release clients used source `882adcb52` with the same native
probe and Dev 6748 CLI. Only the candidate included early delivery, the
relay move, viewport fix and rank merge. Each block used a warm service
and eight fresh WebKitGTK windows on Xvfb at 1600 × 1080. The order
was ABBA BAAB followed by BAAB ABBA. No build from this experiment
ran during these trials. Other jobs on the host were active.

| Median and range over eight runs per client | Control | Candidate |
| --- | ---: | ---: |
| CPU PSI some (%) | 4.99 (3.15–17.40) | 4.78 (2.38–13.91) |
| CLI dispatch to service write (ms) | 373 (268–487) | 305 (242–512) |
| First revision advance to journal submission (ms) | 440 (300–878) | 5 (4–10) |
| Service write to webview receipt (ms) | 481 (259–973) | 53 (27–153) |
| Rows when the launch entered the store | 5,792 (5,088–6,208) | 2,996 (1,860–4,800) |
| Dispatch to visible selection (ms) | 1,116 (853–1,823) | 607 (448–929) |
| Dispatch to visible selection with full roster (ms) | 3,518 (3,043–4,946) | 3,824 (3,061–5,238) |

All eight candidate pulls preceded the end of the walk (47–74 pages
versus 79). The first visible selection was 177–1,299 ms earlier
in every adjacent pair. All 16 windows passed both hit tests with the
same badge position. No roster became incomplete, reconnected or
required a generation copy. The service write also varied, so the
write-to-receipt comparison better isolates the client change.

Completion was faster in four pairs and slower in four. Its median
increased by 307 ms. The early display still costs work as the list
fills. This is a latency tradeoff for a local launch during loading.
It gives no general throughput guarantee, and busy journals can still
require the ordinary replay. The fixture excludes the creation dialog
and physical display scanout.
