# Check a committed script

Use **Command** to advance, return or hold a task according to the exit
code of a specific, reviewed script. The check runs in the local tool on Linux or macOS. It cannot update a branch. [Land](publication.md) is a separate
release pipeline with its own approval.

In **Designer → Pipeline catalog → Design a pipeline**, choose **Add gate**
and **Command exit code**. Add the surrounding member stages in execution
order. A custom pipeline has room for one gate. Save it, assign the pipeline
to the task and [attach the kit](console.md#use-tools-with-an-installed-team)
before approving the phase in Zerus. Choose **Run Command** in Companion
tools or use the installed `command` action with the policy below. The
private source operator has its own approval path.

## Prepare a check

When the team reaches **Waiting for you**, take the task number and attempt
from the current gate. The source operator's `run` and `watch` report
`gate=command`, `build_task` and `build_attempt`. The plan selects a stage. Only the
operator supplies the check. Review the exact Git tree and its script
before approving. For example, a committed `check.py` could report a
specific format violation with exit 8.

```python
from pathlib import Path
import sys

text = Path("README.md").read_text(encoding="utf-8")
print("checked")
sys.exit(0 if text.endswith("\n") else 8)
```

In a private directory outside the installation and repository, save
the following policy as a regular file readable only by you. Replace
`DIGEST` with the lowercase SHA-256 of the eight bytes from
`printf 'checked\n'`. The policy can only select a committed Python script
under the root of the snapshot. No shell is involved.

```json
{
  "version": 1,
  "argv": ["/usr/bin/python3", "-ISB", "check.py"],
  "seconds": 10,
  "memoryMiB": 128,
  "stdoutSha256": "DIGEST",
  "exits": {"0": "accepted", "8": "returned"}
}
```

Set `POLICY` to the canonical absolute path. Use the reviewed kit on Linux
and a private terminal. Keep the plan and all returned IDs private.

```bash
umask 077
tool=examples/whitewh/command_stage.py
check=(--operator "$OPERATOR" --repo "$REPO" --head "$HEAD_ID" --policy "$POLICY")
python3 -IB "$tool" plan "${check[@]}" --task 1 --attempt 1
```

Verify the installation, task, attempt, current full HEAD ID, script,
policy digest, toolchain and exit map. Use the returned `scope.ticket`
as `TICKET` and `scopeSha256` as `APPROVAL`. Never derive the approval
from a later plan. A pinned Work commit must match. Otherwise the operator
is responsible for choosing the correct commit.

```bash
python3 -IB "$tool" run "${check[@]}" --ticket "$TICKET" --scope "$APPROVAL"
python3 -IB "$tool" status --operator "$OPERATOR" --ticket "$TICKET"
```

The [offline runner](runner.md) uses a read-only snapshot of that commit.
Local edits, untracked files and Git metadata are excluded. The process
gets 1–300 seconds within the remaining operator deadline and 64–2048 MiB
of address space. The policy may map up to 16 ordinary exit codes in
0–125. The exact nonempty stdout must match and stderr must be empty.
An unmapped code, timeout or output mismatch holds the task. An accepted
check advances one stage. A return follows the existing attempt limit.
A fresh attempt has a different ticket and needs its own review.

## Interrupted checks

Read `status` first. An applied receipt includes the decision, exit or
timeout, output digests and evidence digest. A measured result has been
saved but has no operator notification yet. If it is still current, use
the following command to deliver just that decision. An unknown notification
is queried by its original ID.

```bash
python3 -IB "$tool" recover --operator "$OPERATOR" --ticket "$TICKET"
```

Recovery never starts a script. An unconfirmed reservation without a
measurement cannot be run again. In **Waiting for you** use **Hold and
discard this result** to close the attempt without credit. A script already
admitted may finish offline. Its late verdict cannot advance the closed
attempt. Inspect the history before deciding whether to create another
attempt. Settle or close Command before any change of installation or
program. A schema migration refuses an open Command. A same-schema change
can strand the previous generation's decision and needs the hold action.
Keep the original kit with the installation. Older programs cannot read
the new Command checkpoint.
