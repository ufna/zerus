# Public-content index component

This crate is the storage/query slice of `zerus-5wmh.66.2.2.1`. It creates no
worker or service. Qt keeps its existing search contract. Next probes for the
additive indexed-query capability and retains the existing bounded scan when
coverage needs it.

The root CLI prepares its private, disposable index after a search request.
One coalesced helper owns the selected state directory, detaches with all three
standard streams closed, and stops after draining the queue or a 120-second
lease. A later search restarts unfinished work. No native agent, provider host,
canonical session record, consent or action is changed by preparation.

`hgs search --index-status` reports coverage without creating an absent index;
`--index-step`, `--index-discover` and `--index-catchup` remain bounded diagnostic
operations. Exact-target steps accept the existing `content-search-index-v1`
request. Public Codex, Claude and Kimi text keeps the existing parser, redaction,
source fingerprint and exact run/conversation/archive checks. DeepSeek and other
unsupported histories retain their bounded native/legacy fallback.

The helper enumerates up to 1,024 entries, 1 MiB of paths or 25 ms per
slice, whichever limit comes first. It sorts just that window by path to
keep adjacent headers on nearby SQLite pages. It stages the window in
transactions of at most 256 entries before yielding the directory iterator.
The explicit discovery command keeps its existing traversal order and budgets.
Small search headers are prepared across the catalog before historical
message ingestion, so a long history cannot hide later sessions from fresh
fallback. Each slice consumes at most 128 public records, 4 MiB of retained
metadata and history, and 250 ms. Preparation and interactive catch-up use at
most 32 file opens. Background history ingestion allows 96 opens across the
page, with up to 32 in an individual source step. Cold metadata preparation
has a separate 256 MiB aggregate raw-I/O bound. One record and its transient body remain
capped at 64 MiB, and at most 32 source handles are retained. It validates canonical
JSON and retains only search fields, excluding private job output. Small
projections (at most 1 MiB each) live in a bounded 32 MiB / 50,000-row cache.
Every cache reuse opens the canonical file without following its final link and
checks its native file identity, length and timestamps (including Unix ctime).
Replacement, deletion or in-place edits invalidate the projection. Larger
public snapshots retain their original metadata/history limits.

History ingestion shares one immediate SQLite transaction across a queue page
of at most 16 sources for interactive catch-up or 32 for the detached worker.
A query priority visit occupies one of those slots. The worker checks up to
four previously indexed bindings once per page and independently revalidates
every source it ingests. After the
first visit, it starts another source only while the page has used less than
25 ms and 512 KiB of the ingestion byte budget. An admitted source keeps the
remaining slice budget. Matching projections and unchanged queue fields are
not republished. The worker commits messages, source checkpoints, queue position
and coverage together. A failed page rolls back and resumes from the previous
commit. Individual provider problems still have their own fallback status.
Exact-target diagnostic steps retain their per-source commits.

On large backlogs, the detached worker takes the next regular queue entry
first and can group the remaining visits by source key. This reuses index
pages for messages, sources and input cursors. The optimization requires
at least 512 pending rows and at least a quarter of the catalog pending.
It probes at most 31 consecutive source entries, counting completed rows
against the limit. Fewer than 16 usable neighbors leave the normal page
unchanged. A priority request or its reserved regular turn also keeps the
normal order. Only the regular head advances the durable queue cursor on a
grouped page. The source position is an in-memory hint that can be lost on
restart. Every source still undergoes the same independent binding checks.

New caches use partial indexes for unknown headers, invalid records and
references with fallback disabled. Fallback totals come from the existing
transactional counters. Purging a retired source walks the unique message
index in message-key order and deletes at most 32 documents. Existing caches
keep their original indexes so an upgrade does not walk or rebuild them.
Completing a live source updates only its queue completion flag when the
fallback value already matches.

A census retains its native directory iterators and at most one deferred path
between slices, under a private discovery lease. Interrupted/changing censuses
never prove absence; a crash drops the handles and starts an incomplete pass.
The worker coalesces directory changes for one second after reaching the end
of a walk in the same namespaces, or ten seconds with more than 500 paths
and history still pending. It prepares the staged headers before
processing history. Already queued sources can advance during this interval
even if the walk saw concurrent changes. Each source still needs its own
fresh binding and transcript checks. Only a complete, current census can
prune missing paths or establish catalog readiness. An unchanged path updates
only its census marker. History reads use a 32 KiB buffer under the 2 MiB
read cap, charging prefetched bytes but advancing only past consumed input.

During that ten-second interval the worker yields for twice the time spent
on each history page, between 1 and 80 ms, after releasing the transaction.
Discovery, header preparation and foreground queries keep their own budgets.
Repeated visits skip unchanged source and coverage updates. Saved positions
advance in place to avoid rewriting the primary key indexes during replay.

The persisted queue and message cursors survive independently. An older decoder's
refusals are revisited in indexed batches of at most 32. `unknown_metadata` means
unprepared identity, while `invalid_metadata` means a failed metadata or binding
validation; neither is inferred from a missing search match. A constant-size
`worker.json` reports running, complete, pending or unavailable preparation.

Foreground discovery retains its 500-file / 2,000-entry / 4 MiB raw-I/O / 500 ms
bounds. It uses the compact projections rather than repeatedly reading large
private histories. Small catalogs may wait up to 2 seconds for initial
preparation only when a worker is running or has just been launched. A launch
reservation, throttled retry or failed launch skips that wait. Catalogs above
500 candidates return bounded partial results while the helper continues.
No partial inventory establishes absence.

Both ingestion and fresh scans validate Codex JSON before skipping records
outside the public message and session boundary shapes. Only candidate rows
need a full JSON tree. To compare release binaries on synthetic Linux or macOS
transcripts, run `python3 bench/search-transcripts.py OLD NEW` from the repository
root. The benchmark alternates the binaries, checks the same 21 hits and reports
median wall and user CPU time. Add `--cold` to hold the worker launch lock
without preparing the catalog. Use `--indexed` to exercise fresh fallback
through the index and report the first scan separately from subsequent runs.

On Linux, `python3 bench/search-catchup.py OLD NEW` prepares 1,200 synthetic
archives, adds eight histories and replaces one live binding every 20 ms for
up to five seconds. It measures public messages indexed during the writes,
time to drain and logical worker I/O from `/proc`. Both runs must eventually
index all 4,096 messages. Use `--seconds 0` for a quiet catalog.

Use `python3 bench/search-catchup.py OLD NEW --archives 1024 --cold single`
to measure the first pass with one short public message per archive and a
second pass with no changes. Use `--cold empty` for empty histories.
For 1,500 current sessions, pass `--archives 0 --current 1500 --cold single`.
Add `--init-with OLD` to create the empty schema with the old CLI before
populating each fixture. This measures upgrades separately from fresh caches.
Select a disk-backed `TMPDIR` when measuring storage traffic. The worker's Linux
`/proc/PID/io` counters are reported in MiB. Compare logical reads and writes
(`rchar`, `wchar`) separately from storage I/O (`read_bytes`, `write_bytes`)
and cancelled writes. Fixture creation is outside the measurement.

The indexed fallback can remember contiguous spans of Codex rows that
decoded without a public event. Each scan still opens the original transcript
and reads every possible message, correction and conversation marker. Bad or
oversized lines remain visible to the coverage checks. A checksum binds the
offsets to the decoder revision, session, run, conversation, archive, path
and open file version, including native identity, length, modification and
change times. A changed input or damaged map requires an ordinary scan.
If the version changes during a skip, the affected transcript is unavailable
for that pass. No result or query text is stored in the maps.

The first eight windows of at least 4 MiB use individual maps in the private
index directory. Each of the 256 slots holds at most 2,048 spans of at least
8 KiB and one checksum, up to 32,800 bytes per slot. Slot collisions cost a
cold scan. Other windows of at least 512 KiB share one file of at most 576 KiB
and 500 maps under the same span and checksum limits. A scan reads this file
at most once. When it builds new shared maps it publishes them together with
the maps reused during this scan in one atomic replacement. A busy publisher
can defer the write. Smaller windows always use the ordinary scan.
Skipped spans still count against the original per-file and total transcript
budgets, preserving the order and set of covered histories. The optional
`fallback.discovery.skipped_parse_bytes` counter reports logical bytes skipped
by the decoder, including any bytes already prefetched by the reader.

`hgs search --indexed --query TEXT --limit 1..100 [--cursor CURSOR]` keeps the
`content-search-query-v1` response, exact navigation identities, insertion-bound
cursor, 512 posting-candidate limit and 2 MiB indexed reply cap. Every result
still needs fresh binding and transcript/wire fingerprint proof. Live histories
retain a fresh bounded fallback channel, capped at 5 MiB. A complete fresh
fallback can establish complete combined coverage even while the advisory live
index is partial; an incomplete fallback stays visibly limited/unavailable.
Unsupported, missing, malformed and over-limit sources remain explicit, never
empty-match evidence. Fresh fallback duplicates take precedence in Next.
The desktop reconciles exact journal sequences, then pairs a full user or
assistant journal entry with at most one matching transcript turn within
three seconds in the same session, run, conversation and archive. It keeps
native repeats, truncated previews and distinct tool events. The renderer
still receives only the public preview and its navigation fields.

The optional `--context` flag adds up to two public conversation excerpts
on each side of a match in reading order. Both progressive reads accept it.
Fresh transcript scans collect neighbours as they decode rows and discard
superseded provider IDs. For ordinary indexed documents the host seeks the
exact source and message, then checks at most 128 adjacent row IDs per side
within the page's remaining verification allowance. It excludes other sources,
journal echoes and IDs replaced by a live suffix. Journal matches use indexed
sequence ranges in the anchor's conversation. Context can be incomplete at
batch boundaries, after eviction or for split documents. The host drops
optional excerpts before they could displace a match from either reply cap.

When a live transcript grows, a query checks its binding, file identity, saved
head and cursor samples. It validates the whole unread suffix from the last
consumed line, including any earlier append only partly ingested by the worker.
The cap is one worker read (2 MiB) and three ingestion slices (384 rows) per
source per page, within the shared 8 MiB, 512-record and 500 ms query budget.
The query never advances the ingestion cursor. It can keep older verified hits,
excluding snapshots and IDs reused in the suffix. Journal hits still need
their own proof. An oversized, unstable or invalid suffix leaves the source
pending for catch-up. The fresh scan stays enabled. A single queue ID can
prioritize one pending source. The worker rechecks its binding and resumes
the ordinary queue before another priority turn, including across restarts.

Kimi still admits only exact, unique main-agent public wire text under the
existing bounded profile-inventory and locator checks. No engine is contacted.
Cursor continuations keep their original insertion high-water while background
work proceeds. Forgotten/replaced sources cannot publish cached text, and the
index grants no authority to session actions or cleanup. Copied/restored loose
permissions, links and configuration mismatches still fail back to bounded
search on a first page; a stale cursor requires a new query.

`Index` uses Unicode simple-case-folded two-character postings, followed by the
same literal regex match as current search. A new search samples up to 12
evenly spaced pairs, sampling up to 16 timestamps from each of the ordinary
and multipart posting lists per pair. It prefers a short list, then a prefix
reaching further back in time. Every exact match contains the selected pair.
The cursor pins that choice, with the first pair as the default for older
cursors. Queries evaluate at most 128 posting candidates per page, with at
most 200 hits and 2 MiB of payload. A query-bound
keyset cursor preserves its insertion high-water mark while new records arrive;
even a page containing only nonmatches or retired sources advances the cursor.
Callers must follow the cursor rather than treating an empty partial page as
proof of no matches. Status uses transactionally maintained counters, without
catalog enumeration or full-table counts.

Each ingest call accepts at most 16 messages, 512 KiB of encoded public data
and 32,768 distinct postings. Each message holds at most 128 KiB of public text.
An over-limit message must leave coverage incomplete and retain legacy fallback;
the source adapter may later add overlapping fragments with exact original
message identities. An unconsumed source cursor or skipped text never establishes
complete coverage.
The caller supplies cancellation, monotonic deadline, byte/file/row budgets and
idle CPU/I/O priority. The desktop coalesces local history changes and requests
finite catch-up passes through the same single worker as the CLI. A pass with
no measurable progress does not authorize an endless retry.

The database grows on demand. The adapter starts with a 1 GiB page cap per
state directory and adds 1 GiB for each 16 GiB free, up to 4 GiB total.
Reopening with less free space preserves the existing file size as a floor.
The first expansion of a previously evicted cache reuses the bounded replay
protocol. An ordinary later eviction does not trigger a replay loop.
Normal writes stop 8 MiB below this ceiling so the next startup migration can
allocate pages. Before a worker slice, less than 4 MiB of headroom under the
normal limit triggers a separate, bounded eviction step. A query opening an
initialized database needs no writer lock for setup. Foreground reads can wait
up to 350 ms per SQLite lock. The single worker uses a 16 MiB page cache target
to reduce dirty page spills and retains a 50 ms lock wait inside its slices.
A busy receipt check defers a hit without retiring the source.

SQLite's DELETE journal is
bounded by one database image plus page headers; status reports that combined
disk ceiling. There is no WAL, disk temp store or automatic full VACUUM.
`evict` deletes at most 32 oldest documents and marks coverage incomplete; freed
pages are reused. A failed batch, including a full database, preserves the
caller's input cursor. Catalog/indexing/unavailable/eviction coverage is explicit.
Cold or incomplete coverage must retain today's bounded search fallback.

When upgrading a v1 index that already lost payloads to the old cap, the
worker pages through 32 saved input cursors at a time. It reopens affected
queue entries, invalidates the Activity checkpoint and requests a replay.
The old transcript stamp and offset survive until the existing source check
permits a rewind. Each page commits with its resume key. Ordinary evictions
at the new cap never start a replay loop. The switch to compact storage
rearms replay once if the previous format already evicted documents.

An oversized transcript record limits coverage. The worker keeps consuming
the source until it reaches the end, including normal records after a skipped
line. A one-time repair pages through 32 cursors per transaction to requeue
active, unavailable histories left incomplete before EOF. It preserves file
identity, the offset and the skip flag for verification before reading.

### Compact postings and online conversion

Public text, receipts, source proofs and retirement stay on the owning
computer. Each desktop merges bounded replies. Each unique folded pair is
a single hexadecimal UTF-8 token in a contentless SQLite FTS5 table. This
retains two-character searches including punctuation, without passing user
input to the FTS query parser. Positions and token counts are omitted.
Both SQLite secure deletion and the FTS5 secure-delete option are enabled.
A deletion trigger rebuilds the tokens from the public body before removing
it and deletes the posting and order mapping in the same transaction.

Messages and physical parts have separate maps. A positive integer FTS rowid
orders each map by timestamp, original id and physical id. Two indexed neighbor
lookups place a new row using the timestamp bits where possible. Ties and
backdated inserts keep the exact order. If a gap has no available integer,
that document uses the ordered v1 tree. The next page locates its boundary
from the logical cursor, then reads descending rowids with an upper bound.
The query merges the two streams with one lookahead each. There is no global
sort or renumbering. High-water marks for insertion and part publication
remain independent of rowids.

Opening an old database captures the last physical id in each table. The
worker converts at most 16 documents and 32,768 pairs per transaction, aiming
for 4,096 pairs before starting another document. It reads the existing
reverse index by id, so timestamps survive exactly. The new postings, old
posting deletions and resume mark commit together. Queries read both formats
in one snapshot. Every 32nd slice is available for normal discovery and
ingestion. The worker lease and subsequent searches resume at the last
commit. The diagnostic `--index-catchup` can advance a single conversion
batch. Check `catalog.fts_migration_pending` in `--index-status`. Free pages
are reused in place. The versioned directory binding makes older binaries
reject the mixed database and use the bounded fallback on a new search.

Run `python3 bench/search-postings.py` with SQLite FTS5 and dbstat to compare
5,000 synthetic messages, including a final backdated insert. Both layouts
must return the same newest document. SQLite 3.55.0 measured these sizes.

| Message bodies | Two v1 B-trees | FTS5 including order map |
| --- | ---: | ---: |
| Repeated sentences with a varying number | 36,466,688 B | 3,051,520 B |
| Varied suffixes | 96,391,168 B | 7,507,968 B |

These figures exclude message text, source metadata, cursors and journals.
They do not estimate the reduction in total storage on a real computer.

`retire` excludes a source atomically before cleanup. `purge` securely deletes at
most 32 documents per pass. The small hashed tombstone remains to reject delayed
ingestion of that exact run/conversation/archive identity. Forget/delete/removal
integration must retire in the operation or the next pass, and revalidate hits
before exposing them. This index is never a source of session/action authority.

Focused tests include a 30,000-message query-plan fixture, Unicode/cursor
contracts, cancellation-independent retirement, bounded purge, secure deletion,
coverage counters and physical file-cap/eviction behavior. Run with:

```sh
RUSTUP_TOOLCHAIN=1.100.1 CARGO_BUILD_JOBS=8 cargo test --manifest-path crates/content-search/Cargo.toml -- --nocapture
```

## Desktop filters and progress

The host checks `--scope` JSON on search requests. The `filter` field accepts
`chat`, `mine`, `reply`, `peer`, `tool`, `output`, `log`, `unknown` or `all`.
An optional `target` binds `name`, `run_id`, `conversation_id` and `archive_id`.
The host filters candidate hits before spending proof slots and checks the
same categories in fresh reads before retaining the newest hits. The native
DeepSeek adapter still owns its upstream bounded window. Scope changes
invalidate a continuation. Omitting scope preserves all-activity search.
The candidate, proof and reply budgets still apply. Categories are display
metadata and provide no sender authentication or permissions.

The help marker `content-search-progressive-v1` allows the desktop to split
an indexed first page into `--index-preview` and `--index-supplement`.
The preview returns verified matches without waiting for a worker. When
`supplement` is true the client requests the same bounded fresh scan with the
same query and scope. The client merges both channels with the normal overlap
checks. Both reads share one cancellation permit and the renderer replaces
only that computer's preview in the current generation. Older peers keep
the combined query. Neither phase starts a worker.

`hgs search --index-status` returns the last pass and current worker state.
A lock probe distinguishes a running pass from a stale report. The optional
remaining byte count covers at most 500 pending paths with known cursor
lengths. No request walks history files for an estimate. A combined search or
`hgs search --index-resume` requests another normal finite pass. Completion
does not establish that unavailable or evicted sources are searchable.
