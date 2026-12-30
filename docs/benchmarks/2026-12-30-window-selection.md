# First session selection and creation cards, 2026-12-30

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
