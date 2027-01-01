# Build an open Free phase

Use the [Linux source operator](control.md) with a reviewed
[build recipe](runner.md). A desktop-only installation cannot supply
this measurement. The owner selects the source snapshot and the suites
to measure. A phase build never merges branches, runs a Land stage or
pushes changes. Check that the selected source contains the accepted work.

## Request a build

1. Select the open Free phase. Finish at least one ordinary task in it.
   Wait for released work and pending requests across the team to finish.
2. Choose **Workflow → Tests and builds**. Check the phase, the last pass,
   how many tasks have been accepted since then and the proposed task
   number. A new build uses one of 64 task slots. It costs a send to the
   Lead and, if necessary, one session start. Leave room in the operator
   grant as well as the team's [operation limit](quota.md).
3. Choose **Request phase build** to keep intake open. Choose **Request
   phase build and close intake on success** to close after this attempt
   passes. The [command IDs](control.md#draft-approve-and-run) are
   `workflow`, `builds`, then `phase-build` or `build-close`. Each needs
   its own fresh offer. None takes a value.
   If the Lead has no context, use **Request phase build with a Lead
   check** (`phase-check`) or its close-on-success variant (`check-close`)
   on the first page instead. Supply a single read-only criterion in
   `--value` of up to 96 UTF-8 bytes. For example, use
   `--value "whether sum.c multiplies 6 by 7 and prints the result"`.
   Only include text that the Lead may see. The operator sends the
   criterion for this attempt only. It never forwards the previous task
   descriptions or answers automatically.
4. Run the operator. The Lead receives a read-only readiness question.
   Its instructions prohibit edits, Git operations and builds. They do
   not change session permissions. A positive reply opens **Build**.
   Check **Waiting for you** and save the exact task and attempt's
   [private ticket](control.md#build-handoff).
5. [Approve the measurement](runner.md#choose-inputs-and-approve). Use
   `--full` for all suites, or `--base "$BASE_ID" --fresh` for affected
   suites. Check `requiresFreshBuild`, `fresh`, the source, suite selection
   and recipe digest on the plan. A source archive or a reused verdict
   cannot pass. Resume the operator after the runner reports an applied
   pass. The phase build uses its own fixed route and leaves the default
   pipeline and automatic intake policy unchanged.

## During the build

**Keep intake open after this build** (`keep-open`) withdraws the close
decision without cancelling the measurement. A pause, a new task, an
operator error recorded by the team or a failed attempt also withdraws
it. Resuming assignments does not restore the decision. **Phases →
Close intake** remains a separate immediate action.

A failed readiness check or measurement holds the build. Inspect its
history, correct the problem, then choose **Retry phase build** on
**Tests and builds**. This creates a fresh attempt of the same task.
Choose closing again if desired. If the Lead lacked context, provide a
specific criterion on the retry. When later tasks are still waiting,
only a retry through the original task number is offered. A dependent
task can then proceed after the pass. There are at most ten attempts.

If a command reply is lost, check its
[original offer](control.md#lost-replies-and-private-audit). For a lost
runner result, [check the original ticket](runner.md#recover-after-interruption).
An unknown outcome grants no retry. Keep the installation unchanged
through delivery.

The first request raises the checkpoint to 1401 or 1402, or 1501 or
1502 with review notes. An explicit criterion requires 1601 or 1602,
or 1701 or 1702 with review notes. Earlier programs reject these checkpoints.
The [isolated exercise](test_free_build.py) includes a real Linux build
when run with `ZERUS_TEST_BWRAP=1`.
