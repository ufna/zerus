# Require a local Git update before acceptance

Choose this pipeline when a dependent task must wait until a particular
commit has reached a local branch. It runs **Work → Review → Test → Build
→ Lead → Land**. The first three checks have different purposes. Review
and Test are answers from independently assigned sessions. Build measures
the committed source with the operator's approved recipe. Lead decides
whether to proceed. Land needs a receipt for the exact local fast-forward.
The existing `release` pipeline still ends at Lead.

Use the [Linux source operator](control.md) from this kit. Keep one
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
   that exact commit, then pass `--merge-from "$FEATURE"` to both
   integration `plan` and `queue`. Preserve any unrelated work.
3. Run until Build. Keep the **original Build ticket** in a private file.
   Run [the full recipe](runner.md) with `--full`, without overlay files.
   A partial run, source archive or reused artifact cannot pass this gate.
4. Continue until `status=waiting` and `gate=land`. At this point the task
   is open. Check the exact branch, previous tip, candidate, recipe and
   receipt. Use the same Build ticket with the
   [local fast-forward queue](operator.md#queue-a-reviewed-local-fast-forward).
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
