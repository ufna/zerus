# A launch while the window loads, 2026-12-30

The [first selection measurements](2026-12-30-window-selection.md)
separated the arrival of the new key from a probe that waited for every
saved row before selecting it. The new `arrival` mode sends the launch
as soon as the window starts and uses the existing name index to select
and reveal the session once, as soon as its key arrives.

On Arch with 10,000 saved sessions, the initial three controls recorded
the service write at 356–553 ms and the key in the window at 3.26–3.75 s.
CPU PSI some was 35–43% with concurrent builds. There was still a queue
even after removing the full roster requirement for selection.

## What changed

After the native walk and revision checks, the renderer can still have
thousands of ordinary rows waiting for delivery. Each window pull keeps
up to 48 viewport requests first, then up to 32 hints, each at most
2 KiB including the computer ID. The journal has first claim on those
32 places. A rolling tail of 24 page keys can fill unused places with
nearby predecessors of the first journal key in the same project and
on the same computer. This is a best effort for appended sessions.
Custom ranks and interleaved hosts can leave the tail unrelated.
Even a minimum 128-row page has room for at least 48 ordinary rows.
Journal hints expire on the next pull. Only the current pending map
supplies values. Removals and other atomic changes
keep their existing barriers. The native walk still reads through the
baseline before replaying its journal. The change does not advance a
cursor or expose unverified rows.

In an early trial the selected badge was visible at 6,016 rows and
offscreen at completion. A page can fill a gap between the top visible
neighbour and the explicitly revealed session. The list now preserves
the revealed card's position across compatible inserts while it is fully
visible. Scrolling away, changing selection or filters, or moving the row
to a distant rank restores ordinary anchoring.

A separate mounted WebKitGTK check revealed the last of 501 cards in
a 701 px viewport. Inserting a single 94 px card immediately above the
target moved its top from 607 to 701 px before the change. With the fix
it stayed at 607 px after inserting 1, 128 and 1,000 cards in sequence.
After a manual 17 px scroll, another insert left the scroll offset alone.

## End-to-end check

Use the [launch fixture](2026-12-29-session-start.md) with two release
clients built with the same arrival probe. On Linux prepend
`xvfb-run -a -s '-screen 0 1600x1080x24'`. Use a visible desktop on Mac.

```sh
python3 -B scripts/bench/session-start.py --hgs "$cli" --gui "$gui" \
  --control-gui "$control" --window-state arrival --saved 10000 \
  --rounds 8 --settle 2 --stages --isolated-presence
```

The driver alternates fresh windows in ABBA BAAB order on one warm
service. It launches a scripted agent through the real CLI. Each proof
requires two consecutive animation callbacks with the selected matching
badge fully inside the viewport and passing a center hit test. The first
callback of the pair gives `frame`. The client repeats the proof at the
complete roster without a second selection or reveal (`full_frame`).
When the first proof already has all rows, it counts for both. The
fixture excludes the creation dialog and physical display scanout.

## Cost of showing the launch early

The first implementation prioritized just journal keys and held the
reveal. On Arch it showed the selection earlier in 8 of 8 adjacent
pairs, median 2,132 to 1,183 ms. Median complete roster time increased
from 3,607 to 4,019 ms. The second series reversed the order and had
lower contention. In that series all four pairs took 608–1,630 ms
longer to finish. Both clients used source `00317519e` with the probe,
with and without these initial changes.

A separate temporary WebKitGTK fixture rendered SessionList with
5,000 cards plus the last card of a 10,000 row project. It delivered
the gap in 128-row pages, one per animation callback. With the last
card revealed, 514 neighbouring DOM rows were mounted over the course
of loading. With the first card selected, none were mounted. Skipping
animations on bulk inserts still mounted 514. An ABBA check that
included the nearest 24 predecessors at reveal cut the mounts from
514 to zero in both trials. The selected card kept its final position.
This motivated the bounded page tail above.

## Final Arch comparison

Two eight-launch blocks used ABBA BAAB and BAAB ABBA. Reverse the
client arguments in the second block and relabel the results. The
control used `00317519e` with the arrival probe. The final client was
rebased onto `e747ee68d`, which also includes a workflow refactor.
Both used the same Dev 6739 CLI and private WebKitGTK windows on Xvfb.
Each column gives the median and range of eight runs.

| Measure | Control | With priority, anchor and page tail |
| --- | ---: | ---: |
| CPU PSI some (%) | 4.89 (2.15–9.05) | 3.36 (1.90–6.27) |
| Service write complete (ms) | 302 (213–452) | 341 (219–444) |
| Batch received (ms) | 1,298 (1,114–1,682) | 829 (567–1,005) |
| Row in store (ms) | 1,363 (1,167–1,754) | 871 (604–1,040) |
| Rows on arrival | 8,000 (7,360–8,256) | 6,552 (6,016–6,844) |
| First visible selection (ms) | 1,553 (1,351–2,022) | 1,030 (721–1,200) |
| Visible selection with full roster (ms) | 2,780 (2,217–3,367) | 2,526 (2,378–3,499) |

The new key arrived 939–2,095 rows earlier and the selected badge was
visible 205–1,163 ms sooner in every adjacent pair. All eight final
windows reported the same badge position at both checks. All 16 runs
retained the expected roster without a reconnect, incomplete source or
generation copy. Completion was faster in five pairs and slower in three.
Parallel load and the different bases limit attribution of elapsed time.
There is no general throughput or subsecond guarantee. The remaining
time between the service write and batch receipt includes the native walk
and renderer pull cadence. Measure those separately before changing
journal traversal or increasing frame size. The
[follow-up walk measurement](2026-12-30-catalog-walk.md) separates
these stages and checks the selected card again after rank changes.
