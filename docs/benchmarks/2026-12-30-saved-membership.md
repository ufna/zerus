# Isolated saved membership edits on 2026-12-30

One direct addition or removal of an interrupted, idle saved binding used
to copy the active generation. At 66,000 saved sessions the worker copied
66,000 rows on insertion and 66,001 on removal. This happened on both
Linux and macOS. A directory event by itself does not establish that the
roster is unchanged.

## Measurements

Each release CLI ran a private resident worker on a separate fixture.
The trial sent one real presence command, waited for the workers to reach
the same stage, created one saved file and then removed it after the
worker published the new set. The edit timers include polling at 70 ms
intervals and checking the entire set of source keys against the current
directory stamp. These are elapsed times through the independent check.
They do not measure a rendered frame or the latency of a normal launch.

| System and build | Add ms | Remove ms | Worker CPU ms, add / remove | Rows copied, add / remove |
| --- | ---: | ---: | ---: | ---: |
| Mac Dev 6706 alone | 5,171 | 5,623 | 3,470 / 3,700 | 66,000 / 66,001 |
| Mac Dev 6706 paired | 7,621 | 5,277 | 4,500 / 3,580 | 66,000 / 66,001 |
| Mac candidate paired | 275 | 196 | 40 / 10 | 0 / 0 |
| Arch Dev 6706 alone | 2,073 | 2,076 | 1,780 / 1,790 | 66,000 / 66,001 |
| Arch Dev 6706 paired | 2,240 | 2,575 | 1,950 / 2,230 | 66,000 / 66,001 |
| Arch candidate paired | 110 | 106 | 10 / 0 | 0 / 0 |

One trial per row. The two workers synchronize before addition. Each
removes its own file after its own successful read. Other work was active
on Arch, with CPU PSI some avg10 at 2.30% before and 3.75% after the
pair. CPU time rounds to the process accounting resolution. A zero
sample can still include work. The Mac candidate was measured before
the final changes to transition eligibility and retained page validation.

The controls lost readiness and attributed one copy to `missing_base`
and one to `observation`. Both candidates retained the generation,
advanced by exactly one revision per edit and showed no observed
readiness loss, census, clone or feed restart. The reproducible result
is the removal of the two copies. Timing samples are too few to estimate
percentiles or the frequency of these direct edits in ordinary use.

## Safety checks

A single file can change membership only at an unchanged shared writer
position. An addition must have no existing source or matching identity.
A removal requires the exact old source and snapshot plus confirmed
absence through the native delivery and final version checks. It closes
the active proof interval only after rechecking the latest rows. An
unproven edit, a pending launch, a conflicting identity or a mixed batch
takes ordinary repair.

Internal readers can still reconstruct the preceding cut. A deleted
row is merged into the bounded source stream in order, even when it is
the only row or falls on a page boundary. Its evidence is the retained
row and a journal tombstone. Collection of mutable source tombstones
cannot erase it. A missing version or journal entry rejects the cursor
even if the affected row lies outside the requested page.

Watch must refresh membership. Public CLI continuations still require
the current cut. On Arch a private candidate worker with 13 initial
sessions ran two add/remove cycles for each of the legacy and ID
layouts. Dev 6706 and the candidate CLI refused all 16 stale continuations
with empty stdout and returned the expected names without duplicates in
all 16 fresh listings.

## Time to the Watch delta

On Arch with 10,000 saved bindings, a separate run traced four consecutive
add/remove pairs on one Watch stream after the worker-only checks. The
driver waited for each delta and a counter barrier before changing another
file. It required one cursor advance and exactly one expected key in each
delta. Both CLIs delivered eight correct transitions.

| Build | Worker-only add / remove ms | Time to Watch delta ms | Queued ms | Walk work ms |
| --- | ---: | ---: | ---: | ---: |
| Dev 6706 | 287 / 287 | 3,124–3,827 | 1,410–2,523 | 732–952 |
| Candidate | 75 / 76 | 1,195–3,826 | 149–2,764 | 826–970 |

The worker samples and Watch transitions use different edits. Every
transition still needed one full Watch walk. Dev 6706 reported
`row_refresh_unavailable` or `revision_tombstone`. The candidate reported
`point_interval` because the membership counter invalidates saved-row
replacement. The listing scheduler spaces full walks by at least four
times the last walk cost in the normal case. In a separate diagnostic
run the first addition after an eight-second pause queued for 149 ms,
spent 889 ms in the walk and arrived after 1,271 ms.

This trial establishes a worker cost reduction. The delay to a Watch
consumer remains significant. The next question is whether a validated
single membership change can update Watch's roster, ordered slots and
subscriptions without a walk. Reducing the global interval alone would
allow more of those full walks to compete with live work.

The [Watch follow-up](2026-12-30-watch-membership.md) tests direct
delivery of these edits on a complete roster.

To reproduce the Watch trial use `--saved 10000 --watch-pairs 4` in the
command below and run the builds separately. The optional Watch stage
starts only after the standalone worker measurements.

## Reproduction

```sh
python3 -B scripts/bench/listing-membership.py --hgs "$candidate" \
  --control "$previous" --saved 66000 --rounds 1 --settle 2 \
  --presence-command --require-stable --require-isolated --require-point-edits
```

Omit `--control` for one worker. The assertions apply to the candidate.
Omit `--require-point-edits` when measuring a build that copies the
generation. The test uses disposable data and does not change installed
session files.
