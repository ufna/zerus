# Foundry

Foundry keeps a running inventory across 30 dependent jobs. Each implementer
receives the last accepted count. A reviewer returns 1 for a match or 0 for
a mismatch. Job 20 deliberately adds an extra piece on the first attempt.
Only a negative review permits its correction, which gets a second review.
The lead supplies the initial count and checks the final sum.

Run the local contract tests from the repository root with
`python3 -B -m unittest discover -s examples/foundry -v`. The fake operator
needs no Zerus installation, accounts or network.

## Use the desktop companion

From a reviewed checkout, export a fresh directory with
`python3 -IB examples/foundry/export_kit.py "$HOME/foundry-kit"`.
Keep the directory intact. The exporter prints the SHA-256 of its
`SHA256SUMS` file for the native trust dialog.

1. Follow [Install a session provider](../../docs/provider-sdk.md#install-a-session-provider)
   using the exported `foundry.py`. Check the five sessions in order.
   The lead, worker A, worker B and the reviewer start with the batch.
   Worker C starts only after build verification. Use disposable sessions.
2. Open Foundry. Under **Companion tools** choose **Connect kit…** and select
   the exported `SHA256SUMS`. Verify the displayed tool digest. Only connect
   a kit you trust to run with your computer account permissions.
3. Use **Change addition** with `1 7`, then **Start batch**. **Check batch**
   reads the accepted job count, inventory and any recorded evidence digest.
   The desktop drives the sessions.
4. After job 15, independently verify a successful build for this batch.
   Choose **Record verified build** and select your evidence file, a nonempty
   regular file of up to 16 MiB. Check the batch, path and SHA-256 before
   confirming. This records your attestation and lets the batch resume.
   The tool hashes the file. You are responsible for checking the build.
5. If delivery is uncertain, use **Check batch**. For a pending verification,
   select **Recover confirmation**. Check the original evidence digest and
   attempt, then approve the outcome lookup. Foundry saves the digest and
   notification identity privately during confirmation. Recovery uses these
   records even if the evidence file has moved. If the lookup itself is
   interrupted, review **Recover confirmation** again. Each lookup checks
   the original request without resubmitting the build confirmation.

If the batch already recorded the evidence, recovery settles the original
request and the remaining jobs can proceed. If the worker confirms it never
recorded that input, the batch stays at job 15. Use **Record verified build**
for a fresh review. Foundry allows up to four attempts for the same proposal,
advancing only after a confirmed refusal. If the original record cannot be
verified, inspect the operator journal before continuing.

Renewing desktop access keeps the batch, its saved evidence and the
original four-attempt limit. Check **Approval expires** and review a
pending confirmation or lookup again. Use **Recover confirmation** for
an interrupted request even if you have since renewed access. Foundry uses
the default of 128 session acquisitions and sends for the entire installation,
including operations already spent. If you need a compatible kit, connect
and verify the new version on the same installed batch.

The Linux sandbox test uses a disposable installation and scripted agents.
Run it from the repository root with Bubblewrap installed.

```sh
ZERUS_LAB_BWRAP=1 python3 -B -m unittest -v -k foundry scripts.extensions.provider_lab.test_session_desktop
ZERUS_LAB_BWRAP=1 python3 -IB -m unittest discover -s examples/foundry -v
```

## Import a project into a private draft

Run the [migration test](../../tests/test_provider_migration.py) from the
repository root. It creates a disposable home and project with the installed
full CLI. The session port and build attestation are scripted. On Linux
with Bubblewrap, the opt-in below also runs the session operator's real
schema upgrade and rollback with synthetic owners. Omit
`ZERUS_LAB_BWRAP=1` to skip that test.

```sh
ZERUS_LAB_BWRAP=1 HGS_TEST_BIN="$HOME/.local/bin/hgs" python3 -B tests/test_provider_migration.py -v
```

[import_project.py](import_project.py) runs separately as a trusted offline
companion. It reads a quiet project with the operator's ordinary CLI access.
The worker receives no CLI access or additional grant. This trial copies
one batch and leaves the original Tasks project intact. Do not schedule
the same work in both products.

Use the exact project ID. Take the UUID and history revision of each row
from `hgs task list --project ID --stage todo --limit 30 --json`. Supply a
private JSON array of 30 records in the desired dependency order. A record
has the form `{"uuid":"…","history_revision":"…","add":7}`. Choose each
addition from 1 to 9. The mapping explicitly defines the arithmetic work.
Foundry keeps titles, full prompts, comments, source session targets and
other exported fields in its private SQLite `source_tasks` table. Each
job references its source UUID. Workers receive only Foundry's ordinary
calculation prompts. The source text and routing information remain
archival data and confer no authority.

In the isolated profile, run
`python3 -B examples/foundry/import_project.py --hgs "$full" --project "$id" --mapping "$mapping" --output "$new_directory"`.
Choose a new directory under a private parent. The companion stages
the checkpoint and its initialization marker together in that parent.
It publishes them with an exclusive rename on Linux or macOS and refuses
publication if that operation is unavailable. Even an empty directory
created during import remains untouched. Concurrent importers check
the winner against their own source documents and ordered mapping.
It checks the list again after reading each task by UUID. This detects
observed changes during export. There is no cross-product lock or ongoing
synchronization. A matching retry returns `unchanged` and keeps later
Foundry edits and results. A different source, mapping or existing batch
requires a separate destination.

The project must contain exactly 30 ordinary To do tasks with no damaged
records, team or review assignments, execution, cancellations or attachments.
Each history must fit one page of up to 80 entries including creation and
comments only. Each serialized task must fit 128 KiB and the mapping file
must fit 16 KiB. An incomplete or unsupported project fails before publication.
The draft needs an explicit **Start batch** command. The test edits the
draft under schema 2 and rolls back to schema 1 with an assignment pending.
It checks the original documents, the recovered assignment, the completed
batch and the unchanged source. This does not transfer active executions
or write results back into Tasks.

## Run with ordinary sessions

1. Follow the [session operator guide](../../docs/provider-sessions.md) to
   approve `foundry.py` with a fresh private store, schema 1 and a limit of
   69 effects. Use disposable slots in order. The first target hosts the lead
   and worker A. The second hosts worker B, the reviewer and replacement C.
2. On the [SDK page](../../docs/provider-sdk.md), use **Change addition**
   (`edit`) with `1 7` to change the first job from +1 to +7. Try another
   edit at the old revision with a new request ID to see `stale`. Refresh
   the page and choose **Start batch** (`begin`). The page and ordinary
   tabs share a cursor for ten jobs at a time.
3. Drive the operator's step and pump while the report says `active`.
   After 15 accepted jobs, `build` pauses all work and supplies a ticket.
   Worker B has finished its last assignment. The operator owns session
   retirement and build verification. After independently verifying a
   successful build, call `host.notify(request, ticket + " " + digest)` with
   a fresh 32-character lowercase hexadecimal request ID and the 64-character
   lowercase SHA-256 digest of the evidence. Foundry checks the ticket and
   records the operator's attestation. It has no access to the build itself.
4. Resume stepping. Foundry requires a fresh session for C before job 16.
   Expect `done`, total 171, one return and 69 effects (five starts and
   64 sends). Revoke the installation and retire remaining disposable
   sessions separately.

## Session group

Foundry's optional `groups(path, {})` reads confirmed starts from the ledger
without creating a database or advancing the batch. It returns no groups
until the lead starts. The **Foundry batch** group lists the lead as primary,
then the workers and reviewer. Worker C takes B's place only when C's start
is confirmed. The ledger keeps B's original receipt for recovery.

The [session operator](../../docs/provider-sessions.md) resolves these handles
to launch identities. Foundry and [Tide](../../scripts/extensions/provider_lab/tide.py)
both use the local group ID `main`. Tide lists its West and East probes as
peers with no primary. Each program chooses its own labels and member order.

## Edit a worker's plan

Once Foundry has a confirmed member, its group response includes
`"memberTabs": 1`. Open a member's group strip in Sessions. Foundry uses
the operator's confirmed `member` handle to show that session's assignments.
The lead sees the opening count and planned final check. The reviewer
sees jobs with their assigned workers. Each worker sees up to four of
their own jobs. This window follows the next assignment and keeps the last
four jobs at the end. Refresh after stepping the operator.

On operators with session events, **Last observed** shows the latest
event Foundry has read for that member. It records history and may lag
the session. After a gap, Foundry clears the old labels and shows which
members had an active request at the snapshot. New events replace those
labels. These updates leave edit offers intact. A result event or a turn
ending cannot advance a job. Foundry waits for the original receipt.

For a reproducible edit, pause the step loop while `seed` is pending.
Open **Worker A**, enter `8` for **Change job 3**, then submit. The row
changes from +3 to +8. Resume stepping. The worker calculates 33 + 8
and the reviewer checks 41. This raises the final count from 171 to 176.
To restore 171, pause again at `make-16-1` after replacement. Open
**Worker C** and enter `4` for **Change job 18** to replace +9 with +4.
Both edits keep the original 69 effects.

An action accepts one digit from 1 to 9. Foundry rechecks the revision,
tab selection, current roster, assignment and visible jobs in the same
transaction as the edit. It allows changes only during an active batch.
The current job is locked through review and correction. Previous jobs
and jobs with recorded requests or attempts are also locked. A selection
alone never grants a worker edit. A stale offer requires a fresh view.

## Recovery

While a delivered message awaits a result, **Pending** can show the
operator's latest session activity. The hint disappears on refresh once
the observation is over two minutes old. An idle or exited session leaves
the request pending until the operator supplies its outcome.

Foundry commits each request to SQLite before submission. For a pending
result, check the operator audit. A missing reserved receipt, refusal or
unexpected calculation stops the batch as `blocked` with a reason. No timeout
or idle session authorizes a resend. The store retains the latest 256 command
outcomes and the accepted build notification across schema 1 and 2.

The operator pauses further writes while recovering the sole unresolved
input. Foundry commits its outcome together with the change, so a missing
row for that specific input proves it did not commit. The callback cannot
settle arbitrary historical requests. Use the private operator audit for
history. Use the [qualification procedure](../../docs/extension-provider-qualification.md#native-session-operator)
to test the module with another program and a reversible schema change.
