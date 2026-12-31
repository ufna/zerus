# New sessions during background updates

## What the window measured

On Dev 6967, six openings per platform with 10,000 saved sessions
showed the new card and retained it at the final check. With 50,000
saved sessions and a separate launch project, all four Arch openings
and three of four Mac openings showed the card before the full list.
The first Mac opening logged the following sequence in milliseconds
relative to dispatch.

| Observation | Time |
| --- | ---: |
| First revision advance observed by the window | −116 |
| Service commit | 372 |
| Last baseline page, 392 of 392 | 4,226 |
| Launch read from the journal | 4,229 |
| Batch received | 4,257 |
| Row in the store | 4,264 |
| First successful badge hit | 4,338 |

Both optional reads were spent with zero entries retained. There was
no generation copy. The delay preceded IPC delivery to WebKit. All
eight 50k trials failed the aggregate CPU threshold despite zero build
detections. This trace gives event order and cannot establish typical
latency. See the [host guard](2026-12-31-window-load.md).

Two more Mac fixtures with two launches each did not reproduce the
long wait. In one, the same existing key had two journal revisions
before dispatch, with Git availability changing from unavailable to
not_repo. The first read caught one update and the second included
the new launch. The original slow trace did not record the contents
of its two reads.

## Controlling the order

The native client test
`two_metadata_updates_do_not_spend_the_launch_probes` returns the old
row first, then two distinct revisions of it on separate pages, then
one new run. It holds the last page until the assertions finish. With
the original replies the client spends both reads on the old row and
the launch waits for the last page. With the new hint only the launch
triggers a read. Both paths replay from the original revision, deliver
the final Git state and expose the launch exactly once.

The service test
`local_baseline_distinguishes_updates_from_rows_after_its_fence`
uses SQLite and real Watch frames. It checks repeated pages at both
revisions, an insertion, the independent replay and a peer control.
The existing index on generation and row ID answers the existence
query. The lookup never examines session JSON. A walk retains one
result, skips unchanged revisions and stops probing after a positive
lookup. There is no timer or extra IPC request. A baseline can now
deliver an updated pre-existing run in its ordinary position even
when the client has yet to visit that row.

## Window reproduction

Use the candidate CLI and two release clients. The control understands
the original journal protocol and ignores the new field. Use the
unbundled local builds on an unlocked Mac and omit Xvfb there.

```sh
xvfb-run -a -s '-screen 0 1600x1080x24' python3 -B scripts/bench/session-start.py \
  --hgs "$cli" --gui "$candidate" --control-gui "$control" \
  --saved 50000 --rounds 8 --window-state arrival --background-turn \
  --cold-layout --launch-project --isolated-presence --journal-hint \
  --optional-stages --settle 2 --quiet-host
```

The background turn uses the existing synthetic agent in the private
tmux server. It waits for the desktop catalog to observe idle, busy
and idle on that exact run before dispatching the new session.
The turn is outside launch timing and inside the load guard.
Two service writes can coalesce into one observation in the window.
Check the native read counts, the retained prefix and whether the
launch is visible before the final page. The first and final checks
require two consecutive animation callbacks with the selected badge
in the viewport and a successful center hit. They do not measure
the creation dialog or physical display scanout.

## Arch window check

The first eight openings alternated control and candidate in ABBA BAAB
order. The release control was Dev 6967. The release CLI and candidate
used the same source with the new service and client behavior. The
background turn was observed before every launch. The service and
worker stayed up across all eight windows.

| Observation | Control | Candidate |
| --- | ---: | ---: |
| Independent journal reads | 2 | 1 |
| Entries retained for verification | 0 | 3–6 |
| Pages read by the first native pull of the launch | 392 | 126–152 |
| Launch pulled before the last page | 0 of 4 | 4 of 4 |
| Selection missing or displaced after first hit | 0 | 0 |

Three openings included compiler or test detections. In the five with
no such detections, the control reached 392 pages three times and the
candidate reached 131 and 144. All eight exceeded the CPU guard.
The first hit came earlier in each candidate window and the full roster
finished later. These observations establish a change in delivery order.
The speed of the full walk needs separate qualification.
