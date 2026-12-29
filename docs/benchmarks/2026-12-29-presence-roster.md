# Large catalogs during desktop presence updates, 2026-12-29

## Reproduction

The desktop service can publish presence every 30 seconds or on a state
transition. Atomic replacement of `desktop-presence.json` changes the state
directory stamp even though it adds no binding. Both the filesystem and SQL
loops previously stopped at 65,536 entries. Directory entries include
non-bindings, and the SQL count includes tombstones. At the limit the
worker could no longer establish that all previously recorded files were
still present and unchanged. Linux could copy the generation on every
heartbeat. macOS could start a census.

Use the [membership driver](../../scripts/bench/listing-membership.py) with
two local release binaries. Each uses its own synthetic home, worker and
saved bindings. A fence synchronizes each presence write. The driver
waits for the ready generation to have the current root modification
timestamp, checks its complete set of source keys and polls again after
an independent addition and deletion. It samples readiness every 70 ms.
Times start after the presence command and include the source check.
CPU time is for the private worker. Counters exclude startup and both
real edits.

```sh
for count in 65000 66000 100000; do
  python3 -B scripts/bench/listing-membership.py --hgs "$candidate" --control "$control" \
    --saved "$count" --rounds 4 --presence-command --require-stable
done
```

The stability assertion applies to the candidate. It rejects a changed
generation or revision, observed unavailability, a clone or a census.
Use the default atomic file replacement without `--presence-command` to
exercise just the filesystem change. A separate `--overlap` test on macOS
can race the marker with a real addition and cannot require a stable cut.

## Worker path

The worker retains full decoded names in separate vectors for each changed
directory. Each folder admits a single canonical filename grammar. Hex
stems and hyphenated UUIDs sort in the same order as their complete decoded
bytes within each folder. The index supplies unique keys in binary order.
A non-tombstoned key must consume exactly one matching name. No names
may remain. An equal count, a shortened prefix or a file in a different
directory cannot establish equality.

Each vector element uses 32 bytes. At most 262,144 entries can contribute
8 MiB of key data, excluding vector spare capacity and allocator overhead.
The two passes still have a combined five-second deadline. Foreground
limits are unchanged. The worker reopens each affected binding relative
to the pinned directory, compares its full recorded version, rechecks
directories and reacquires the gate before using the result. Unavailable
proofs still require repair. Disk and CPU work remain linear in the files
checked, with an in-memory sort per changed folder.

## Arch

Paired release runs against Dev 6652 used three writes each at 65k and
66k and four at 100k. Both arms ran on the same host with concurrent
builds. All candidate samples kept the starting generation and revision.
The control lost readiness on every sample above 65k.

| Saved | Control witness | Candidate witness | Control copied rows | Candidate copied rows |
| ---: | ---: | ---: | ---: | ---: |
| 65,000 | 583–623 ms | 588–605 ms | 0 | 0 |
| 66,000 | 2,219–4,269 ms | 526–533 ms | 198,000 | 0 |
| 100,000 | 3,804–7,260 ms | 757–839 ms | 400,000 | 0 |

At 100k, worker CPU fell from 3,400–6,570 to 570–670 ms per heartbeat.
An independent four-write run with the stability assertion took 756–767 ms.
The old release failed the same assertion with one 66k write. The driver
also detected the subsequent real addition and deletion in every pair.
Those changes can still require a full copy.

A separate [launch trial](2026-12-29-session-start.md) used 100,000 saved
sessions and eight real detached launches of the scripted agent with
`--stages`. All eight appeared in the same visible desktop generation
after 274–331 ms. The four presence trials had no clones or censuses.
The first launch without presence still copied 100,001 rows for a missing
base. Initial warmup to the service roster took 32.5 seconds. These
measurements do not cover the initial window or a live provider account.

## macOS

The [earlier marker wait](2026-12-29-mac-membership.md) depended on the
two-second lifetime of the idle Watch observation. A valid 100k roster
check itself took 2,487–2,555 ms in a release probe. That left only the
first short wait for a marker sent **after** checking the roster.

The revised worker can wait for the **same** marker up to 7.8 seconds
from its issue, outside the writer gate. After the initial interval it
checks the publication inputs at most 160 ms apart. A changed input,
relevant event, loss or queue pressure ends the wait. Only the normal
drain can confirm delivery. Its retry and the eight-second stream timeout
are unchanged. Watch still expires its idle observation after two seconds.

These are separate runs on a busy Mac. The event daemon often used an
entire core. Only the final probe logged the durations of the pinned
check and marker wait. At eight saved sessions the checks took 6–9 ms
and the waits took 537–3,197 ms. All four writes retained the same cut.

| 100,000 saved | Missing-key censuses | Heartbeats sampled unready | Current witness | Worker CPU per write |
| --- | ---: | ---: | ---: | ---: |
| Compact roster only | 3 | 3 of 3 | 25.03–37.22 s | 19.06–26.14 s |
| With revised wait | 0 | 0 of 3 | 3.00–4.01 s | 2.52–2.57 s |

Neither 100k trial copied rows during the heartbeats. The complete census
counter exposed the extra work. In the revised run startup took 40.2 s.
The subsequent direct binding addition and deletion were detected after
13.04 s and 12.83 s. Both bypass the normal coordinated launch path.
These numbers describe background index recovery. They do not measure
how long the UI waits for a new session.

At 66k with no delay between fixture creation and subscription, the
first two of three writes saw readiness drop. A delayed feed with
binding keys copied 66,000 rows and a stream restart triggered a
census. The third write retained the cut after a 1,673 ms check and
5,641 ms wait. The worker must still recover on a coverage gap.

Repeating with `--settle 22 --saved 66000 --rounds 4` delayed subscription
after fixture creation. Two writes retained the cut. One copy and one
restart remained, so the strict stability assertion still failed.
Setup timing alone does not explain the recoveries. Native callback
timeouts also affected isolated Mac tests during these runs.

In a separate `--saved 8 --rounds 4 --presence-command --overlap` run,
all four additions raced a pending marker. All four waits stopped after
277–287 ms with changed inputs. All four censuses included the added
key, and the final addition and removal matched the expected source sets.
