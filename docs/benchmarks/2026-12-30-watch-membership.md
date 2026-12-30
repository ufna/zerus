# Watch delivery of saved session additions and removals on 2026-12-30

The [worker trial](2026-12-30-saved-membership.md) eliminated generation
copies for single direct edits of saved bindings. Watch still treated
each advance of the membership counter as a reason to rebuild its entire
roster. That put the edit behind the scheduler's minimum gap between
walks and then charged the cost of a new walk.

## Measurement

Each release CLI starts a private worker. After the worker readiness
checks, a new Watch subscription reads the entire fixture. The timer
starts immediately before creating or unlinking one interrupted, idle
binding and stops at the corresponding catalog delta. A ping after
each delta captures the applied index cut and walk counters before
the next edit. Four consecutive pairs produce eight timings per row.
Each delta must advance the stream cursor once and carry exactly the
expected key and operation. The candidate must also apply a single
revision of the same index, count one membership edit and start no walk.

| Host | Saved rows | Build | Median ms | Range ms | Extra walks |
| --- | ---: | --- | ---: | ---: | ---: |
| Arch | 10,000 | Dev 6715 | 3,079 | 2,774–3,820 | 8 |
| Arch | 10,000 | Candidate | 250 | 246–256 | 0 |
| Arch | 66,000 | Candidate | 249 | 232–253 | 0 |
| Mac | 10,000 | Dev 6715 | 3,929 | 1,339–4,052 | 8 |
| Mac | 10,000 | Candidate | 259 | 236–291 | 0 |
| Mac | 66,000 | Candidate | 256 | 198–273 | 0 |

The 10,000-row workers run concurrently on independent directories.
Their readiness checks share barriers. Watch edits wait for their own
previous delta, so the two series end at different times. The 66,000-row
trial runs alone. Other builds ran on Arch throughout. CPU PSI some
avg10 was 9.21% before the pair, 2.45% after it and 2.93% after the
larger trial. Worker-only readiness times on Arch were similar in the
pair (87 and 90 ms for Dev 6715, 88 and 90 ms for the candidate).
On Mac they were 170 and 207 ms versus 184 and 195 ms. The two Mac
workers started the Watch trial with different generation numbers and
the same number of rows. All cut assertions compare each worker to its
own previous state. Every control walk reported `point_interval`.

The table predates one additional check of the stored journal byte
count on insertion. With this check enabled, a separate 10,000-row
Arch run delivered 20 consecutive edits in 84–254 ms with one revision
and no walk per edit.

These samples measure an already delivered catalog through the Watch
stream. They exclude cold start and screen rendering. They are too
small for a tail latency guarantee. A separate Arch check with eight
synthetic launches and 10,000 saved sessions reached the idle desktop
service row in 283–320 ms. Those live launches have their own delivery
path. This check provides no evidence of a launch speedup.

## Conditions and costs

Watch checks one retained membership transition against its applied
cut. It projects only the new row or verifies the departing identity.
Shared inputs, terminal ownership, current publication and the source
are checked before the change is installed. A competing write, missing
history, ambiguity, in-flight listing or change involving a live session
retains the ordinary reconciliation path. The full walk scheduler is
unchanged.

The listing worker verifies source order during the existing packing
pass. An eligible roster stores one additional machine-word index per
row for later snapshots. Removal swaps in the last physical row and
moves any pending workspace check. A middle edit can shift a suffix of
the index vector and growth can reallocate vectors. It no longer needs
to decode and project all saved records or rebuild the name set for
a single removal. The remaining timings are consistent with the Watch
poll interval.

## Reproduction

```sh
python3 -B scripts/bench/listing-membership.py --hgs "$candidate" \
  --control "$previous" --saved 10000 --rounds 1 --settle 2 \
  --presence-command --require-stable --require-isolated --require-point-edits \
  --watch-pairs 4 --require-watch-edits
python3 -B scripts/bench/listing-membership.py --hgs "$candidate" \
  --saved 66000 --rounds 1 --settle 2 --presence-command --require-stable \
  --require-isolated --require-point-edits --watch-pairs 4 --require-watch-edits
python3 -B scripts/bench/session-start.py --hgs "$candidate" \
  --saved 10000 --rounds 8 --stages --settle 3 --isolated-presence
```
