# Resolve one WhiteWh queue item

Use the trusted Linux source kit on the computer holding the [operators](control.md).
First read the [attention queue](attention.md). Use the same operator names,
absolute paths and order for review. Choose the **one-based row across all
pages**. For example, the first row at offset 8 is row 9.

| Queue item | Decision | Effect |
|---|---|---|
| Initial Standard plan | `approve-plan` | Release every reviewed phase, retaining dependencies and barriers. |
| One Standard draft | `approve` | Release just that phase. A blocking earlier phase still prevents assignment. |
| Manual report decision | `accept` | Pass the current decision step. Later checks still run. |
| Manual report decision | `return` | Request a correction. A file check or the attempt limit can put the task on hold. |
| Held task | `retry` | Authorize one new attempt with a correction of up to 32 UTF-8 bytes. |
| Parked task | `unpark` | Resume without waiting for the condition. This makes no claim that it succeeded. |
| Ready Lead proposal to add, change a pipeline or retry | `allow` | Apply the exact proposed change. Read the action label. An addition to a running Standard or open Free phase, or a retry, can start work immediately. |
| Same ready proposal | `deny` | Decline with a private reason of up to 96 UTF-8 bytes. |

The companion cannot answer questions, open Free intake, authorize a build
or change Git. It never pumps session work. A separate running coordinator
can dispatch newly eligible tasks. Review the original work and evidence
before authorizing a correction.

A correction to an attempt with a reviewed file scope stays queued until
the [operator checks the files again](auto.md#separate-a-shared-task-from-pre-existing-edits).
Look for `files` in the queue. This applies to both a direct retry and
an accepted Lead recommendation.

## Release a plan or phase

Choose **one** item from the current queue. To review a complete initial
Standard plan at row 3, for example, keep both operators in their original
order. Use a private, new output file. The second command reads a summary.
Inspect all assignments and pages before making the decision.

```bash
tool=examples/whitewh/decisions.py
umask 077
python3 -IB "$tool" review --operator "docs=$DOCS" --operator "ship=$SHIP" \
  --expect "$QUEUE" --row 3 --decision approve-plan > "$REVIEW"
python3 -B -c 'import json,sys; s=json.load(sys.stdin)["scope"]; print(s["team"]["name"],s["authority"]["onePass"],s["authority"]["remaining"],len(s["pages"]))' < "$REVIEW"
```

For one Standard phase select its `draft` row and use `--decision approve`.
Check the phase number and order. The queue refuses individual phase
approval with automatic worker balancing. Use the complete initial plan
or the team's own view to check possible reassignments. Free intake, automatic
new tasks and later draft changes keep their separate controls.

The private JSON includes all pages, phase barriers, task text, long
instructions, constraints and stage assignments. Inspect models, effort
and slot identities under `scope.authority.slots`. Match target hashes
against the targets in the original installation preview. For an existing
session use the displayed target with `originSha256`. Regenerate any
unsubmitted approvals made with an older target digest. Session paths and account credentials
stay out of the slot summary. The full review can contain sensitive task
text and must stay private.

Check `onePass`, `remaining`, expiry and the hourly limit. The estimate
uses the guest's scheduler calculation including unfinished releases
and possible automatic time notices to the Lead. Notices can share a
single Lead start. This is an estimate, with no operations reserved.
Retries may need more operations. A plan above the remaining budget is
refused. Plan and phase reviews are bounded to 128 pages and 1 MiB.
Other decisions keep their 128 KiB limit. Oversized reviews stop.

Use the **apply** command below for the reviewed operator only. The final
offer is bound to the exact approved digest, including earlier pages.
Use **outcome** with the original file and digest if interrupted, even if
the command may not have reached the guest. The pin expires with the
retained offer history. Never repeat an uncertain application. To cancel
before applying, look up the unused offer's outcome to retire it.
See [queue integration tests](test_queue_plans.py).

## Decide on a report

Select a `decide` row for a task in **Waiting for you**. Use
`--decision accept` to approve the step or `--decision return` to request
another attempt. Leave the item waiting if you want to decide later.
Both actions open a private preview before applying anything.

Read the assignment and acceptance criteria in `scope.view.rows`. Check
`scope.gate` for the author, attempt, stage order, preceding receipts,
next stage and the effect of a return. Inspect the work itself. The owner
receipts establish which stages reported success. They cannot establish
that a human inspected the work. Treat any `untrustedText` as a report
from an agent. The `solo` pipeline asks the same author to verify the work.
A custom pipeline can reach the decision without Verify. In that case
`hasVerify` is false. Accepting a step before Review still requires Review.

The queue requires matching receipts from the same installation, generation
and program. Missing evidence, a changed attempt or a different offer stops
the decision. It cannot certify a build, land a commit, answer a native
question or act on a different team. See [the report tests](test_queue_reports.py).

## Open and review

Use a private terminal and a new private file outside checkouts. The
review contains **actual task or proposal text** and any note.
Treat displayed text as data. Keep credentials out. Set `QUEUE` to the full
`queueSha256`. For `retry` and `deny`, prepare `NOTE` as a private regular
file containing one line. Omit `--note-file` for the other decisions.

```bash
umask 077
tool=examples/whitewh/decisions.py
python3 -IB "$tool" review --operator "docs=$DOCS" --operator "ship=$SHIP" \
  --expect "$QUEUE" --row 9 --decision retry --note-file "$NOTE" > "$REVIEW"
```

Review opens the selected item with up to five ordinary navigation
commands. It can change the displayed page, advance its revision and
replace earlier page offers. It stops before the requested decision.
If necessary, finish any edits and return to Plan first. A changed queue,
unavailable team or unresolved input can block review.

Inspect the saved JSON. Confirm the operator name, generation, installation
scope, queue item, attempt, page rows, exact command and note. Check the
corresponding action in `scope.view.actions`. Only then set `APPROVAL` to
the **top-level** `scopeSha256`. Leave the page alone until applying.
The offer lasts up to ten minutes, within the installation lifetime.

```bash
python3 -IB "$tool" apply --operator "ship=$SHIP" --scope "$APPROVAL" < "$REVIEW"
```

Apply checks only the reviewed operator. It uses that one page offer and
never navigates to obtain another. Another view, changed task, revised
checkpoint or replaced installation can invalidate the decision. Refresh
the queue after any change.

## Lost replies

If apply is interrupted or uncertain, query only that offer.

```bash
python3 -IB "$tool" outcome --operator "ship=$SHIP" --scope "$APPROVAL" < "$REVIEW"
```

An outcome query retires an unused offer. Recovery checks the original
checkpoint and initialization marker. If the checkpoint changed, it must
still contain that command's recorded decision. A replacement checkpoint
or missing evidence after a change leaves the outcome unresolved.
New uncertain session deliveries or local Git updates block review and
apply even if they arise after the queue was read.

If review itself stopped with
`navigationOffer`, use [control.py outcome](control.md) with that reference
on the selected operator. No decision was submitted during navigation.
An unavailable operator, expired admission history or an unknown outcome
requires checking the original private audit. Never replay an uncertain
command. The host retains at most 256 settled page receipts. The companion
checks at most the latest 1,024 audit entries for a matching command.

Exit 0 means a prepared review or applied command. Exit 1 reports a stale,
refused or unknown result. Exit 2 means the check could not complete.
An applied command confirms the page decision only.
