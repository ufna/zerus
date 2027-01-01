# First launch in a large session catalog

## Two independent reasons for rediscovery

On macOS, Dev 7322 with 50,000 synthetic saved sessions delivered the
first new idle binding to the index in 409 ms. The same worker lost
readiness shortly afterwards for about 25 s. It spent 12.48 CPU seconds
in that round and 0.12 in each of the next two. No build was detected.
The host exceeded the CPU threshold, so these are diagnostic samples.
The first visible badge alone misses the subsequent work.

The legacy binding namespace includes the state root. An unrelated cache
directory changes its timestamp. A second creation can interrupt the
unlocked roster check or supersede its result before writer admission.
On an empty, caught-up FSEvents batch this used to start a `missing_keys`
census. A new root stamp now permits one more check outside the writer
gate. Both changes must preserve the directory identity, other binding
namespaces and controls. The second check must still pass the ordinary
cut, roster, native barrier, directory, gap and writer checks. Persistent
churn still requires reconciliation.

Separately, every projected row in a full census writes to the bounded
revision journal. On a large catalog this evicts the interval proving the
old in-place changes. In the next slice the previous cut then fails its
coverage check and the independent census starts over. Retire that old
cut in the transaction that trimmed its proof, with readiness still off.
A full census has no base dependency. Generation copies, active updates
and damage already present at admission retain the ordinary checks.

## Reproduction

Use the isolated `scripts/bench/session-start.py` fixture with a release
CLI, `--saved 50000 --launch-project --isolated-presence --journal-hint
--optional-stages --settle 2 --quiet-host`. For the window add
`--gui PATH --window-state arrival --background-turn --cold-layout`.
Observe generation, readiness and revision in the private certified
database, the floor in `source_change_state` and the foreground worker's
accounting. The counters can arrive at publication, well after the cause.

For the isolated race omit the window. In the fixture only, after the
first successful trial and before sampling final worker counters, wait
650 ms, create the state subdirectory `replica`, wait 290 ms and create
`usage-cache`. Check readiness after another 800 ms and wait for recovery
if needed. The same CLI without these creations completed three launches
without a census. The interval deliberately targets an in-flight check
and is machine-dependent. The native tests inject the changes at that
boundary and exercise continued churn separately.

| macOS release CLI | Ready at check | Extra censuses | Worker CPU, s | Launch through check and recovery, s |
| --- | --- | --- | ---: | ---: |
| Dev 7322 | No | missing_keys, coverage | 11.34 | 23.18 |
| Same source with the index fixes | Yes | None | 1.60 | 2.17 |

These are two individual trials. The check interval includes the
deliberate sleeps. Both passed the host guard during the trial, with
21.67% and 22.99% busy CPU and zero compiler samples. One compiler sample
during candidate setup excludes a startup time comparison. The first
idle row was already certified in 367 and 398 ms respectively. The
improvement is in continued availability after that point. On the old
CLI the journal floor was 49,989 at revision 68,306. By revision 68,434
the generation and scan had reset. The original point was 50,002.
The Linux regression expires the same prefix inside a projection slice.
It checks rejection of the old cursor, exactly one new census and a
certified complete result in the original epoch.

## What ran in the slow window batches

The first long batch selected the incoming session. In three WebKitGTK
windows the later pause occurred with 40,415, 43,327 and 41,662 delivered
rows. A temporary counter around Solid's update function recorded 5,610,
6,025 and 5,802 computations respectively, with zero virtual list row
mounts in those three batches. No builds were detected. Host CPU exceeded
the quiet threshold, so use these samples for attribution only.

The local service reports when it has caught up. Every eight-row counter
subscribed to this bit through `computerFresh`. The regression in
`list-refresh.perf.test.ts` toggles the bit twice on a mixed project.
On the original code the 256 local rows were visited 512 times. The
new project totals apply the local contribution once per affected project
and revisit zero rows. The connected filters and unread count remain
independent of this adjustment. Offline computers still use their own
connection state. Filtered lists can still re-evaluate visible membership.

Opening Activity also read the scroll container's height while changing
the detail view. With at most nine items even a one-row viewport and eight
rows of overscan include the whole transcript for any valid anchor. The
new opening calculation defers the height read until it can affect the
result. This does not eliminate the cost of mounting the detail view.

Tracing geometry reads after this change found another forced layout.
With zero transcript rows, the first reset called `virtualizer.measure()`
and the element observer read `offsetWidth` on the Activity scroller.
The virtualizer now attaches with the first row. The independent panel
resize observer stays active and supplies initial widths for an empty
pane. The real virtualizer test in `activity-opening.render.test.ts`
checks both the absence of that read at mount and rendering on delivery.

An eight-window comparison alternated temporary release probes against
one warm service. Both included the short Activity change. Only the
candidate included the counter change. This comparison predates the
empty pane attachment fix. The probes counted synchronous
Solid computations and sampled all batches over 25 ms. All eight passed
the selection and final roster checks. In the control the four service
batches ran 5,329 / 5,812 / 5,607 / 6,007 computations, of which
4,800 / 5,224 / 4,986 / 5,368 were small block counts. None of the four
candidate windows had that burst. Compilers were present in every round.
Do not use these durations to estimate a speedup.

## Linux first window and the state root

On Arch with 50,000 saved sessions, the first window in the release
comparison triggered a generation copy. Subsequent windows on the same
fixture did not. Repeating with Dev 7369 first also copied 50,002 rows.
Counting only the time to the visible selection misses this work.

Use the window reproduction above with a new fixture for each trial.
Observe the private state root with inotify and sample the certified
database read-only. In two diagnostic Dev 7369 trials, creation of
`replica` was followed by `usage-cache` and receipt index setup.
Readiness dropped for about 15 seconds and the generation advanced.
Worker accounting attributed both copies to `membership`. Precreating
just those two directories before starting the same worker avoided the
copy. The host did not pass the quietness guard. Compare readiness,
generation and row counts only.

Keeping the Dev 7369 window fixed, a single fresh check alone still
copied the generation. Creating the receipt database and its SQLite files
interrupted the second check. A 40 ms collection window avoided the copy
in one of two trials. In the other trial the last group of events arrived
about 70 ms after `usage-cache` (sampled every 22 ms). Linux now gives
an already pending burst one idle poll interval, up to 140 ms in total.
No writer lock is held. A real binding or control event ends the poll and
remains in the batch. Neither a timeout nor silence is evidence of a match.

With that bound, three fresh trials kept the first generation ready.
All three completed the window checks with zero extra censuses, copies
or feed restarts. The window still reported 15, 7 and 3 batches over
50 ms respectively. Builds were present in every trial. This confirms
the change in index work only.
