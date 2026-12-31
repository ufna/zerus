# Resolve one WhiteWh queue item

Use the trusted Linux source kit on the computer holding the [operators](control.md).
First read the [attention queue](attention.md). Use the same operator names,
absolute paths and order for review. Choose the **one-based row across all
pages**. For example, the first row at offset 8 is row 9.

| Queue item | Decision | Effect |
|---|---|---|
| Held task | `retry` | Authorize one new attempt with a correction of up to 32 UTF-8 bytes. |
| Parked task | `unpark` | Resume without waiting for the condition. This makes no claim that it succeeded. |
| Ready Lead proposal to add, change a pipeline or retry | `allow` | Apply the exact proposed change. Read the action label. A Free addition or retry can start work immediately. |
| Same ready proposal | `deny` | Decline with a private reason of up to 96 UTF-8 bytes. |

The companion cannot answer questions, approve a phase, authorize a build
or change Git. It never pumps session work. A separate running coordinator
can dispatch newly eligible tasks. Review the original work and evidence
before authorizing a correction.

A correction to an attempt with a reviewed file scope stays queued until
the [operator checks the files again](auto.md#separate-a-shared-task-from-pre-existing-edits).
Look for `files` in the queue. This applies to both a direct retry and
an accepted Lead recommendation.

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
