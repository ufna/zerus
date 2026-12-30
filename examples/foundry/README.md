# Foundry

Foundry keeps a running inventory across 30 dependent jobs. Each implementer
receives the last accepted count. A reviewer returns 1 for a match or 0 for
a mismatch. Job 20 deliberately adds an extra piece on the first attempt.
Only a negative review permits its correction, which gets a second review.
The lead supplies the initial count and checks the final sum.

Run the local contract tests from the repository root with
`python3 -B -m unittest discover -s examples/foundry -v`. The fake operator
needs no Zerus installation, accounts or network.

## Run with ordinary sessions

1. Follow the [session operator guide](../../docs/provider-sessions.md) to
   approve `foundry.py` with a fresh private store, schema 1 and a limit of
   69 effects. Use disposable slots in order. The first target hosts the lead
   and worker A. The second hosts worker B, the reviewer and replacement C.
2. On the [SDK page](../../docs/provider-sdk.md), use **Change addition**
   (`edit`) with `1 7` to change the first job from +1 to +7. Try another
   edit at the old revision with a new request ID to see `stale`. Refresh
   the page and choose **Start batch** (`begin`). The page and tab share a
   cursor for ten jobs at a time.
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

## Recovery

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
