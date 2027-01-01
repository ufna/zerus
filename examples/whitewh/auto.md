# Let a team work through a build

Use the [private Linux operator](control.md) with a reviewed team,
sessions and folders. You can leave a queue running from one terminal.

* For a Free stream use `control.py watch`. You can still add urgent
  work and inspect progress. This stops for a build or a person.
* For **one upcoming build** use [auto.py](auto.py) instead. You decide
  once what the team may build during a particular attempt. It can run
  assignments, measure that build and continue the queue after a pass.
  A subsequent build or Git decision returns control to you.

Both modes use the installation's existing authority. They may drive **all**
approved tasks in the team. The extra build decision covers only the named
attempt. Run one coordinator and keep the verified kit unchanged. Closing
the terminal can interrupt an operation. Neither command installs a
background service or changes the desktop registry.

For a team installed in Zerus, [review a build series](console.md#approve-a-build-series)
on the team's page. This uses the desktop scheduler and checks that
Work has finished on each attempt. The source policy below targets a
fixed committed snapshot. If work will change that snapshot, wait for
the changes and review the new commit before measuring it.

## Approve several exact builds in advance

For several Build gates on the **same committed source**, a standing
policy can authorize up to 16 task attempts at once. Each task must be
released and on its named attempt. Use one `--pair TASK:ATTEMPT` per
task. A retry needs its own review. The only mode is a fresh full build
with every suite in the [reviewed local recipe](runner.md). Choose a
deadline within the installation grant.

A watch for one reviewed task and attempt can return at its Build even
when an independent phase still has a worker outstanding. Keep the
reviewed checkout separate from those workers. After reservation the
operator waits up to 100 seconds per journal lock for a concurrent
session call. Losing that wait never restarts a build. Inspect its
original ticket and use the [hold action](README.md#choose-the-build-gate-before-approval)
if the measurement was lost.

```bash
tool=examples/whitewh/auto.py
deadline=$(date -d '+10 minutes' +%s)
builds=(--operator "$OPERATOR" --repo "$REPO" --head "$HEAD_ID"
        --recipe "$RECIPE" --full --until "$deadline" --pair 1:1 --pair 2:1)
python3 -IB "$tool" policy-plan "${builds[@]}"
```

Check the installation, task titles, attempt numbers, stage lists,
repository and full commit ID. Verify the recipe and each command
yourself. The plan includes the recipe, toolchain and source digests.
Keep this output private. To enable the reviewed policy, set
`REVIEWED_SHA256` to its `scopeSha256`. Use the same arguments.

```bash
policy=(--operator "$OPERATOR" --scope "$REVIEWED_SHA256")
python3 -IB "$tool" policy-enable "${builds[@]}" --scope "$REVIEWED_SHA256"
python3 -IB "$tool" policy-status "${policy[@]}"
```

At a Build stop your existing coordinator can invoke the same command
for every approved attempt without another review.

```bash
python3 -IB "$tool" policy-run "${policy[@]}"
```

Each invocation handles only the current gate. It returns `waiting`
when there is no gate. It never schedules a session or sends an agent a
message. Use the existing coordinator to continue after an applied pass.
A different gate or attempt, pause, changed assignment, changed source
or recipe, quarantined suite, or expired grant stops measurement.
Pipelines containing Land or Command and tasks with a shared edit
baseline are ineligible. Working files, affected builds, external assets
and remote workers are outside this approval.

To disable the policy and check the private record, run

```bash
python3 -IB "$tool" policy-revoke "${policy[@]}"
python3 -IB "$tool" policy-status "${policy[@]}"
```

The operator serializes revocation with admission. Admission records a
single use in its private database after the input checks and before
the runner starts a project command. Revocation prevents new admissions.
An admitted build can finish. Each pair remains spent across restarts
and later policies. After a lost reply check **policy-status**.
`reserved` means admission completed without a matching runner entry.
`unconfirmed` or `unknown` requires inspection of the original evidence.
Never repeat an uncertain build. A fresh attempt needs a new review.

## Set a boundary for the build

Use a team with an approved phase, a pipeline containing Build and a
[recipe](runner.md) that you wrote or reviewed outside the checkout.
Choose an absolute operator path, checkout, full HEAD commit ID, recipe
path, task number, attempt and a deadline within the installation grant.
Check every command, tool and test map yourself. Keep the output of the
planning command private. It contains paths and task text.

The following example allows tests of changes to **answer.h**. The worker
may edit it after you review the rule. Other files, including uncommitted
work belonging to another task, come from the pinned commit. Only use
this with trusted inputs. The build can execute code in the selected
files and the approved checkout in the [runner sandbox](runner.md).
Review pre-existing edits in the allowed files. The tool cannot tell
which person wrote an edit. If another task can write the same file,
use a separate working copy.

```bash
tool=examples/whitewh/auto.py
deadline=$(date -d '+10 minutes' +%s)
args=(--operator "$OPERATOR" --repo "$REPO" --head "$HEAD_ID"
      --recipe "$RECIPE" --task 1 --attempt 1 --until "$deadline"
      --base "$HEAD_ID" --path answer.h
      --build-file "$PRIVATE_FOLDER/build-1-1")
python3 -IB "$tool" plan "${args[@]}"
```

* Use a repeated `--path` for several files or a directory with a trailing
  slash. The [selection rules](selection.md) reject an empty overlay or
  ambiguous inputs. Every eligible tracked path needs a test mapping.
  A [quarantined suite](runner.md#diagnose-flaky-tests-and-release-quarantine)
  covering any eligible path stops the plan before dispatch.
  To measure committed changes alone, use `--base "$BASE_ID"` with no
  working paths and an earlier commit.
* Replace `--base` and all paths with `--full` for a fresh full run of
  the exact committed source. A pipeline requiring Land needs this mode.
  If a worker will commit a new revision, wait for that revision before
  preparing its build. No decision follows a moving branch.
* Optionally add `--pool "$POOL" --slots 2 --wait 60` to the array before
  review to [share local capacity](runner.md) with other operators.
  No grant or installation lease is held during the wait.

For `--path` builds you can explicitly allow the operator to retain and
reuse a [pinned artifact](runner.md#cache-a-shared-working-copy). Check
`scope.cacheWorkingFiles` and `scope.buildCacheSeconds` before approval.
You approve this policy before the worker edits the files. The operator
checks the exact snapshot and artifact lifetime when the build is due.
Every selected suite runs again. Check `build.buildReused` in the result.
Leave the option out for an uncached working-file build.

Check the installation and generation, task, pipeline, exact recipe
digest, eligible paths, build capacity and deadline. To proceed, set
`REVIEWED_SHA256` to the approved `scopeSha256`. Keep the same array.

```bash
python3 -IB "$tool" watch "${args[@]}" --scope "$REVIEWED_SHA256"
```

## Separate a shared task from pre-existing edits

For example, someone else may have an unfinished change in `main.c`.
The assignment covers only `answer.h`. Use a release task with a Build
gate. Set `--base` to the reviewed HEAD for an overlay-only build. Before
planning or watching, add these arguments to the same array.

```bash
args+=(--path answer.h --prior main.c)
```

Use explicit tracked files for both sets, up to 16 total. Use ASCII
letters, digits, underscores, dots or hyphens in path components. Each
component starts with a letter, digit or underscore. Only those names go
into the task messages. Each complete message must fit 256 UTF-8 bytes.
Do not include secret names. Check the baseline in the proposal before
approving. Every recipient of this attempt must have the same local
checkout and directory identity. Other assignments can use other computers.

* The output files must initially match HEAD. Every prior file must
  already differ from it. The operator checks both before the Work
  submission and rechecks the prior files before later submissions and
  build admission. The measured tree uses the committed copies of those
  prior files. Its only working changes come from the output list.
* Keep one coordinator. This check is a comparison at specific instants,
  not a lock on the editor or proof of authorship. The agents still have
  their ordinary file permissions. An unrelated change outside both lists
  is outside the check.
* This attempt keeps its reviewed assignment. A return holds it for
  inspection. An authorized correction waits for a new file review.
  Preserve prior work and review the current checkout. Prepare a clean
  set of outputs and repeat the plan with the new attempt number and
  `--prior` before dispatch. The old approval cannot start the correction.
* To recover a lost context reply, repeat the identical
  `watch` command with the original approval while valid. The operator
  asks about the recorded input before considering new work. Changing the
  plan, files or deadline can stop the run. Inspect any reserved requests
  before a manual decision. A plain `control.py watch` omits the file
  comparisons. It must not be used to continue unattended work under
  the old decision.

## Read the result and recover

Read `session.stop` even on exit code zero. `done` means the workflow
completed. `gate` means an operator decision remains. An open Free
queue continues waiting for work. A held task, draft, pause, signal,
expiry or deadline can also stop the watch. `measured` indicates whether
this invocation reached a build result. Check `build.status` for
`applied` and `build.verdict` for `pass`. A failed build stops this
watch after recording the verdict. The normal workflow may request a
correction. A new attempt needs a new build decision.

The operator rechecks the proposal after the worker finishes and before
admission, including after any resource wait. The deadline limits new
work. Already admitted session calls and tests can finish later.
A changed plan, changed HEAD, a missing tool, a different gate or a
different recipe cannot silently widen the decision. A measured pass
identifies the snapshot the runner tested. Subsequent edits need another
check.

After interruption, inspect [control status and audit](control.md) and
the [recorded build](runner.md) first. Use a new `--build-file` in the
operator's private parent directory. Before reservation, the tool
saves the original ticket there with owner-only permissions. Keep it
private even if the team has moved on. Use it with `runner.py status`
or `runner.py recover` after a lost reply. The file alone does not mean
that a build started. The runner records the original
ticket before starting project code. No second measurement is allowed
under that ticket. An unanswered request is never permission to retry
an effect. If a pass was applied and the watch stopped, continue with
`control.py watch`. A [local Git update](publication.md) always has its
own review and cannot be performed by this command.
