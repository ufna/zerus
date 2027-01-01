# Choose a session operation limit

Count one operation for each new session or attachment, then one per
message to a member. A **Code** task sends Work, Review, Test and Lead.
For 64 tasks using four distinct slots, one clean pass needs **260**
operations. A correction after a failed Review adds two sends. A
correction after a failed Lead check adds four. Allow for retries,
consultations and new tasks before approving the limit.

The desktop and the stock program have a ceiling of **128**. The Linux
[source operator](control.md) can use a larger ceiling for a **new**
installation. Choose a number from 129 through 1,024 explicitly. The
plan JSON has no permission fields. A preview, an edited plan and a
restart cannot change an approved grant.

## In the Linux launcher

Open the [team plan](launcher.md) and check the one-pass estimate.
**Starts and sends** starts at 32. For the example above, choosing 384
leaves 124 operations after a clean pass. A choice above 128 generates a
private program with that exact limit. Review its final SHA-256, all the
slots, expiry and total before choosing **Allow and install**. An
existing program selected from disk must already match the larger limit.
Review the draft and approve the work separately after enrollment.

## With a private configuration

Use the same trusted kit for generation and control. Set `PLAN` to the
JSON file and `PROGRAM` to a new file in a private folder outside any
checkout. Review the first command's plan, estimate, limit and digest.
Set `SHA` to its `sha256` before running the second command.

```bash
tool=examples/whitewh/configure.py
python3 -IB "$tool" --plan "$PLAN" --operations 384
python3 -IB "$tool" --plan "$PLAN" --operations 384 --expect "$SHA" --output "$PROGRAM"
```

For an empty team use `--slots 4` in place of `--plan "$PLAN"`.
For a [fork continuation](resume.md) use the same `--operations` value
during review, writing and verification.

In the [operator](control.md) or [checkout batch](checkouts.md)
configuration set `program` to the generated file and `limit` to 384.
Check the approval against the reviewed program and submit it only if
the targets, expiry and restrictions are correct. A smaller grant of
1–128 works with the stock ceiling. A larger grant must match the
program exactly. The grant covers the whole installation. An optional
`per_hour` further limits each owner. Expiry stays within 24 hours.

## Running and recovery

Keep the original checkpoint, program and approval together. Each
`control.py run` still takes up to 128 **cycles**. Repeat it on the same
operator or use `watch`. Inspect the current page and the paged audit
when the team waits. An exhausted or expired grant stops new actions.
Reopening the team never replenishes it. Review unfinished work and
any uncertain deliveries before considering a separate installation.
