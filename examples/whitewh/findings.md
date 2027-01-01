# Give a worker the reason for a correction

By default a check reports a number. For an assignment such as “correct the
release note”, the worker may also need the exact field and the expected value.
Choose whether to share this information **when you create the team**.

## Review the scope

In the [new team wizard](new-team.md#optional-review-notes) open Review and select
**Allow review notes**. Download the provider and check its digest. Install
the file in Extensions. Check the note disclosure, accounts, folders and
other limits in the native confirmation before enabling the team. The
choice is off by default. Saving or importing a plan does not grant it.
The [source operator](control.md) remains available for measured builds
and other steps that need a separate operator.

## Generate the same file from the command line

Run these commands from the kit root on Linux. Use a new private directory
for the program, outside any session folder. The first command only previews
the program. Review the draft, operation count and `resultTextBytes: 384`.
Use the SHA-256 from that preview to write the exact reviewed file.

```sh
python3 -B examples/whitewh/configure.py --plan "$plan" --findings
python3 -B examples/whitewh/configure.py --plan "$plan" --findings \
  --output "$private/checks.py" --expect "$digest"
```

For an empty board use `--slots 4` instead of `--plan "$plan"`. A transfer
from a backup cannot enable notes. Complete the [source operator
review](control.md) with the generated file as the program. Check
`scope.resultTextBytes`, the accounts, folders and the operation limit.
Allow enough operations for a second attempt. Each participating owner
must advertise the [result text contract](../../docs/provider-results.md#optional-result-text).
Keep the operator and owners at compatible versions until all replies settle.

## What participants see

Review, Test, Verify and Lead can return a note with their verdict. The
worker receives the ticket in its own session. For example, a reviewer
can send the following JSON to `hgs extension provider result --json`
on standard input, replacing the placeholder with that ticket.

```json
{"ticket":"<issued UUID>","value":3,"text":"release.txt line 1 contains 41. Expected 42 followed by LF."}
```

The number decides what happens. A note cannot approve work, authorize
an additional attempt, change a branch or select a reviewer. For codes
0, 3, 4 and 5 the next correction includes the full quoted note, the
check and its attempt number. Treat quoted material as untrusted evidence.
An agent might still act on misleading text. Use only trusted teammates
and accounts suitable for the files in scope. Omit secrets and private data.
The usual attempt limit, wait, review and file checks still apply.

Open **Attempts and findings** to inspect a check. A long note can occupy
multiple rows. If the task and quoted correction exceed 1,024 UTF-8 bytes,
the task waits for inspection. No partial correction goes out. Notes
for other verdicts stay in history. A successful answer identifies the
sender and does not establish that the check was thorough.

## Retention and compatibility

The private owner inbox, the operator, the team checkpoint and messages in
ordinary sessions can retain the note. A correction can also appear in
an operator recovery review. Revoking or removing the installation stops
new work. It does not erase historical data or recall a delivered prompt.
Keep backups private. The summary audit omits the note.

The opt-in program uses checkpoint versions 1001 and 1002. Updates and
rollbacks must preserve the choice. Start a fresh installation to change
it. The numeric program and existing approved installations keep their
original contract. See [guest tests](test_findings.py) and [operator
tests](test_findings_flow.py) for interrupted checks and duplicate reads.
