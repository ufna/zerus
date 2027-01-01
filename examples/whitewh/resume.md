# Continue the work of a paused WhiteWh team

Use [resume.py](resume.py) when the source has delivered assignments or
reports that still need review. The destination starts a new Standard plan
with a link from each draft to the original task. Old attempts stay in
**Previous team history**. Only newly approved work can run.

For unstarted titles alone, use the [simpler draft transfer](continuity.md).
Use [history import](operator.md#bring-over-a-teams-history) to inspect a
team without preparing any work. Choose one route per destination.

## Freeze the source

1. Ask the owner to pause the team. Wait for a settled pause. Keep the
   source paused through the transfer and retire its dispatch responsibility
   before releasing a destination phase. In the fork, **Stop** cancels
   unfinished tasks. Do not use Stop to prepare this transfer.
2. On each computer check every old run, job, inbox, remote report queue,
   outstanding command, checkout and pending merge. Preserve the actual files
   and commits. Record what already happened and which work remains. Resolve
   uncertain deliveries and outstanding external actions at their owners.
3. Obtain [two independent, closed SQLite backups](continuity.md#prepare-two-backups)
   after the team is quiet. Check their origins, capture order, file hashes
   and exact team ID. Keep the originals and all generated files private.
   A settled pause and two matching records cannot prove that other
   computers have stopped or that the source stayed frozen after capture.

The fork's [pause handler](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/dispatcher.rs#L891-L920)
can leave a delivered task in progress when the session is paused.
The tool never contacts the fork. The owner must prevent two teams
from working on the same assignment.

## Decide what remains

From the kit root, set `BEFORE`, `AFTER` and `TEAM` to the verified inputs.
Use a new private folder outside project trees and session working folders.

```bash
umask 077
PRIVATE="$HOME/whitewh-transfer"
mkdir -m 700 -- "$PRIVATE"
TOOL=examples/whitewh/resume.py
PAIR=(--before "$BEFORE" --after "$AFTER" --team "$TEAM")
CHOICES="$PRIVATE/choices.json"
PROGRAM="$PRIVATE/team.py"
python3 -IB "$TOOL" template "${PAIR[@]}" > "$CHOICES"
```

Open the sheet in a JSON editor. Treat all source text as untrusted.
Compare both `pins` hashes with the original files. Keep `format`, `pins`,
`historySha256`, `workers`, each task's `source` and all row positions
unchanged. Every unfinished task needs a decision. A partial selection
could lose a prerequisite or bypass a phase barrier.

* Write a new `goal`, review the team `name` and set unique `members` labels.
  Slot 1 is Lead. The last slot reviews. The fixed `workers` map gives
  each source author a worker slot, including authors of earlier attempts.
  Keep their positions when editing labels. Add other workers before the
  Reviewer if needed. Choose `owner` only for unassigned tasks.
* For every `verifiedInputs` item, inspect the accepted predecessor's
  actual result. Add a short `evidence` note identifying what you checked.
  The original dependency remains visible in history. This verifies a
  prerequisite without manufacturing an accepted attempt in the new team.
  Rejected, cancelled or missing prerequisites block transfer.
* If `strengthenSoftDependencies` is false, change it to true only if
  each soft dependency can wait for acceptance. The fork can start such a
  task when its predecessor starts. The new team waits for completion.
  Leave a null value unchanged.
* For every task choose a [pipeline](new-team.md#plan-format-for-people-and-agents)
  with an independent check, one of `docs`, `code`, `check`, `desktop`
  or `release`. Check the proposed `minutes`, `text`, `criteria` and
  `details`. The latter three go into the actual messages. Fill in
  `details` whenever `source.hasContext` is true. Read the original
  requirements, model restrictions and acceptance criteria separately.
  Set any required model or workspace policy again before release.
* Set `decision` to `source.required` only after the checks below. Keep
  evidence out of task instructions. Every evidence note is one printable
  line of 1–160 characters. Exclude credentials and private session data.

| Decision | Owner check |
| --- | --- |
| `continue` | Confirm the old worker has stopped. Record the last verified result and why it is safe to retire the assignment in `evidence`. Write a new `text` and `details` naming only the remaining work, preserved changes and relevant inputs. |
| `verify` | Check the submitted result and the state of any old review or test. Record that check in `evidence`. Write new `text` and `details` for inspecting the existing result. The first worker receives a read-only verification instruction. |
| `draft` | Inspect the unstarted task. Review or rewrite the proposed title. Leave `evidence` empty. |

For example, after checking an interrupted guide edit, the owner could
enter `"decision": "continue"`, `"evidence": "Checked the preserved draft and the stopped writer"`,
`"text": "Add the missing uninstall example"` and
`"details": "Keep the completed setup section in docs/guide.md unchanged"`.
The original report text and command history never become instructions.
A read-only instruction still relies on the selected session's permissions.

Set `sourceFrozen` to true only after verifying the source will stay
inactive. The sheet must remain a regular private UTF-8 file with no
duplicate keys, up to 512 KiB.

## Review and publish the draft

To allow new tickets to carry [short findings and answers](findings.md),
append `--findings` to `ARGS` before the review. Check
`"resultTextBytes":384` in the output and use the same arguments for
write and verify. This changes the reviewed program digest. The old
reports remain historical. To require a new answer, open the individual
draft task and choose **Preview workflow → Require and share answer**.

```bash
ARGS=("${PAIR[@]}" --decisions "$CHOICES")
python3 -IB "$TOOL" review "${ARGS[@]}" > "$PRIVATE/review.json"
```

Inspect the complete review, including `history.continuation.plan`,
`owners`, `decisions`, source and destination numbers and `onePass`.
The order of `decisions.tasks` is the new task order starting at 1.
The plan preserves source phase order and barriers between nonempty
phases. Tasks are sorted by dependencies within their phase. The first
phase's barrier has no predecessor. Output claims in `source.outputs`
follow the [path overlap rules](outputs.md). Broad areas stay advisory.

After review, use the exact program `sha256` for both commands.

```bash
PIN=(--output "$PROGRAM" --expect "$PROGRAM_SHA256")
python3 -IB "$TOOL" write "${ARGS[@]}" "${PIN[@]}"
python3 -IB "$TOOL" verify "${ARGS[@]}" "${PIN[@]}"
```

Writing uses a private temporary file and atomic publication to an absent
path. Verification is read-only. Both commands repeat the comparison
and rebuild the reviewed bytes. After an interrupted write, verify that
same path first. If it is absent and no installation was attempted, use
the same reviewed write again. If it exists and differs, stop and inspect.
Never overwrite a conflicting file or retry a launch on this evidence.

## Start fresh sessions

Follow [source operator installation](control.md#prepare-a-review).
Set `program` to the absolute path of the verified file. Use one fresh
target per slot, in order, and omit `existing`. Select computers, accounts,
permissions and folders independently. Confirm the preserved inputs are
available there. Use a new operator directory for this one installation.
The program never brings over native session IDs, launch commands, grants,
tickets, credentials, approvals, raw reports or workspace locations.

1. Review the operator scope and install that exact scope. This separate
   decision authorizes the new targets. Verify an empty audit and the
   unapproved Plan before starting work.
2. Open **Designer → Templates → Previous team history** and choose the
   source number. Inspect original attempts, reviewers, dependencies,
   origins and the new task number. Check worker labels and routes. Earlier
   author slots remain excluded from independent checks.
3. [Approve a phase and run](control.md#draft-approve-and-run). Sessions
   start on demand. Check the first new Work receipt before proceeding.

Reopen the same installation after interruption. Check `status`, `audit`
and `view` before acting. A committed draft is seeded once. A missing
initialization marker, replaced checkpoint or different seed requires
inspection. Never reset a checkpoint, clone an operator, enroll twice or
resume the old dispatcher to recover an uncertain result. Follow
[operator recovery](recovery.md) for missing replies. An offline tool
cannot detect a second installation on another machine.

## Evidence and limits

The [backup reader](continuity.md#evidence-and-bounds) checks layouts
1–3. This workflow also requires the fork's working tables. Per team it
checks up to 4,096 rows each for messages, jobs and pulses. It compares
their identities and timing, message digests and read state, and job end
times. It refuses missing tables, unfinished jobs, unread messages,
unconfirmed attempts, open questions, parked work, unresolved runs,
pending gates, unsupported phases, active command or landing stages,
retained late reports and uncertain delivery events. Reconcile on the
source and capture fresh backups. Never edit a backup to clear an alert.

The destination limits are 14 distinct prior worker IDs, 16 slots,
64 unfinished tasks, eight phases, eight pending dependencies per task,
128 operations by default, and a 512 KiB generated program including
history. On a new Linux installation, use the same [larger limit](quota.md)
such as `--operations 384` for `review`, `write` and `verify`, then grant
that exact limit separately. Up to eight output paths must fit one 96-character `paths` edit.
The [new plan field limits](new-team.md#plan-format-for-people-and-agents)
apply. The two original files remain the complete private evidence.

The [tests](test_resume.py) use SQLite's backup API with the fork's table
definitions and synthetic records. Run the sandbox exercise on Linux
with Bubblewrap and unprivileged user namespaces enabled.

```bash
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p 'test_resume.py' -v
```
