# Live status during a failed saved check, 2026-12-29

## Two ways to lose a live read

The [copy tests](2026-12-28-copy-writers.md) left occasional multi-second
stalls. Private release builds on Dev 6604 source `bc50b94e0` recorded the
controller's poll, refresh and walk decisions with timestamps. The traces
contained no session names or content. The temporary diagnostics are not
part of the release.

* Arch, group 17 of 28. A revision gap already required a replacement.
  At 639 ms Watch consumed the last journal events. The five-second probe
  joined the queued read of 32 live rows. At 651 ms the saved check
  failed before the worker read a single terminal. No further journal
  event arrived. The replacement started at 2,111 ms, its live sample
  finished at 2,192 ms and all rows arrived at 2,194 ms.
* Mac, first Ready group. The saved check failed 45 ms before the group
  began. Five new journal batches saw an unpublished revision from
  137 to 1,165 ms. The generic failure had disabled live sampling until
  the paced walk. That walk started at 3,719 ms and all rows arrived at
  3,838 ms. The third copy did not reach the required phase within 30 s
  so this is evidence for one transition only.

Both paths still require a complete walk. A failed saved check now has
its own scheduling reason. Its worker can read just the requested live
names for display, without approval or completion reconciliation. The
read uses the delivered checked roster with at most 128 uniquely tracked
terminals. Require exact structure, membership, key, run, session and
conversation. Reject the entire sample on ambiguity. A quiet check
requests no extra terminal read. Subsequent publication waits may sample
new activity without delaying the walk. Keep the existing cost budget,
backpressure, independent invalidations and cursor checks.

## Reproduction

Use an isolated local disk fixture and a release CLI. On Arch add
`--fixture-parent "$short_ext4_path" --host-pressure`. No desktop or
display stages are included.

```sh
python3 -B scripts/bench/live-status.py --watch-only --hgs "$cli" \
  --live 32 --events 2 --saved 10000 --canonical-saved 5 \
  --history-events 50000 --journal --stages --tool-events --tool-exits \
  --hook-locks --count-clones --trace-publishers --jitter --verbose \
  --during-copy --after-replacement-ms 4330 --idle-after 18
```

The driver changes the synthetic favorites file and waits for a new
accepted walk. This can spend the early retry opportunity. Offset the
first Working group from that walk's start to bring Ready close to the
next periodic probe. The Ready timer begins only after the driver sees
progress copying a new generation. It ends when all 32 statuses arrive.
The target offset is advisory. Check `first_group_offsets_ms`, the
per-group times and the saved check counters. A probe after delivery can
also increment a counter. Never attribute all of `walk_queue` to an
individual group. The queue may predate the first hook.

## Arch

The first driver used the same setup with a private timing print, took
the baseline before changing favorites and allowed 12 s to settle.
A is installed Dev 6604. B adds live reads on failed checks on the same
source, before extending this to an existing optional publication retry.
CPU and I/O are host PSI some percentages during Ready, including
concurrent work. Each trial copied 10,032 rows and accepted the last
walk. The two groups in each trial are sequential.

| Build | Working target ms | Ready start ms | Ready ms | CPU / I/O PSI % | Saved check failed by delivery |
| --- | ---: | ---: | ---: | --- | --- |
| A | 4000 | 4474 | 4188 | 4.75 / 2.32 | Yes |
| B | 4000 | 4482 | 496 | 5.80 / 2.28 | No |
| B | 4330 | 4979 | 798 | 8.96 / 1.23 | Yes |
| A | 4330 | 4857 | 3552 | 3.50 / 0.19 | Yes |
| A | 3830 | 4362 | 515 | 5.98 / 0.47 | No |
| B | 3830 | 4465 | 781 | 6.99 / 0.51 | Yes |

Only the 4,330 ms pair hit the failed check in both builds before
delivery. The control was faster in the early pair. An unaligned
six-group control with 57.63% active CPU pressure reached 4,049 ms
and is excluded from this comparison. These samples test a scheduling
collision. They do not establish an overall p95 improvement.

### Final driver and candidate

The final driver measures the active interval after the setup barrier.
Use the command above with the two offsets below. C includes the existing
optional retry case. Both builds used the same base as above. Each row is
a fresh fixture. The Ready start is relative to the accepted preparatory
walk's dispatch. PSI covers only Ready. All four trials copied 10,032
rows, reported a failed saved check and accepted a final replacement.

| Build | Target ms | Ready start ms | Working ms | Ready ms | Ready CPU / I/O PSI % |
| --- | ---: | ---: | ---: | ---: | ---: |
| A | 4350 | 4854 | 292 | 5813 | 2.05 / 0.17 |
| C | 4350 | 4857 | 292 | 505 | 5.43 / 0.45 |
| C | 4480 | 4973 | 278 | 795 | 5.84 / 0.58 |
| A | 4480 | 4968 | 276 | 3199 | 4.73 / 0.37 |

Both controls started a replacement during Ready. Both candidates
delivered all keys before dispatching that walk. Working times were
similar. The slower control had lower CPU pressure than its paired
candidate in both comparisons. Other processes were running throughout.

## Mac

Among three early B trials of six groups each, one completed all
three copies, checked the final live bindings and accepted the final
walk. Its maximum was 1,054 ms. One timed out waiting for copy
progress before the next trigger. Another delivered all groups but
had no accepted final replacement at the 25 s barrier. A separate
retention-gap run missed its 17 s acceptance barrier too. Keep those
failures separate from measured delivery times.

In a mixed trial one foreground session changed 36 times while the
other 31 shared a tool cycle every 100 ms. All 236 background cycles
ran with no skipped slots. Foreground p95 was 633 ms. The first
transition took 4,251 ms. This run logged a terminal read failure,
34 feed restarts and no failed saved check. The final walk succeeded.
These counters cannot identify why the terminal read failed. Do not
classify a failed terminal identity check as a saved-only change.
