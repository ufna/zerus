# Saved session projection and Mac index recovery, 2026-12-29

## What restarted the worker

Dev 6608 (`e0fbbecd3`) sometimes delivered every live update and still
failed to replace the catalog after a simulated revision gap. Two trials
missed the final 45 s check. One ran alongside a compiler. In the other,
Watch delivered all six groups within 948 ms each. It started 23 replacement
attempts, hit 18 admission timeouts and validated none. Watch consumed
5.59 CPU seconds and the index worker 19.05 during those 45 seconds.
An independent run on the same base with extra counters did recover.
Treat this as an intermittent load case.

The private build logged only aggregate causes on a synthetic fixture.
In that successful repeat the worker had already restarted native discovery
46 times before the first timed group. Its 256-entry queue overflowed.
Two delivery marker timeouts also discarded the worker state. A new
worker stream after an error counts as another `stream_start` in the same
process, as specified by [worker accounting](2026-12-22-index-reasons.md).
The Darwin integration test still reconciles all committed starts with
the generation and checks the permitted labels and absence of copies.

The parallel saved-page projector divides a large page between the
listing thread and up to two scoped helpers. Only the first thread set
the thread-local Watch scan policy. For 160 distinct short transcripts
the installed binary created 212 scan-cache files, two for each of the
106 off-thread rows. In a separate large fixture we found 13,318 files.
The stream was recursive and admitted derived cache writes before
checking whether each path could identify a binding.

The helpers now opt into the existing bounded Watch cache. Darwin also
filters the scan-cache subtree before queue admission, including writes
by other readers and cache misses for large histories. Loss flags still
reach the consumer. Neither the delivery barrier nor the checks on real
bindings, stream loss, directory membership or publication changed.
The 160-row regression verifies all session keys and model values and
requires zero files in this private scan cache.

## Reproduction

Use a release CLI and an isolated disk fixture. Repeat without
`--revision-gap` to change the synthetic favorites file at the same
point without raising the retained-revision floor. On Linux add
`--host-pressure --fixture-parent "$short_disk_path"`.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$cli" \
  --saved 10000 --canonical-saved 5 --live 21 --events 6 \
  --history-events 50000 --stages --journal --tool-events --tool-exits \
  --hook-locks --count-clones --jitter --verbose --trace-publishers \
  --start-during-walk --revision-gap --idle-before 2 --idle-after 45
```

`baseline_worker` reports cumulative work at the matching cut before
the first timed group. `index` reports subsequent changes through the
matched final index sample. `replacements` spans the first validated
catalog through the final quiet check. A missing final acceptance or an
unobserved requested gap fails the trial and now includes counters in
the error. Live timings end at Watch. They exclude UI and display work.

## Fresh fixtures on Mac

Each row uses a new directory. Control and candidate use the same
Dev 6608 base. The second control includes private diagnostics.
Setup includes creating sessions, histories, the worker and the first
catalog. CPU measures process seconds in the final 45 s.

| CLI | Gap | Setup to first catalog s | Native restarts at last worker sample | Max group ms | Watch / worker CPU s | Last walk accepted |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| Control | No | 76.2 | 45 | 850 | 2.05 / 1.85 | Yes |
| Control with diagnostics | Yes | 75.5 | 46 | 966 | 1.90 / 2.08 | Yes |
| Candidate | No | 49.4 | 4 | 968 | 2.60 / 2.02 | Yes |
| Candidate | Yes | 50.7 | 4 | 763 | 2.61 / 2.05 | Yes |

Both candidates converged, with 5 and 7 scan-cache files respectively
across the entire fixture. The second observed the gap nine times in
coalesced requests. The first copied 46,310 rows before the baseline
and zero during activity. The second copied 114,927 before and 20,042
during activity. Delayed binding events can still exceed the point
update limit or arrive before a delivery marker. Avoid inferring
a general latency or copy reduction from these short runs.

## Delayed fixture events on Mac

In a separate gap pair, we paused for 60 s immediately after generating
the saved records and before switching to the counted worker. A second
FSEvents stream on the synthetic state directory counted events by
path category and flags, without logging paths. The candidate ran first.
The host was busier at its start following an unrelated build.

| CLI | Worker setup to first catalog s | Cache events in the first minute of worker setup | Feed restarts before timed activity |
| --- | ---: | ---: | ---: |
| Candidate | 27.0 | 12 | 4 |
| Dev 6608 | 50.7 | 26,703 | 43 |

These are delivered event counts. A single atomic replacement can
produce multiple events. The observer grouped them in one-second
intervals. Even after the pause it saw 5,824 events with flags
`0x19100` for binding-shaped files between launching the candidate
worker and obtaining the first catalog. The control saw 3,873.
Fixture generation still affects both runs. A fixed delay cannot
guarantee that the system has delivered all the setup events.

The candidate left 6 cache files and the control left 13,316.
Both observed the gap, accepted the last walk and copied 20,042
rows during activity. Maximum group latency was 891 ms on the
candidate and 730 ms on the control. Worker CPU in the last 45 s
was 2.06 and 1.99 seconds respectively. The clear win is less
cache traffic and fewer resets during startup. This pair does
not show faster live updates.

## Linux check

The Arch candidate ran alongside other build activity. Sampled host
CPU / I/O PSI some percentages cover each active interval. The control
without injection took at most 490 ms per group at 2.62 / 0.42%.
With injection the maximum was 607 ms at 2.63 / 0.18%. Both started
with a single census, copied zero rows and accepted the last walk.
Index worker CPU time in each 45 s settling period was 0.62 s.

For comparison, two Dev 6608 pairs also recovered. In the first pair
one second of I/O pressure reached 31.85% after the measured groups
had finished. The second pair peaked at 466 and 468 ms per group with
active CPU / I/O PSI of 2.97 / 0.52% and 3.14 / 0.64%. These runs check
delivery and bounded background work and do not establish an Arch
speedup.
