# WhiteWh Teams

Install [whitewh.py](whitewh.py) to plan work, assign ordinary Zerus
sessions and review results. This independent implementation follows the
[WhiteWh Teams guide](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md).
Each installation has its own team, catalog, task graph and SQLite journal.
You can leave the bundled Agent Teams preview off. The plugin never reads
or writes the built-in Tasks or Teams stores.

## Start a team

1. [Choose a template](new-team.md) or open a Lead's JSON. Review the
   tasks, choose the [operation limit](quota.md) and decide whether to
   include short review notes. Save the program.
2. [Install the team](#choose-a-project-and-sessions) in Zerus on Linux or
   macOS. Check the accounts, folders and limits. Open the plan.
3. For measured builds, command checks or a local branch update, open
   **Companion tools** on the active team. [Connect the matching kit and
   attach tools](console.md#use-tools-with-an-installed-team) before
   approving that phase. The desktop continues to schedule the team.
4. Approve the first phase and follow **Needs attention** for decisions.

Already running a source team through the [Linux launcher](launcher.md)?
Keep that team and use its [connected console](console.md#connect) in
Zerus. Installing another copy creates an independent team.

To compare the port, read the [scenarios](compatibility.md) and the
[qualification guide](../../docs/whitewh-qualification.md). This port
keeps scheduling in the extension and puts Git and build execution in
separately reviewed tools. It has no CodeLore sync, automatic account
switching or native workflow canvas. [Session Workflow](workflow.md)
provides a separate offline graph editor and a session provider in the kit.

<details>
<summary>Reference by task</summary>

| What you need | Start here |
| --- | --- |
| Share accepted results with one dependent task | [Predecessors](predecessors.md) |
| Release reviewed drafts automatically | [Standard mode](standard-auto.md) |
| Set the total number of starts and sends for a new team | [Operation limits](quota.md) |
| Approve 2–4 Builds on one commit | [Run a build series](console.md#approve-a-build-series) |
| Review and recover installed checks | [Installed tools](console.md#use-tools-with-an-installed-team) |
| Set up a local team and operate it graphically on Linux | [Open the desktop launcher](launcher.md) |
| Draw a branching workflow, preview it and run it in one or more sessions | [Session Workflow](workflow.md) |
| Create a draft from a template or a Lead's JSON proposal | [New team](new-team.md) |
| Keep multiple teams with separate approvals in the app | [Named desktop installations](new-team.md#keep-several-teams-in-the-desktop) |
| Ask a single Lead for a plan and return it for revision | [Planning rounds on Linux](planner.md) |
| Import a team plan in a fresh desktop installation | [Open a JSON plan in Zerus](new-team.md#open-a-json-plan-in-zerus) |
| Operate from this kit via JSON with no desktop registry access | [Start a private operator](control.md) |
| Show that operator's team in Zerus and authorize a reviewed build or local branch update | [Connect its desktop console](console.md) |
| Decide a pipeline stage by a committed script's exit code | [Review a Command stage](command-stage.md) |
| Pass a reviewer's exact finding to the worker on a correction | [Choose whether to share notes](findings.md) |
| Have a reviewer check an answer without a shared file | [Require and share the answer](findings.md#check-a-short-answer) |
| Delegate ordering within a phase | [Let the Lead choose among ready tasks](roster.md#delegate-the-next-choice) |
| Approve specific submissions across phases | [Standard auto-accept](standard-auto.md) |
| See usage and attention on a phone | [Export an offline report](usage.md) |
| Let a member ask for a decision and continue the same attempt | [Answer a member's question](findings.md#ask-the-owner) |
| Keep a queue running or measure one upcoming task automatically | [Watch the team](auto.md) |
| Select changed files automatically in a shared working folder | [Limit the overlay](selection.md) |
| Let a member lead a group and report to the parent | [Delegate to a sub-team](subteams.md) |
| Hold several shared files until work is accepted | [Declare outputs](outputs.md) |
| Let the Lead request a correction after the attempt limit | [Choose a retry policy](escalation.md) |
| Approve a plan, decide on a report or resolve a held task | [Review a decision](decisions.md) |
| More or fewer people, named roles, task priority or lead decisions | [Configure the roster](roster.md) |
| A worker received an assignment but can no longer reply | [Inspect the original and choose a successor](recovery.md) |
| Require a model or reasoning level for one task or check | [Match the draft to approved slots](models.md) in the source kit |
| Previous attempts and stage results | [Import a private backup](operator.md#bring-over-a-teams-history) |
| Start a fresh draft from pending work | [Compare two quiet backups](continuity.md) |
| Continue partially completed work | [Reconcile each attempt on a frozen team](resume.md) |
| Exchange a file between two working folders | [Send a reviewed copy over SSH](sync.md) |
| Integrate a feature after the target branch moved | [Prepare and measure the combined commit](candidate.md) |
| Supply large local resources to the build | [Review a private asset pack](assets.md) |
| Urgent intake from a health monitor | [Delegate one action](operator.md#give-a-monitor-one-urgent-action) |
| Worktrees, branches and a local release queue | [Prepare working folders](operator.md#separate-work-areas) |
| Give one worker several independent branches | [Approve per-task switching](branches.md) |
| Have every check inspect the same commit | [Pin a Git range for review](branches.md#pin-the-commit-for-review) |
| Alert the Lead once when a member reaches a time budget | [Choose manual or automatic notification](budget.md) |
| Run a real build and selected or full suites | [Choose suites in the installed team](console.md#run-affected-suites-on-linux) or [review a source recipe](runner.md) |
| Prepare a working folder for each member | [Review a batch of linked checkouts](checkouts.md) |
| Measure a full build on a Linux or macOS worker | [Choose an available worker](link.md#select-an-available-worker) or [hand off an approved snapshot](offload.md) |
| Check a build computer without running the project | [Review missing tools](tools.md) |
| Share C or C++ objects across linked worktrees | [Reuse unchanged units](runner.md#reuse-c-objects-across-commits) |
| Reproduce all five guide examples | [Run the scenario tests](guide.md) |
| Require a successful local Git update before accepting the task | [Add a Land stage](publication.md) |

</details>

The [optional offline Designer](designer.md) shows a whole plan across
pages and phases. You can edit draft tasks and review the exact changes
before applying them through the source operator. The [archive companion](#check-a-source-archive-with-the-operator)
verifies a selected commit for a release step. For work in a shared
checkout, [prepare a snapshot](workspace.md) with only the intended
changes over HEAD. These tools stay outside the installed file.

## Choose a project and sessions

1. Review the Python file. In **Settings → Extensions → My extensions →
   Local providers**, choose **Add provider…** and select that file alone.
   Check the default ID `whitewh.teams` or the reviewed
   [named ID](new-team.md#keep-several-teams-in-the-desktop) and the digest
   against the reviewed bytes.
   Use [the desktop installation guide](../../docs/provider-sdk.md#install-a-session-provider)
   for runtime requirements on Linux and macOS.
2. Choose **Choose agents and computers**. Set up the four default slots
   below or the 3–16 slots in your generated installation.
   Use Codex or Claude for a new or existing session. You can also select
   an [existing Kimi Code session](../../docs/provider-sessions.md#use-an-existing-session)
   when its original conversation is available. For a new session, choose an
   account and the project folder. To request a particular model, select
   an account on the chosen computer and choose a model from its list.
   If the model offers several reasoning levels, select **Effort** or
   keep the default. Check the ID and level in the native approval dialog.
   **Account defaults**
   leaves this choice to that account. The same account can serve two
   slots with different models. New sessions share a folder per
   computer by default. To give two authors independent checkouts, prepare
   the worktrees first. Choose **Separate folder** for each author and
   select those existing directories. Leave the lead and reviewer on the
   shared folder. Give them the branch or commit to inspect in the task
   instructions. Uncommitted changes stay in the author's worktree.
   On Linux the [batch tool](checkouts.md) can also prepare this layout.
   To continue a conversation, select **Use
   an existing session** and choose the running session by name. Verify
   the exact account, folder and session identity in the native dialog.
3. Choose **Review and enable…**. Accept only if the program should be able
   to issue instructions in those sessions. Existing conversations keep
   their earlier context and permissions. A folder selects a working
   directory. Agents can still access other files. Start with a disposable
   project and make sure all readers see the same outputs. Zerus does
   not synchronize files between the chosen computers.
4. Choose **Open**. Adjust the team name, goal and slot labels in
   **Designer**. Labels affect display only. Approval fixes the actual
   agents and computers. Keep Zerus running and answer native prompts
   directly in each agent's session.

| Slot | Default role | Used for |
| --- | --- | --- |
| 1 | Lead | Optional workflow suggestion and final decisions |
| 2 | Worker A | Odd task numbers and tests of Worker B's work |
| 3 | Worker B | Even task numbers and tests of the other workers' work |
| 4 | Reviewer | Independent review |

Approval covers all selected slots. The plugin acquires each session on first
use. An existing session must still match the approved identity. A failed
attachment never launches a substitute. The Sessions group appears as the
first results arrive. Open a member's group tab to see their assignments,
edit links on a visible draft they own, or add a step for that session.
A generic tab has no member controls.

## Run a first phase

Use **Add task** three times in a fresh installation. These prompts are
for a disposable folder.

1. `Write a two-line introduction in intro.txt`
2. `Write a short example in example.txt`
3. `[1,2] Combine intro.txt and example.txt into guide.txt`

Open task 3 by number. Choose **Set acceptance** and enter
`Intro before example`. **Edit dependencies** shows saved links and a
preview. Pick earlier tasks by button, then save. **Task settings** lets
you set an estimate, name an output lock and override stage slots.
**Preview workflow** lets you simulate passes, failures and blocks without
sending a message or changing the task.

If **Before approval** names a **Build**, **Command** or **Land** stage,
[attach the matching kit](console.md#use-tools-with-an-installed-team)
to this installation. For a manual build decision, open the
draft and use **Change pipeline → desktop**. This applies to custom
pipelines and Free intake too. Check a [pending result](console.md#recover-a-tool-result)
in its original installation.

Return to the plan and choose **Approve and run phase 1**. Workers A and B
can work concurrently. Each report waits for the reviewer before the
third task can start. Open **Workflow** for the board, dependency waves,
planned critical path, elapsed stage times, tests and build checks. Open a
task for its attempts and evidence. Review the files independently.
Numeric results establish the sender's verdict and cannot prove quality.

* **Phases** lets you add another draft, rename it and select a phase.
  A barrier waits for all earlier phases. Switch to parallel execution to
  allow tasks with satisfied dependencies to start sooner. Dependencies
  can name up to eight earlier tasks from this phase or a previous one.
  You can also [approve an initial multi-phase plan together](new-team.md#review-a-complete-plan).
* While a Standard phase still has unfinished work, choose **Workflow →
  Team operations → Lead inbox** to [propose one addition](roster.md).
  Check its priority and assignment before approval. **Lead timers**
  sets the wait warning and [reminders for deferred questions](attention.md).
* If two workers have interchangeable access, a balanced phase can offer a
  [Work and Test exchange](roster.md#choose-when-work-can-move) in a
  `code` task's **Preview workflow**. Review and Lead keep their slots.
* Open **Workflow → Board** to inspect the whole dependency map on a
  [compatible desktop](../../docs/provider-sdk.md). Select a draft task
  and choose its prerequisites. Saving replaces just those links. Clearing
  all the checks removes them. Released tasks remain locked. Older apps
  keep the per-task dependency form.
* For an urgent assignment during another phase, see
  [separate urgent phases](operator.md#start-a-separate-urgent-phase).
  To keep other edits out of a measured build, see
  [shared task baselines](auto.md#separate-a-shared-task-from-pre-existing-edits).
* **Assign work** changes an unsent job or a held job to another approved
  slot. Independent review, test and lead decisions must use a different
  slot from the author. Use **Task settings** to override them in that
  order, for example `4 0 1`. Zero chooses the default. Equal output names
  serialize assignments through acceptance. [Path lists](outputs.md)
  can also name several files or modules. These are scheduling labels
  with no filesystem enforcement.
* **Pause assignments** stops new handouts. Outstanding requests can finish.
  When a task is held, check its history and the actual files. Fix the
  assignment if needed. **Authorize a new attempt** asks for a short
  correction and restarts the task from Work. It is unavailable while
  delivery is uncertain. **Disable** ends the installation's access.
  Check for **Access ended** and handle any running agents separately.

## Read the team report

When all phases are released, all tasks are accepted and intake is closed,
open **Team report** in Plan. The report lists five tasks per page across
phases. Each entry shows the final attempt and the actual member slots.
**No checks** means the worker alone decided the outcome. **Self-check**
uses that same member. **Decision** records your acceptance. **Manual
build** uses the evidence you supplied. **Build**, **Command** and **Land** show
results recorded by the operator.

The report uses the private team journal. It does not ask an agent to
summarize the work or independently verify the files, branch or build.
For **Incomplete history**, open the task history and inspect original
receipts. Adding a phase returns the team to planning. Once it finishes,
open a fresh report to include the new work.

## Let a member work on something else

Open a released task before Work or before the Review immediately after
Work. Pause assignments first if the team is already running. Choose
**Wait before dispatch** to delay that step or **Let the member wait
once** to give the assigned member a choice. Enter one condition.

| Input | When the step can run |
| --- | --- |
| `after 120` | Two minutes after the wait starts. Choose 1 to 604800 seconds. |
| `task 3` | Task 3 is accepted. Choose an earlier unfinished task in the same or an earlier released phase. This option requires an empty output label on the waiting task. |
| `external Desktop update` | A [separately approved observer](conditions.md) confirms the installed version or a specific GitHub run. The label helps identify the wait. |
| `owner` | A member can [ask one question](findings.md#ask-the-owner) with **Let the member wait once** on a team with review notes enabled. You can also allow this before releasing a draft. |

With the second option the member may answer **6** on that one request.
Zerus then frees the slot for other tasks. On resumption the same member
receives a new message in the same attempt, once. The original task,
acceptance criteria and correction stay in the message. Answering 6 on
any other request holds the task for inspection. Allow one extra send in
the budget. The complete instruction must fit the program's limit of 256
or 1,024 UTF-8 bytes. Attempts with a reviewed shared-folder baseline cannot wait.

Timers and task checks run in the scheduler. Keep the desktop or
[source operator](control.md) running. **Resume now without waiting**
withdraws a wait. It does not accept a task or bypass its checks. A failed
external condition puts the task on hold. After work has started, the
task retains its output label through acceptance. Pausing the team still
prevents dispatch. The first wait or member option upgrades the team's
checkpoint to at least 401 or 402. Using sub-teams, path lists or
delegated corrections raises it to 501 or 502, standby to 601 or 602,
automatic budget notices to 701 or 702, Git review evidence to
801 or 802 and task model restrictions to 901 or 902. Earlier programs cannot
read a newer checkpoint. Keep the matching kit for operation and recovery.

To see decisions across several private source installations, use the
[owner queue](attention.md).

## Keep a phase open

Start from the **Support queue** template in [New team](new-team.md) or
set the last draft phase to Free in a running team. A [background operator](stream-service.md)
can keep the queue running after you close the terminal. Use
[Tests and builds](free-build.md) to request a fresh measurement on an idle
queue. Choose whether a pass should close intake.

In **Phases** select the last draft and choose **Use Free mode**. Go back
to the plan and choose **Approve and open**. You can start with an empty
queue. **Add and approve** shows the worker and default pipeline. Each
submission authorizes one new job. It can start immediately, subject to
dependencies, pause and the remaining budget. Try `Write an outline`,
then `[1] Edit the outline` in a new team. Each job keeps its own
attempts and checks.

You can also [delegate admission of new drafts](operator.md#auto-accept-new-drafts-in-free-mode).
This setting starts off. It leaves existing drafts alone and ends when
the approval policy changes. A separate [monitor key](operator.md#give-a-monitor-one-urgent-action)
can request a fixed bundle of up to five urgent tasks.

An idle open phase continues to accept work. **Phases → Close intake**
stops additions and lets the remaining jobs finish. Close intake before
adding another phase or downgrading the provider. Older versions can
drain approved tasks but do not recognize open intake. The normal limits
on tasks and operations still apply. The mode grants no external system
permission to submit jobs.

### Let an available worker take a new job

Use **Phases → Allow either worker** on a draft only if slots 2 and 3
have interchangeable access to the files and accounts involved. By default
each worker keeps its assigned tasks. When enabled, the scheduler first
tries direct assignments. If one worker has a delivered job awaiting a
result, an already connected idle peer can take an untouched automatic
assignment before its first send. History identifies the original worker
and the replacement. The operator still checks the session before sending.

Manual assignments, previously attempted jobs, templates, member steps
and tasks with explicit routing keep their worker. Moving a job cannot
change who performs a later check. For instance, the standard `code`
pipeline assigns a test to the opposite worker, so those jobs stay put.

## Choose or design a workflow

**Designer → Pipeline catalog** selects the default for new tasks. To build
a custom pipeline, choose **Design a pipeline**, add stages in order, and
save a new name. Each stage can appear once, with at most one gate and five
stages after Work. To change one draft task, use **Change pipeline** on its
card. **Designer → Send goal to Lead for a suggestion** is a separate
opt-in. It sends the goal to slot 1 even before phase approval. The lead
can suggest `code`, `docs` or `check`. Apply or dismiss the suggestion.
Applying changes the default for future tasks.

| Name | Stages after Work |
| --- | --- |
| `docs` | Review |
| `code` | Review → Test → Lead |
| `check` | Lead |
| `none` | Accept on the worker's pass |
| `solo` | Verify in the same session → Decide in the UI |
| `desktop` | Review → Manual build evidence → Lead |
| `release` | Review → Trusted operator build evidence → Lead |

For a release that requires a confirmed branch update, add the
[local Git pipeline](publication.md) under a free name in the catalog.
It requires a full committed build. The [installed tools](console.md#use-tools-with-an-installed-team)
resolve the ticket from the same team's journal through final delivery.

For **branches, loops or collections** use [Session Workflow](workflow.md).
For a **linear workflow inside a team**, start an empty phase, open **Designer →
Session Workflow**, choose a slot, and add steps. Each depends on the
previous task in the phase by default. Edit links and preview as usual.
After approval the same session works and self-checks each step. Open
**Workflow → Waiting for you** to accept or return it. For another run,
save a self-contained phase in **Plan templates** and apply that template.
This creates a fresh draft with remapped dependency numbers and no results.

Work returns 1 for a pass, 0 for failure and 2 for a block. Checks can
also return 3 for missing work, 4 for failing tests and 5 for a scope
violation. A failed check starts a new attempt with the finding until the
automatic limit is reached. The default is two attempts. Work failures,
blocks, invalid results and exhausted checks need attention. Up to ten
total attempts are allowed with explicit manual intervention. The operator
adds the result ticket and submission instructions to each message.

## Choose the build gate before approval

To keep independent work moving, set the later phase to **Run in parallel**
before approval. For example, another member can write documentation while
a release waits for Build. A task waiting for Build, Command, a manual
build verdict or a decision keeps its own ticket. Its phase, dependents
and overlapping outputs wait. Other assignments must have confirmed
delivery before a check can start beside them. Only one check or decision
can be open at a time. Urgent phases do not opt in to this overlap.
Land, a phase-wide Free build and work with a pinned file baseline still
require the conflicting assignments to drain.

Use separate working folders for parallel writers. Keep the checkout you
measure or inspect quiet, including its HEAD. Output declarations help
schedule tasks, but a member can still edit an undeclared file or move a
shared branch. If the source changes, inspect the result before continuing.
To close an interrupted Build without credit, use **Waiting for you →
Hold task and discard build result** and type `hold`. A later attempt
needs a fresh ticket. Resolve an unknown notification first.

For a manual build decision, choose `desktop`. Run and
inspect the build separately. In **Workflow → Waiting for you** record the
pass or failure and a lowercase SHA-256 digest of the evidence. The decision
is marked `owner`. A `decide` stage asks for a verdict without a digest.

For a measured `release` in the desktop, follow the
[installed tool guide](console.md#use-tools-with-an-installed-team).
A `build` stage has no manual bypass.

If you implement a [separate trusted operator](../../docs/provider-sessions.md#display-and-trusted-input),
check for `gate="build"` even while `status="active"`. Check `build_task` and
`build_attempt`, and independently verify the build for that exact
candidate and ticket. Keep the evidence, including the candidate identity,
outside the provider. Persist a fresh 32-character lowercase hexadecimal
request and the exact payload before notifying the operator.

```python
payload = f"{report['ticket']} {verdict} {evidence_sha256}"
outcome = host.notify(request, payload)
```

Use `pass` or `fail` and a 64-character lowercase hexadecimal SHA-256
digest. On a lost response repeat the same operator request and payload
to look up the outcome. Another attempt receives a different ticket.
The guest stores the verdict and digest. It has no shell, build runner,
snapshotter or independent access to the evidence. See the
[isolated build fixture](../provider-build/README.md) for a verifier.

## Check a source archive with the operator

[source_archive.py](source_archive.py) is a trusted Linux companion for a
`release` task whose acceptance criterion is a verified source archive.
Run it from this source checkout with Python 3.9+, Git at `/usr/bin/git`
and working Bubblewrap. Install only `whitewh.py` in Zerus. The companion
uses the source operator's private directory, the matching reviewed
provider bytes and the existing [provider-build helpers](../provider-build/).
It never invokes the agent CLI, starts a session or calls the scheduler.

1. Select the local repository and full commit ID independently. Compare the
   task, attempt and ticket from the operator report with **Workflow →
   Waiting for you**. The chosen repository must be at that commit.
   The companion inspects committed files only. Uncommitted edits and
   untracked files stay out of the result. Check that the selected commit
   contains the work you intend to verify.
2. Set `OPERATOR` to the canonical private source-operator directory,
   `REPO` to the local repository root, `HEAD_ID` to the full reviewed
   commit ID and `TICKET` to that build ticket. Keep the output private.

   ```sh
   python3 -IB examples/whitewh/source_archive.py plan \
     --operator "$OPERATOR" --repo "$REPO" --head "$HEAD_ID" --ticket "$TICKET"
   ```

3. Check the proposal's project, installation, current generation, program,
   task, attempt, repository, commit, tree and file count. Set `SCOPE` to
   the `scopeSha256` of that exact proposal. Run the check once.

   ```sh
   python3 -IB examples/whitewh/source_archive.py run \
     --operator "$OPERATOR" --repo "$REPO" --head "$HEAD_ID" \
     --ticket "$TICKET" --scope "$SCOPE"
   ```

   The command materializes Git blobs in a private temporary checkout
   without running project hooks, filters, scripts or build commands. It
   writes a tar archive, compares the complete artifact digest with the
   bytes produced by the writer, and checks every member's path, mode,
   size and contents. It rechecks the selected source and gate before
   submitting a pass via `Host.notify`. The plugin stores the digest of
   the complete receipt, including `artifactSha256`. Resume the normal
   operator loop after an applied result. The lead can then decide.

4. Read the recorded result after interruption or restart. This needs
   neither the source repository nor a live installation.

   ```sh
   python3 -IB examples/whitewh/source_archive.py status \
     --operator "$OPERATOR" --ticket "$TICKET"
   ```

   For `unknown`, use the same operator and ticket for an outcome lookup.

   ```sh
   python3 -IB examples/whitewh/source_archive.py recover \
     --operator "$OPERATOR" --ticket "$TICKET"
   ```

| Result | Meaning |
| --- | --- |
| `applied` | WhiteWh accepted the evidence for that gate. |
| `stale` or `refused` | The operator recorded a terminal decision. Inspect the active gate and audit. |
| `unknown` | An admitted notification has an unresolved reply. Recovery asks for that original outcome only. |
| `unconfirmed` | Inspect the measurement. The source command never delivers a new notification. For installed teams see [Recover a tool result](console.md#recover-a-tool-result). |
| `missing` | No reservation was found for this ticket. Check the operator directory and original ticket. |

The companion reserves the ticket in `whitewh_archives` in the operator's
private SQLite journal before building. It stores the request and exact
payload before notification. A second run cannot replace a reservation.
Verification errors prevent submission. An uncertain notification
may already have committed, so check the original outcome. Exit code 0
means a plan was produced or an applied result was read, 1 means another
recorded status and 2 means the check could not complete.

Only regular files are supported, up to 16,384 files, 16 MiB per file,
256 MiB of source and 320 MiB of archive. The temporary tree and archive
are removed on exit. The receipt is historical evidence. Nothing is
published and no refs change. This checks source packaging only. It
cannot attest compilation, tests or a deployed build, combine unfinished
edits from a shared checkout, or replace the fork's build broker.
The operator, local Git installation and private storage must be trusted.

For another recipe, keep a fixed reviewed verifier outside the provider.
Change the recipe ID, bind its inputs to the proposed scope, recheck the
candidate and verify the resulting artifact independently. Keep the
reservation, evidence digest and outcome lookup. Never accept a command
line from a task, repository file or notification.

## Extend the provider

The single Python file uses the [session API](../../docs/provider-sessions.md).
For a different product, change the ID and name in the first-line manifest
before installation. Keep one target with one slot per role in order.
The same `start` operation acquires a selected session or launches a new
one. The provider receives only a handle. It cannot pick arbitrary sessions
or read conversations.

* `Project` owns the bounded plan, dependency checks and dispatch order.
  `CATALOG` defines the initial pipelines. `executor` routes a stage.
  `prompt` and `advance` define the message and numeric outcomes.
* `Page` builds the host-rendered controls. `submit` regenerates the
  offered actions for the exact revision and selection before applying
  one. `groups` reads only confirmed members. `command` and `notify`
  store their outcomes atomically with the change.
* The `team` and `task` tables hold the current plan. `attempt` records
  the worker and outcome for each attempt. `stage_run` keeps each exact
  request, verdict, time and gate evidence. `decision` keeps input digests
  and outcomes. Schema 2 adds an index for per-task history. Migration in
  either direction preserves pending receipts. Keep the database and its
  initialization marker together.
* `native_step` polls original receipts and reserves at most one new
  operation. An unknown receipt stays pending. A missing reserved receipt
  blocks new work. Inspect the [operator audit](../../docs/provider-sessions.md#recovery-and-retirement)
  and reconnect the original owner. Never resend to resolve uncertainty.

One installation supports eight phases, 64 tasks, eight saved templates
of up to 12 tasks each, and 16,384 input decisions without eviction.
Ordinary desktop fields accept 96 characters. On a host supporting
`input.edit/1`, task and acceptance fields open with their current text.
For long-message installations, open **Preview workflow** on a draft
and edit **Task details** in place. Save one line of up to 480 UTF-8 bytes
within the assignment budget, or enter `-` to clear it. Inspect the new
message before approval. Task text and acceptance share
108 UTF-8 bytes by default. [New team](new-team.md) can generate a plan with
up to 768 bytes per assignment including its details. Desktop teams default
to 128 session acquisitions and sends combined. A [new team](quota.md)
can request up to 1,024. Renewing access keeps the original limit and the
operations already spent. A first-pass estimate includes unfinished releases.
Leave room for corrections. The Linux source operator uses a separate grant
of 1–1,024 operations. Grants above 128 require a matching generated program.
Removal and a new installation
start a separate team.

From the repository root, run the private contract tests with

```sh
python3 -B -m unittest discover -s examples/whitewh -v
```

The tests use temporary SQLite files and scripted receipts. On Linux,
include the isolated companion command test with

```sh
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -v
```

The [owner integration suite](../../docs/whitewh-qualification.md#repeat-the-isolated-acceptance-test)
also exercises the isolated worker, session owner and terminal delivery.
