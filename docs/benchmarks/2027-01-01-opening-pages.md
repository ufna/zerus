# First connection and project placements

The [previous project check](2027-01-01-project-pages.md) left two
separate bursts in a fresh desktop window. Reproduce them with the
same isolated service and cold layout, one opening per service.

## What the regression tests cover

* With a checked desktop service and an empty source, queue Probing
  and Reconnecting at attempt zero, then 512 inserts. The previous
  pump returned 512 rows for a limit of 128. The new pump delivers
  the initial notice on the first page. It keeps the local composer
  online and reports the pending catalog. Even if the walk finishes
  before the first pull, the closing Live waits for that computer's
  last page.
* Lose the transport, or report a new reconnect with rows already
  retained. The change and pending rows must still arrive together.
  Removals, replacements and retry failures keep the same rule.
* Move one displayed session into a new project with 512 unseen rows
  queued. The old pump returned 513 placements. The new one sends
  129 on that page, including the displayed move with its headers.
  An unseen row that changes project before delivery arrives directly
  in its latest project.
* Deliver a page before the project list loads. When the projects
  arrive, cover those earlier rows as well as the current page. After
  reopening an empty window, only the rows replayed into that window
  need placements.

The native grouping records the window generation on the existing
row slot after coalescing. A new window advances one counter.
An ordinary partial page reads first placements directly from the
slots. A real revision still delivers all outstanding moves for
previously displayed rows, even when the headers are identical.
The row limit does not cap those moves or archive updates.

Run `cargo test --locked --lib pump::tests::` in `client/src-tauri`.
In `client/core`, run
`cargo test --locked --lib -- swarm::grouping:: batch::tests::`
and `cargo test --locked --test archive_grouping`.

## What the real window added

The tray can already be following the service when the webview
attaches. Replaying the mirror into that empty window requeued the
same Reconnecting notice, restoring the barrier. A first candidate
passed the direct pump checks but still sent all 1,434 pending rows
on Arch. Now replay skips only the exact notice already waiting for
the first page. The test
`replay_does_not_turn_an_outstanding_opening_notice_into_a_disconnect`
exercises this order.

The [first-opening procedure](2027-01-01-project-pages.md#how-to-check)
used WebKitGTK under Xvfb with 50,000 saved sessions, Dev 7254 CLI and
a fresh service for each opening. A diagnostic release build recorded
the row budget, pending rows, delivered rows, placements and the
initial notices. Counters ran on both paths. At startup we observed
two local Reconnecting notices at attempt zero and one replay.

The final pair ran the candidate first, then the same diagnostic
binary with both changes disabled. All four pulls below had a limit
of 128. Neither window had a removal or replacement on those pulls.

| Pull | Pending rows | Delivered rows | Placements |
| --- | ---: | ---: | ---: |
| First, control | 1,152 | 1,152 | 1,152 |
| First, candidate | 1,192 | 128 | 128 |
| Project update, control | 12,659 | 128 | 12,659 |
| Project update, candidate | 13,875 | 128 | 128 |

The project update is the last pull with two headers before the
third project appeared. The selected badge remained in place in all
1,604 observations across the two windows. The [host checks](2026-12-31-window-load.md)
recorded concurrent builds and peak CPU over 98% in both trials.
These counts demonstrate reduced work per pull. They do not measure
a change in frame times or overall loading speed.
