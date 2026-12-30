# Launches during journal activity, 2026-12-30

## What still waited

On Arch with 10,000 saved sessions, Dev 6775 could show a single new
run [before the walk ended](2026-12-30-catalog-walk.md). Two of eight
diagnostic launches still reached the renderer after all 79 pages.
One first saw the journal advance 44 ms *before* dispatch. In the other,
the target already had two versions. On a second pass we compared field
names in successive versions of the isolated fixture after each trial.
Two of nine completed launches had exactly two target upserts differing
only in `git_metadata_state`. Their journal submissions were 310 and
306 ms after the service write. The next launch passed the first hit
test but timed out with the row selected and off screen. We stopped that
block and excluded it from the comparison below.

## Bounded display and ordered replay

The optional independent read can recognize a new run at the end of one
ordered page. Older revisions may describe other runs with different
names. Repeated versions of the target must match in every field except
Git metadata availability. A first read ending in a listed run or a
multi-row revision permits a second read only on a newer watermark.
The local initial walk keeps at most one page of 128 entries. The
ordinary replay checks that exact prefix, delivers other keys, skips
only the covered versions of the displayed key and handles later changes
and removals normally. A short or different prefix fails the walk.
No early read finishes membership or changes the replay cut.

The gated desktop fixture blocks the last page. It checks early delivery,
unchanged watermarks, the retry limit, different activity, same-name
replacement, replay divergence, a truncated prefix, journal pagination,
later updates and deletion. The isolated window probe reports `checks`
(independent reads) and `prefix` (entries retained for verification)
at the first native pull. Older clients omit these counts.

## Keeping the selection visible

In a separate WebKitGTK window (1440 × 940), we rendered the application
with one synthetic project, rows 0–3199 and 9976–9999. We revealed the
last row with provisional rank 3190 × 1024 + 1 and appended 192 rows
while restoring its final rank and switching the computer to live in
one batch. Its shift exceeded the page growth. The original badge at
y = 788.5 left the viewport. The candidate kept it at y = 788.5. After
a manual scroll both kept scrollTop 297551. With an already live list
both kept 299231. This reproduces a sufficient cause of lost visibility.
The timed-out launch did not record its sequence of layout changes.

## Arch comparison

Use the [arrival driver](2026-12-30-session-arrival.md#end-to-end-check)
with 10,000 saved rows and swap the GUI arguments for the second
eight-launch block. The Dev 6775 CLI and service were identical within
each pair. We compared its installed release GUI to a local release build
from the same source (`10e353a8a`) plus this patch. Each window ran on
Xvfb at 1600 × 1080. We also sampled at most 12 changes after each trial
from the private fixture to identify the types of updates. No builds or
test suites from this experiment overlapped the comparison. Other work
on Arch continued throughout. Values are medians with ranges.

| Measurement | Dev 6775 | Candidate |
| --- | ---: | ---: |
| CPU pressure, some (%) | 7.82 (3.75–12.42) | 7.84 (2.37–13.40) |
| Dispatch to service write (ms) | 433 (270–593) | 438 (290–572) |
| First revision advance to journal submission (ms) | 8.5 (5–509) | 8 (3–12) |
| Service write to webview receipt (ms) | 101 (70–569) | 63 (44–96) |
| Dispatch to visible selection (ms) | 896 (564–1,188) | 769 (558–967) |
| Dispatch to visible selection with full roster (ms) | 3,562 (2,176–4,864) | 3,741 (2,126–4,834) |

All 16 windows passed both hit tests at y = 636.5. In one control trial
two Git-only versions waited 509 ms from revision advance to submission.
In one candidate trial the probe retained both versions and submitted
the second after 8 ms. All eight candidate pulls preceded the end of the
walk. The candidate showed the selection earlier in six adjacent pairs
and completed the roster earlier in four. One candidate trial reported
an index membership copy of 10,002 rows. Both clients used the same
worker code. We kept that trial in the results.

## Concurrent activity

In a separate eight-launch block we added a second anchor to the private
fixture and adjusted the expected counts by one. On the window signal
we sent both anchor agents `busy` on even trials or `idle` on odd trials
in one tmux invocation. We waited 120 ms on even trials and used the
usual isolated presence write and wait on odd trials before dispatch.

Two of the four candidate windows needed a second check. They retained
5 and 19 entries and pulled the launch on pages 45 and 58. The first
advance preceded dispatch by 355 and 60 ms respectively. Submission
followed the service write by 60 and 37 ms. Another candidate window
retained two Git-only versions. All eight hit tests passed at first
selection and again with full membership. One further membership copy
of 10,004 rows occurred. In both trials with a copy the index already
reflected the launch within 6 ms of observed idle. The counters cover
the whole interval including the observation after launch. They do
not establish which write caused the copy.

The sample is small and concurrent work varies. These measurements
exercise a specific wait during startup. They do not establish a tail
latency bound or a speedup for loading the entire list. Full roster
work and time before the service write remain substantial.
