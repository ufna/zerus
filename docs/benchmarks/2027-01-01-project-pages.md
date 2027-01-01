# Project updates during the first catalog walk

The [assignment check](2027-01-01-project-assignments.md) left an
occasional long application near a project change. A separate path in
the desktop pump could drain thousands of pending session rows into
one frame.

## What changed

The native project controller and the desk tap already see the raw
organization event. The window receives its projection through
`Grouping`. Queuing the raw event in the desktop coalescer as well
set the row barrier, even though the pump cleared the raw payload
before sending the batch.

Keep the native observation and wakeup. Skip only the redundant queue
entry in the desktop pump. A revision still sends the headers and
outstanding project moves together, including assignments for rows
outside the page. A removal, replacement or loss of connection still
requires an atomic batch. The shared coalescer keeps its existing
behavior for other consumers.

## How to check

Run `cargo test --locked --lib pump::tests::` in `client/src-tauri`.
Queue 512 distinct rows and move a displayed session into a new
project. With a limit of 128, the old pump returned all 512 rows.
The new pump returns four pages of 128. Check that the tap received
the digest, the first page moves the displayed session with the
headers, every delivered key has a placement, and Live arrives on
the last page. A separate test checks journal priority and removal
of a pending key after a project failure.

For the [window reproduction](2026-12-31-window-arrival.md#window-reproduction),
use 50,000 saved sessions, a cold layout and one CLI. Run each
variant separately with `--rounds 1` and omit `--control-gui` so each
opening gets a fresh service. Check the transition from two project
headers to three. Record the row limit, pending and delivered counts,
presence of a raw organization event and any other barrier in the
same pull. Check the selected badge throughout the walk.

## Arch window observations

We used two copies of the same diagnostic release binary built on
7cd7a04b3, switching only whether the pump enqueued the raw event.
The CLI was Dev 7239. Temporary counters sampled pending rows before
the pull and outgoing rows after coalescing. The table covers the first
five completed openings. We monitored host load throughout and also
waited for a quiet interval before launches starting with opening 3.

| Opening | Raw event queued | Requested | Pending | Delivered |
| --- | --- | ---: | ---: | ---: |
| 1 | Yes | 128 | 5,587 | 5,587 |
| 2 | No | 128 | 4,435 | 128 |
| 3 | Yes | 128 | 4,243 | 4,243 |
| 4 | No | 128 | 5,971 | 128 |
| 5 | No | 128 | 7,857 | 128 |

These pulls had one organization event, no removal or replacement
and no computer state change away from Live. The selected badge stayed
visible and in place through all five walks. The first four openings
included a copy of 50,002 rows by the index worker. The fifth had no
such copy. The row limit applies to the window independently of that
background work.

The [host checks](2026-12-31-window-load.md) disqualified the timing
comparison. These observations establish a change in batch size only.
Initial connection batches can still be large, and a real project
revision can still send thousands of assignments ahead of pending
rows. The table covers only the pull at the project transition and
counts session rows separately from assignments.
