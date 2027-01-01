# Require a local Git update before acceptance

Choose this pipeline when a dependent task must wait until a particular
commit has reached a local branch. It runs **Work → Review → Test → Build
→ Lead → Land**. The first three checks have different purposes. Review
and Test are answers from independently assigned sessions. Build measures
the committed source with the operator's approved recipe. Lead decides
whether to proceed. Land needs a receipt for the exact local fast-forward.
The existing `release` pipeline still ends at Lead.

For an installed team, [attach the kit](console.md#use-tools-with-an-installed-team)
before approving the phase. Choose **Run Build** and **Update local
branch** in Companion tools or use the kit's `build` and `land` commands.
The low-level examples below use the [private operator](control.md). Keep one
installation and one version for the whole attempt. Finish every queued
update and deliver its receipt before changing the installation. Keep
the primary checkout and all agent folders separate from operator data.
The desktop registry is private to Zerus.

1. In **Designer → Pipeline catalog**, choose **Add release with local
   Git update**. Supply a free name such as `publish`. Choose that pipeline
   on the draft task, inspect assignments and approve the phase. The catalog
   needs one free entry. Adding this preset updates the saved format of
   this team to 201 or 202. Earlier programs cannot run that checkpoint.
2. Arrange access to the candidate for the assigned sessions. Check the
   work and commit it on a separate branch. The ordinary candidate is a
   direct single-parent child of the target. If both branches advanced,
   [prepare a combined candidate](candidate.md) first. Review and build
   that exact commit. For an installed team enter the original
   [feature commit in the update form](console.md#update-a-local-branch-after-a-merge).
   For the source operator pass `--merge-from "$FEATURE"` to both
   integration `plan` and `queue`. Preserve any unrelated work.
3. Run until Build. Keep the **original Build ticket** in a private file.
   Run [the full recipe](runner.md) with `--full`, without overlay files.
   A partial run, source archive or reused artifact cannot pass this gate.
4. Continue until `status=waiting` and `gate=land`. At this point the task
   is open. Check the exact branch, previous tip, candidate, recipe and
   receipt. Use the same Build ticket with the
   [local fast-forward queue](operator.md#queue-a-reviewed-local-fast-forward).
   You can [require a measured exit code](#require-a-measured-exit-code)
   before the candidate can enter that queue.
   During the update, keep other processes from changing Git checkouts.
   Only a direct branch that is checked out nowhere can be the destination.
5. After `advance` returns `confirmed`, deliver the recorded outcome.

```sh
tool=examples/whitewh/integration.py
python3 -IB "$tool" deliver --operator "$OPERATOR" --ticket "$TICKET"
```

An `applied` response for `confirmed` releases dependent work. Continue
the operator loop to dispatch it. This proves an update at that moment.
Subsequent Git operations may move the branch. Nothing pushes to a remote.

## Require a measured exit code

For an additional project-specific decision at Land, approve one committed
Python script and its exit map. The tool runs it once on the exact read-only
Build snapshot under [Bubblewrap](runner.md#isolation) or the
[macOS sandbox](worker.md#macos-recipes).
It sees no working edits, Git metadata, operator database, build artifact,
asset pack or network. A passing decision still needs the ordinary local
Git transaction and delivery. The optional check applies only to pipelines
with a Land gate.

Review the script in the measured commit. Save a private file `POLICY`
outside the operator and every checkout in a mode-0700 directory. Use
mode 0600 for the file. This example expects the script to print
`checked` followed by a newline after reaching a decision. A script
failure before that point cannot supply the expected output.

```json
{
  "version": 1,
  "argv": ["/usr/bin/python3", "-ISB", "checks/ready.py"],
  "seconds": 5,
  "memoryMiB": 128,
  "stdoutSha256": "77c2ca150b61c7330da139378ffd3940d093f1bd74a1294689345d27e15b5124",
  "exits": {"0": "accepted", "10": "returned", "20": "held"}
}
```

Use the exact interpreter and flags above, a relative tracked `.py`
path and up to 13 literal arguments. The limits are 1–300 seconds and
64–2048 MiB. Pin a nonempty stdout digest. Map 1–16 distinct decimal
exit codes from 0 to 125. An omitted code, including zero, holds the
candidate. A signal, crash report, timeout, output overflow, wrong
stdout or any stderr also holds it. The operator records the command digest and
structured diagnostics without storing raw output or arguments.

Use the original Build ticket and the same policy for all three commands.
Add `--merge-from "$FEATURE"` to `plan` and `queue` for a combined candidate.

```bash
tool=examples/whitewh/integration.py
job=(--operator "$OPERATOR" --repo "$REPO" --ticket "$TICKET" --land-check "$POLICY")
python3 -IB "$tool" plan "${job[@]}" --branch refs/heads/integration
# Review the destination, previous tip, candidate, Build evidence,
# script, policy digest, output pin, limits and exit map before queueing.
python3 -IB "$tool" queue "${job[@]}" --branch refs/heads/integration --scope "$REVIEWED_SHA256"
```

| Check decision | Queue status | Next step |
|---|---|---|
| `accepted` | `queued` | Run `python3 -IB "$tool" advance "${job[@]}"`, then deliver only a confirmed update. |
| `returned` | `cancelled` | Deliver the recorded cancellation to request correction. |
| `held` | `held` | Inspect the measurement. Cancel with the reviewed scope before returning for a fresh attempt. |
| `unknown` | `checking` | Wait for the original call. If interrupted, inspect the ticket and cancel before requesting a fresh attempt. |

A `checking` reservation can never start the script again. Cancelling it
prevents the original result from entering the queue. A lost **Git**
outcome has status `unknown`, which cannot be cancelled. Keep the approved
file and kit unchanged through `advance`. Omitting `--land-check` on all
three commands keeps the standard publication flow.

## Return for correction

If the base changed before queueing, use `decline` with the original
Build ticket. If the record is already queued, use `cancel` with the
approved scope digest. Both routes permanently prevent publication of
that attempt by this queue. Use `deliver` after either one. An `applied`
response for `cancelled` requests a new attempt or holds the task at its
attempt limit. A new candidate needs a new review, build and ticket.

## Recover after interruption

Read `status` for the Build ticket. A queued update can still be cancelled.
A confirmed or cancelled decision can be delivered again with the same
ticket. Delivery checks the original input receipt and never invokes Git.
An **unknown Git result** stays unresolved, including when a later read
finds the proposed commit at the destination. It blocks both automatic
acceptance and return. Preserve the journal and investigate. Do not retry
the update or issue a substitute ticket.

The operator is trusted to report the actual queue decision. An agent's
numeric answer identifies the responding session. It cannot establish
which files that agent inspected. The Git transaction checks the measured
commit and previous tip. It cannot prevent another process switching
checkouts outside the operator.
