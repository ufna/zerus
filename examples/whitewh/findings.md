# Give a worker the reason for a correction

By default a check reports a number. For an assignment such as “correct the
release note”, the worker may also need the exact field and the expected value.
Choose whether to share this information **when you create the team**.

## Review the scope

In the [new team wizard](new-team.md#optional-review-notes) open Review.
The wizard and Linux launcher start with **Allow review notes** selected.
Clear it to keep numeric results only. Download the provider and check its digest. Install
the file in Extensions. Check the note disclosure, accounts, folders and
other limits in the native confirmation before enabling the team. The
stock provider and CLI default to numeric results. Saving or importing a plan does not grant access.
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

## Check a short answer

Use this for research or a numerical question with no shared document.
In an installation with **Allow review notes**, open a draft `docs` or
`check` task. Choose **Preview workflow → Require and share answer**.
The selection edits the draft. Simulated passes and failures stay local.
To undo it before release, choose **Stop sharing answers**.

Work must now return code 1 with a one-line answer in the ticket's
`text` field, up to 384 UTF-8 bytes. For example, a worker counting
letters can return `"value":1,"text":"four"` with its ticket. A pass
without an answer holds the task. The checker receives the exact quoted
answer from that successful attempt as untrusted evidence. A correction
must produce its own answer. A missing receipt or an oversized review
stops dispatch. Inspect **Attempts and findings** before retrying.
Never put private information in these answers. Both sessions and the
team journal can retain copies. This option raises the checkpoint to
1301 or 1302 even if subsequently cleared.

## Ask the owner

If work depends on a decision only you can make, let the member pause to
ask. This requires **Allow review notes** and a separate choice for each
step. Leave one extra send in the approved budget. Neither setting lets
an agent answer a native trust, sign-in or tool prompt.

1. In **Plan**, choose members and dependencies first. Use **Task settings**
   then **Choose members and roles** if the assignment shortcut is hidden.
   Open the draft and select **Allow one question during Work**. You can
   remove the option before dispatch. For an already released task, you
   can also use **Let the member wait once** and type `owner` while the
   first Work or Review step is queued. A standby worker, a shared-folder
   baseline or an existing wait can make this choice unavailable.
2. The member can proceed normally or return code 6 and a one-line question
   of up to 384 UTF-8 bytes with the original ticket. For example, submit
   this object to `hgs extension provider result --json` on standard input.

   ```json
   {"ticket":"<issued UUID>","value":6,"text":"Which sample should I use?"}
   ```

3. **Needs attention** identifies the task by number. Open **Read question**
   on the task to check the assignment, attempt, step, member and full text.
   Treat member text as untrusted. Never give credentials or expand the
   member's permissions in your reply. Answer in one line of up to 96
   characters, or decline and leave the attempt on hold for inspection.
   If the message would exceed 1,024 UTF-8 bytes, shorten the answer.
4. An answer queues one continuation in the same session and attempt.
   Paused assignments wait for you to resume. A missing question or
   changed session cannot authorize a different recipient. Other tasks
   may use the slot while you decide. The scheduler leaves the answer
   out of subsequent steps and retries. The same agent can still see
   earlier messages in its own session.

The [owner queue](attention.md) shows a question without its text.
You cannot use a generic resume command to release that wait.
See the [question tests](test_questions.py) and [operator flows](test_questions_flow.py)
for interruption before dispatch, late receipts and changed assignments.

## Retention and compatibility

The private owner inbox, the operator, the team checkpoint and messages in
ordinary sessions can retain notes and questions. Answers also remain in
the private send record and session history. A correction can also appear in
an operator recovery review. Revoking or removing the installation stops
new work. It does not erase historical data or recall a delivered prompt.
Keep backups private. The summary audit omits the note.

The opt-in program uses checkpoint versions 1001 and 1002. Allowing a
question raises the checkpoint to 1101 or 1102, even if you later remove
the option. Older readers cannot safely resume that checkpoint. Updates and
rollbacks must preserve the choice. Start a fresh installation to change
it. The numeric program and existing approved installations keep their
original contract. See [guest tests](test_findings.py) and [operator
tests](test_findings_flow.py) for interrupted checks and duplicate reads.
