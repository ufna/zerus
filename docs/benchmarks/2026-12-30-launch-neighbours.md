# Delivering neighbours during launch, 2026-12-30

## Where the neighbours went

An early launch can reach the renderer while the native catalog walk is
many pages ahead of the visible list. The [launch journal check](2026-12-30-launch-journal.md)
made early delivery more common. The existing rolling tail could already
promote nearby keys, but each new page replaced those hints. A regression
test inserts the launch at rank 500 and queues 299 more rows before a
128-row pull. The control delivered row 000 after the launch. The test
requires row 499 through row 476, followed by ordinary progress with all
800 keys delivered exactly once.

Even a perfectly preserved page tail can miss the saved order. On the
first window the fixture assigns ranks during delivery. On subsequent
windows the new launch usually belongs after the saved ranks, including
rows the walk has yet to visit. In a separate WebKitGTK experiment we
loaded 10,000 rows of one project in 192-row pages. We revealed its last
row on the page starting at 3,072. In four trials per case, a DOM
observer counted 526 row additions over the whole run with ordinary
delivery, 246 when we included the last 24 predecessors at 6,144 and 26
when we included them with the launch. This controlled experiment used
known ranks and no IPC.

## Limits

- Keep up to 24 preceding page keys when the first journal hint arrives.
  The rolling tail continues independently. Only keys are retained,
  each limited to 2 KiB including the computer. Current rank, computer,
  project and pending value still decide what the renderer can receive.
- For a verified early local run, look up at most 24 saved predecessors
  in the project's rank tree, before filtering by machine. A new member
  uses the end of the project. This lookup never assigns ranks.
- Use at most one named window on the current baseline cursor when the
  service advertises support. Existing viewport requests and filter
  searches take priority. Their offsets and counts do not include this
  response. The normal controls on bytes and promoted IDs still apply.
  Every returned row goes through ordinary page validation, membership
  tracking and journal replay. No separate cursor or roster is built.
- Viewport priority stays at 48 keys. Neighbours share the 32 journal
  places and never displace a journal key. At least 48 slots of a
  minimum 128-row pull remain for ordinary progress. Removal, replacement,
  disconnect and grouping barriers retain their atomic delivery.

## Arch release builds

We used the [arrival driver](2026-12-30-session-arrival.md#end-to-end-check)
with the Dev 6785 CLI, 10,000 saved rows, isolated presence, stage
measurements and a 1600 × 1080 Xvfb desktop. The control was
`407764913` with the same window counters. The candidate added the
queue and named window changes. Four blocks each used a fresh fixture
and eight windows in ABBA BAAB order. We reversed the GUI arguments
for the second and fourth blocks. The benchmark observes the first of two consecutive
badge hits and checks the same selection again with the full roster.

`mounted` counts newly observed row elements added to the list from
the first visible hit through the full-roster check. It excludes the
initial viewport and moves of surviving elements. `below_px` and
`full_below_px` measure how much list height remained below the viewport
at each proof. Older windows may omit these counters.

| Measurement, median (range) | Control | Candidate |
| --- | ---: | ---: |
| CPU pressure, some (%) | 7.26 (3.53–22.76) | 6.43 (2.82–25.40) |
| Row mounts after first hit | 94 (6–425) | 0 (0–6) |
| Row mounts on repeat openings | 132 (27–425) | 0 (0–5) |
| Service write to webview receipt (ms) | 86 (38–253) | 72 (35–221) |
| Dispatch to visible selection (ms) | 820 (599–1,435) | 740 (595–1,691) |
| Cumulative batch application (ms) | 2,871 (2,081–4,888) | 2,429 (1,985–4,569) |
| Dispatch to full roster (ms) | 4,325 (3,144–7,314) | 3,621 (3,081–7,133) |

The first windows added six or seven rows. All repeat openings ended
at the bottom of the list. All 32 trials kept the badge at y = 636.5
at both checks. No trial required a membership copy. In every adjacent
pair the candidate added fewer rows. Thirteen of 16 pairs finished the
roster earlier, ten showed the launch earlier. Other work including
compilation continued on Arch. CPU pressure differed between trials,
and the slowest launch was on the candidate. The reduction in DOM work
was consistent. End-to-end timing and tail latency remain load dependent.

## Larger fixture

The same candidate ran two launches with `--saved 50000 --rounds 2`
and a fresh private home. During the first attempt both hit checks
passed on both launches, but fixture teardown timed out. A private
content search worker was still using its 120-second pass. It finished
normally after the 30-second helper deadline. The GUI benchmark now
allows that pass in addition to the teardown grace. The measured
intervals and the wait for actual helper exit are unchanged.

On the repeat, the initial service took 56.7 s to fill its catalog while
other builds were active. The launch measurements start after this
warm-up. Each includes a fresh window.

| Measurement | First window | Saved order |
| --- | ---: | ---: |
| CPU pressure while observing the launch, some (%) | 4.81 | 3.47 |
| Dispatch to service write (ms) | 380 | 523 |
| Dispatch to visible selection (ms) | 694 | 927 |
| Row mounts after first hit | 6 | 0 |
| Dispatch to full roster (ms) | 15,623 | 20,852 |
| Cumulative batch application (ms) | 10,566 | 15,622 |
| Longest batch application (ms) | 317 | 322 |

Both selections stayed at y = 636.5 without a second reveal. Neither
launch required a generation copy. This small scale check has no paired
control. It also shows the limit of neighbour delivery. Applying the
entire catalog still takes seconds and individual batches can stall
the window long after the selected row is visible.
