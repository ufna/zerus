# Choose a session operation limit

Count one operation for each new session or attachment, then one per
message to a member. A **Code** task sends Work, Review, Test and Lead.
For 64 tasks using four distinct slots, one clean pass needs **260**
operations. A correction after a failed Review adds two sends. A
correction after a failed Lead check adds four. Allow for retries,
consultations and new tasks before approving the limit.

The stock program allows **128** starts and sends combined. For a new
installation, the desktop and the Linux [source operator](control.md)
both support a larger limit of up to **1,024**. A plan contains no
permissions. Editing it, restarting the team or renewing desktop access
keeps the approved limit and everything already spent.

## In the desktop

Open [New team](new-team.md) and choose **Review**. Check the one-pass
estimate. For the 64-task example, setting **Starts and sends** to 384
leaves 124 operations for corrections and new work. You can also choose
a [team key](new-team.md#keep-several-teams-in-the-desktop). If the
limit is too low, you can still download the JSON to edit later. Each
new review starts at 128. Check the limit before downloading the program.

Choose **Add provider** and check the package, SHA-256, operation limit
and slots before enabling the team. The limit covers the entire installation.
Review the draft before starting work. See the [CLI steps](#generate-a-program)
to prepare the same program in a terminal.

A limit above 128 adds a decimal string such as `"operationLimit":"384"`
to the program header. Use a compatible desktop. The default 128 keeps
the previous program bytes. Older programs with a larger `SOURCE_LIMIT`
and no header field still work with their original source operator grant.
The desktop uses 128 when the field is absent. Generate a new program to
request more for a new desktop installation.

## In the Linux launcher

Open the [team plan](launcher.md) and check the one-pass estimate.
**Starts and sends** starts at 32. For the example above, choosing 384
leaves 124 operations after a clean pass. A choice above 128 generates a
private program with that exact limit. Review its final SHA-256, all the
slots, expiry and total before choosing **Allow and install**. An
existing program selected from disk must already match the larger limit.
Review the draft and approve the work separately after enrollment.

## Generate a program

Use the same trusted kit for generation and installation. Set `PLAN` to the
JSON file and `PROGRAM` to a new file in a private folder outside any
checkout. Review the first command's plan, estimate, limit and digest.
Set `SHA` to its `sha256` before running the second command.

```bash
tool=examples/whitewh/configure.py
python3 -IB "$tool" --plan "$PLAN" --operations 384
python3 -IB "$tool" --plan "$PLAN" --operations 384 --expect "$SHA" --output "$PROGRAM"
```

For an empty team use `--slots 4` in place of `--plan "$PLAN"`.
For a named desktop plan, include `--desktop-key docs` on both commands.
The preview shows `onePass.limit` for plans and `operationLimit` for a
larger program. A change to the limit requires a fresh review and SHA-256.
For a [fork continuation](resume.md) use the same `--operations` value
during review, writing and verification.

## With a private source configuration

In the [operator](control.md) or [checkout batch](checkouts.md)
configuration set `program` to the generated file and `limit` to 384.
Use the default package ID. The operator requires a separate owner grant.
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
