# Activity writes and session discovery on 2026-12-29

## Which work overlaps

The session listing and content search use separate indexes. Both watch the
session directory because it can still contain legacy bindings. Creating and
unlinking SQLite's Activity rollback journal changed the directory timestamp.
On the next discovery pass search visited all binding paths even when their
contents were unchanged. The listing worker also had to establish that the
session set was current.

On Arch an independent 45 s inotify sample counted 57 creations and 57
deletions of `events.sqlite3-journal`. Events can overlap a binding write
or be coalesced before the next check. These counts cannot tell us how
many extra walks happened. Another 45 s sample during background search on
Dev 6666 saw 33 journal creations, 33 deletions and 33 legacy binding
publications. The large busy search worker already coalesces discovery
over ten seconds. Changing the journal cannot eliminate a walk that a
real binding change also requires. A private 88-file control also
reproduced the invalidation with a presence update alone.

## Isolating commits on Arch

Use a private temporary directory and the `ListingIndex`, `sample` and
`counted_worker` helpers from [listing-membership.py](../../scripts/bench/listing-membership.py).
Keep the same release CLI (Dev 6662) for the worker and for
`hgs __state search --index-discover`. Change only the test executable
used to write Activity. A uses the original DELETE rollback mode.
B uses TRUNCATE. Both use the same six-event fixture.

1. Create 10,000 saved bindings. Run the writer once and warm search.
   Start the listing worker and wait for a current directory stamp and
   the exact expected set of keys. Confirm a repeat discovery stages zero paths.
2. Run ABBABAAB in that directory. To switch writers, invoke the selected
   writer for one warm-up batch before **each** sample. In the fixture
   environment only, set `ZERUS_FULL_OWN_FIXTURE=1` and pass
   `--exact state::journal::full_own_message::fixture --ignored --test-threads=1`
   to the Rust test executable. Check one test ran. Let both indexes settle,
   verify zero paths on a second discovery and wait 450 ms.
3. Record the directory timestamp and worker CPU. Run the same writer
   again. Time a single discovery including CLI startup. Require completion
   and check exact current listing membership again. After 450 ms record
   the worker CPU delta and check six new journal rows per invocation.
4. Insert one more saved binding. Require 10,001 staged paths and all
   10,001 keys in the new listing generation or revision.

| Writer | Directory changed | Paths staged per sample | Discovery wall time, ms | Listing worker CPU, ms |
| --- | --- | --- | --- | --- |
| A | 4/4 | 10,000 | 62.6, 85.6, 70.7, 81.8 | 70, 90, 90, 100 |
| B | 0/4 | 0 | 4.2, 4.9, 5.0, 7.1 | 10, 10, 10, 20 |

The added binding passed both checks. A separate 2,000-session run in
two directories staged 2,000 paths four times with A and zero four times
with B. Staging counts paths checked, not messages decoded. The CPU
samples include the waiting interval and have roughly 10 ms resolution.
Arch CPU pressure (PSI some avg10) ranged from 14% to 24% in the completed
10,000-session series. Under heavier concurrent work an earlier warm-up
exceeded the discovery deadline. Even a zero-path check once took 164 ms.
Use the work counts for comparison. These samples do not predict frame
latency or the frequency of independent Activity writes.

## Mac event traffic

A separate 48 s observation of the recursive macOS event stream counted
1,086 notifications, including 586 for replica storage, 88 for telemetry,
44 for analytics and zero for content search. Search was quiet in that
window. The four subtrees do not contain listing inputs. The listing
callback can discard their ordinary changes before copying paths or waking
the worker. Tests inject 4,352 auxiliary events in bounded callbacks and
check a real binding, the delivery marker and loss handling. Filtering
cannot prevent an upstream stream overflow or establish why a large
catalog missed a delivery deadline.

## Correctness limits

SQLite still owns the rollback file, locking, durability and recovery.
Its first creation, a legacy DELETE writer, a real binding change or an
atomic presence replacement can still invalidate discovery. Existing WAL
connections retain their mode. Live search already requests fresh history.
For archive-only searches the database and WAL have a separate change
check. A changed or unknown baseline keeps the bounded fresh search available
even if a later directory walk reuses the same archives. This may keep
results partial until the archive index is rebuilt. The usual fresh-search
limits and verification of individual matches still apply.
