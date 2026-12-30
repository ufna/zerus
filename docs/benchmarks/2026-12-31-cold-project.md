# Opening a project before the first catalog finishes, 2026-12-31

[Delivering saved predecessors](2026-12-30-project-boundaries.md) helps
on repeat openings. On an empty layout the first project has no known
last rank. When a new session appears at the start of the second project,
its header can stay still while each page changes the visible cards above
it. On Arch Dev 6815, one isolated 50k opening produced 316 neighbour
entries in 58 changes. Every entry was from another project. The selected
card remained at the same height in all 493 samples.

## Method

The service is warm. Each WebKit window starts without saved member ranks.
The driver removes only the layout file inside its private fixture between
windows. It records how many files were present. The same service, CLI and
project membership serve both builds in ABBABAAB order. Each launch adds a
session. The first opening can also receive a new project header during
startup. Synthetic data, CPU pressure and the number of openings limit
timing comparisons.

```sh
xvfb-run -a -s "-screen 0 1600x1080x24" python3 -B scripts/bench/session-start.py \
  --hgs "$cli" --gui "$candidate" --control-gui "$control" \
  --window-state arrival --saved 50000 --rounds 8 --settle 2 \
  --stages --isolated-presence --launch-project --cold-layout
```

The same command without `--cold-layout` keeps the first window's ranks.
The [visible neighbour counters](2026-12-30-project-boundaries.md) exclude
the selection. `loading` counts samples with the source reconnecting.
`held` counts samples with a valid temporary tail. Neither counter
contains a session identifier. First and final hits still require the
selected status badge under the hit-test point. The final hit also
requires full roster membership.

The live-status probe sends frame details and hit coordinates as two
complete JSON lines with the same sequence number. This fits the native
500-character limit, including the prefix. The driver accepts older
single records, bounds pending joins and reports truncated records
directly. A partial frame cannot pass either hit check.

## Iterations

In the first prototype the previous project's visible tail remained
eligible only while its absolute indexes stayed the same. In four 50k
windows that still gave 29, 50, 38 and 37 changes. Priority delivery can
leave gaps before the tail. A page can fill these gaps and append later
cards together. A mounted component test exercises that case, scroll,
keyboard selection, clicking a held card and returning to ranked order.

The next prototype located the run by rank. It also measured how often
it was actually active. In four 50k openings the selection was visible
for 1,766 samples. The reconnecting check matched zero of them.
`Pump::take_window` intentionally presents a connected local service as
live during the walk. Its service snapshot can mark the catalog current
before all the inserts have reached the renderer.

The new display flag travels with the computer update. The native test
publishes 129 inserts with a 128-row pull. The service snapshot clears
its delay while one row is still pending. The closing computer update
travels with the final row. Tests also cover a reconnecting source,
changes to the held rows, a project move and a deletion.

## Release comparison on Arch

We used the command above with the binaries exchanged so the change
opened first (A). The reference (B) was Dev 6815. The candidate was
built on b15cae626 with the pending flag and rank lookup. The later
guard for a disconnect during the hold is covered by the mounted test.
The CLI was the same in all eight openings. Each of the last seven
windows removed one saved layout. None of the eight named requests
returned any predecessors. Other builds and tests ran on this host
during the comparison.

| 50k saved sessions, four launches each | Reference | Change |
| --- | ---: | ---: |
| Frames sampled | 1,874 | 1,988 |
| Changes of visible neighbours | 272 | 4 |
| Neighbour entries, all from the previous project | 1,711 | 28 |
| Newly mounted rows including overscan | 3,536 | 52 |
| Missing or moved selection samples | 0 | 0 |
| Median host CPU pressure, some (%) | 26.73 | 30.45 |
| Median dispatch to service write completion (ms) | 623 | 646 |
| Median service completion to first visible selection (ms) | 515 | 526 |
| Median dispatch to first visible selection (ms) | 1,138 | 1,171 |
| Median dispatch to full roster hit (ms) | 25,198 | 23,107 |
| Median store applications over 50 ms | 71 | 24.5 |

The reference changed neighbours 45, 83, 76 and 68 times. Each changed
window settled once to its real project order, replacing seven visible
cards. The temporary tail was active for all 1,894 samples during
delivery. The reference lacks that diagnostic. Median times for individual
stages need not add up to the median total.

These are isolated desktop launches with a synthetic roster. The order
change is repeatable in this case. First selection took slightly longer
in the median and host CPU pressure ranged from 17.92% to 40.28%.
This run cannot distinguish a small timing regression from load variation.
Long store applications remain even with stable neighbours.
