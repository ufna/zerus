# WhiteWh Teams scenario comparison

This compares the [five scenarios in the WhiteWh guide][guide] at
`cefaef467a2131980cadfed8ef52fb7985e4953a` with the code in this kit.
Rust references below are relative to [the fork's Teams directory][teams]
at that commit. This is a source comparison. The linked tests exercise
specific behaviors in isolated fixtures. [Run all five examples](guide.md)
on Linux as smoke tests. They do not prove complete coverage.

The desktop installs one reviewed [provider](whitewh.py). It schedules
sessions, records their numeric verdicts and owns the plan. The **Test**
stage records what an agent reports. To require a measured run, add a
**Build** gate and verify the evidence for that attempt. On Linux and
macOS, use the desktop or terminal to [attach tools](console.md#use-tools-with-an-installed-team)
to a default or named installation for Build, Command and Land. Operator steps
below use the [source operator CLI](control.md) and its [session contract](../../docs/provider-sessions.md).
The [Linux console](console.md) can attach the app to this same source
operator through the existing display socket. It supports team controls,
bounded history, a usage snapshot and one pre-reviewed local Build or
Land proposal at a time. Source checkout preparation and operator
configuration still require the kit.

A custom pipeline can also use [Command](command-stage.md) to apply
the exit code of a reviewed, committed Python script on Linux or macOS. No agent
selects the executable. A custom pipeline allows one gate. The fork's
general command strings and longer timeouts are outside this subset.
The [source console](console.md#connect) and installed Linux Build
review can identify missing executables for the selected recipe.
The [Lead wait limit](attention.md) excludes paused time. Fresh evidence
of work suppresses the warning. Task cards and [Profile](designer.md)
compare estimates and elapsed Work across attempts.

The kit also includes [Session Workflow](workflow.md). It reads the
fork's schema 1 graphs, including decisions, nested loops and lists. It
has its own installation, program digest and session assignments. The
offline editor exchanges definitions with the provider. The provider
uses the same engine for previews and real runs. It cannot reset a chat
or execute commands from an imported graph.

## Feature scorecard

The rows follow [the fork's feature list](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L174-L193), lines 174–193.
**Covered** means the named outcome has an executable path in the kit.
**Partial** names a limitation that affects the workflow. **Different**
marks a decision that would change the scope or trust model. A fixture
can establish an invariant without demonstrating a real deployment.

| Fork capability | Coverage | What to verify |
| --- | --- | --- |
| Pipelines and stages | Covered | [Plan](test_whitewh.py) and run code, docs, check and none. A positive Test answer is an agent verdict. Only Build can require a measured run. |
| Stage verdicts | Covered | Check [review notes](findings.md), a correction and the [Lead decision](escalation.md) at the round limit. The task must explicitly allow that decision. |
| Command and land | Partial | [Installed tools](console.md#use-tools-with-an-installed-team) can check a committed command or move an exact local ref after a full build. Linux and macOS support a restricted command format and require separate Git review. |
| Add-to-phase and proposals | Partial | The Lead can propose a [single addition](test_operations.py) to a running Standard phase. Approval binds the exact task. The proposal menu lacks roster changes, cancellations, phase removal and general settings changes. |
| Plan modes | Covered | [Standard](standard-auto.md) and [Free](operator.md) support drafts and ongoing intake. Use [the quota test](test_quota.py) to exercise more than 31 Code tasks. |
| Concurrent phases | Partial | [Outputs](outputs.md) and barriers constrain ready work. [Independent phases](test_parallel_gates.py) can progress during Build, Command and manual decisions. The team still has one gate. Land, urgent work, Free builds and shared baselines require a quiet team. |
| Rebalancing | Partial | [Balanced phases](roster.md#choose-when-work-can-move) can exchange a specific Code worker and tester. [Test a lost reply and resuming an eligible pair](test_stream.py). Moves stay in history. The Lead does not receive a message for each move. |
| Stuck or crashed members | Different | [Activity checks](test_member_status.py) detect a changed member without spending the queue. An ambiguous delivery cannot authorize a writer restart. |
| Stalled lead | Partial | [Set the wait limit](attention.md) and try pausing or reporting activity. Warnings cover inbox requests. The [phone view](phone-status.md) is a snapshot without recurring push alerts. |
| Inbox reminder | Partial | [Enable reminders once](attention.md#remind-the-lead-after-a-deferral) for future questions. Only explicit deferrals qualify. A silent member never authorizes another message. |
| Owner questions | Different | [Written questions](findings.md#ask-the-owner) return through the assigned task. Native approval prompts stay with the owner. |
| Budgets | Covered | [Set a slot budget](budget.md) with one automatic Lead notification and verify the second poll sends no duplicate. |
| Sub-teams | Covered | [Delegate a plan](subteams.md) within the existing roster. [Test the summary](test_predecessors.py) with two child tasks, a correction and a separate parent reviewer. Written answers and sharing must be enabled. |
| Model servers | Covered | [Launch a local agent](models.md#use-a-model-server) on a configured OpenAI or Anthropic API, including a network endpoint. Requires the preview and an exact direct ID. The owner chooses the route. See [model choice tests](test_models.py). |
| Test discipline | Partial | Check [selection](selection.md), [isolation and reuse](runner.md), [offload](offload.md) and [policy](auto.md). On Linux the installed team can [select suites by changed paths](console.md#run-affected-suites-on-linux) for one attempt. A standing policy covers explicit attempts on one revision. The [desktop series](console.md#approve-a-build-series) covers two to four full runs after Work. |
| Build cache | Partial | [C and C++ units](runner.md#use-ccache-for-header-changes) support ccache with fresh verification. No distributed sccache service. |
| Build broker | Covered | [Run two builds in the same folder](guide.md#a-game-project-in-one-shared-folder-with-the-build-broker) on Linux with the source operator. Each uses its own selected snapshot even when the other worker's file fails to compile. Access and input selection require review. |
| Test isolation | Partial | [Isolation](runner.md#isolation) covers the selected inputs and a bounded runtime. It does not record every user path the fork can monitor. |
| Missing tools | Partial | [Check a recipe](tools.md) and repair missing executables outside the team. Installed Linux review identifies the affected steps. A missing executable has no separate persistent decision in the owner's queue. |
| Estimates | Covered | Compare estimates against elapsed Work in [task cards and Profile](test_profile.py), including corrections. |

### Installed team acceptance

On Linux or macOS, use the [installed path](console.md#use-tools-with-an-installed-team).
Use four ordinary sessions, two clean linked worktrees and a disposable
repository with a separate local result ref. Have the authors commit two
independent changes. Seed an incorrect result in the first. Require a
specific return, a correction and a fresh review. For a dependent task,
[share both accepted answers](predecessors.md). Verify the objects in
Git independently. Text from another agent never authorizes a Git write.
Assemble a direct child containing both accepted blobs, run a measured
full build, and approve Land for that one head and expected old ID.
Compare the final ref, attempts and delivery receipts, then disable.

The [installation tests](test_installed_tools.py) and [desktop companion
tests](test_tool.py) use scripted terminals,
the real desktop registry and provider process, a compiler and local Git.
They inject missing replies and contention. They do not launch real
accounts or drive the graphical interface.

## Five scenarios

| Fork scenario and source | How to exercise it here | What differs |
| --- | --- | --- |
| **Git feature**<br>Guide lines 197–205, `dispatcher.rs:7899–7936`, `stages.rs:1–9` | The source operator can [prepare and install a batch of linked worktrees](checkouts.md) with one branch per slot and explicit task labels. Choose `code` for Review → Test → Lead. For [affected tests](runner.md), use a custom pipeline with Build and run the operator with `--base`. A pinned [build cache](runner.md#reuse-across-worktrees) can share the exact output across clean checkouts of the same commit. See [checkout tests](test_integration.py) and [suite selection tests](test_runner.py). | The desktop can select existing folders per session. The source batch can mix shared and fresh Git worktrees. The batch command works on one Linux computer. Assign the corresponding task explicitly. Use [a reviewed file transfer](sync.md) for a remote reader or arrange access to the exact Git objects. An optional [per-task branch policy](branches.md) switches a dedicated worker for Work and Verify. [Pinned reviews](branches.md#pin-the-commit-for-review) can pass the same base and head to Review, Test and Lead and require that head for Build. A local [C object cache](runner.md#reuse-c-objects-across-commits) reuses unchanged units across linked worktrees, with a new link and fresh tests. No continuous checkout hold, file sync or general sccache or ccache integration. |
| **Game in a shared folder**<br>Guide lines 207–216, `broker.rs:8–36`, `isolation.rs:3–9` | Choose the shared folder and `code`. An operator can [export a snapshot](workspace.md) or use a Build gate to [run a recipe](runner.py) against pinned HEAD with up to 16 selected tracked files from the working copy. [Name pre-existing edits](auto.md#separate-a-shared-task-from-pre-existing-edits) when the participants share one local checkout. The operator checks them before sending the task and admitting the build. Every selected file includes all authors' edits to that file. Other paths come from HEAD. A reviewed recipe can [cache the exact shared artifact](runner.md#cache-a-shared-working-copy) and run fresh tests on a hit. See [overlay tests](test_workspace.py). | Select tracked files by name or [monitor approved paths](selection.md). The snapshot allows 256 MiB of regular files. [Select a bounded set of assets](assets.md) even in a much larger project. A pack adds up to 512 MiB under `/assets`. The operator cannot coordinate live editor builds. Linux [sandbox isolation](runner_sandbox.py) applies to recipe steps only. The session Test stage uses the agent's own environment. |
| **Docs or research**<br>Guide lines 218–226, `catalog.rs:400–416`, `pipeline.rs:350–368` | Set writer and reviewer roles. Choose `docs` for acceptance on review pass or `check` for a lead decision. Pin a named reviewer or route by role. See [roster tests](test_roster.py) and [stage tests](test_whitewh.py). | Session approval determines the folder and account policy. Read-only instructions leave agent permissions unchanged. A [checker note](findings.md) can accompany the verdict. [Short work answers](findings.md#check-a-short-answer) can reach the checker without a shared file. Inspect the document and sources separately. |
| **Free stream**<br>Guide lines 228–236, `ops.rs:1953–2008,3173–3196` | Open the last phase in Free mode. [Auto-accept](operator.md#auto-accept-new-drafts-in-free-mode) covers new submissions within its approved policy. An [intake key](intake.py) can request an atomic bundle of 1–5 preapproved urgent titles. The [foreground watch](auto.md) or a [supervised process](stream-service.md) keeps the queue moving. **Close intake** lets work drain. Ask the Lead for a [fresh phase build](free-build.md) and optionally close after success. See [stream](test_stream.py) and [monitor tests](test_intake.py). | The intake key fixes its batch titles and order. The Lead can [prioritize ordinary work](roster.md#delegate-the-next-choice) in the phase. As in the fork, Free intake normally joins the open phase. The operator can force a [separate urgent phase](operator.md#start-a-separate-urgent-phase). A person can approve one while regular work is still in progress. The key expires with its process or deadline. The limits are eight phases and 64 tasks. The default limit is 128 starts and sends combined. The desktop and Linux source operator support [up to 1,024](quota.md) per new installation. |
| **Release with a full run**<br>Guide lines 238–246, `commands.rs:6165–6187`, `dispatcher.rs:8485–8499`, `merge_queue.rs:1–9` | Choose [release with local Git update](publication.md). Review, Test, a measured full Build and Lead must pass. Only a confirmed Git transaction can release the task. An explicit cancellation can return it. See [landing tests](test_integration.py). | The operator can [authorize one upcoming run](auto.md) on a pinned commit. The Git decision remains separate. Landing requires an exclusive checkout window and a measured direct child or [verified two-parent candidate](candidate.md). Conflicting edits require fresh review. A [measured exit map](publication.md#require-a-measured-exit-code) can accept, return or hold the task. There is no automatic merge rollback or push. Existing `release` pipelines still stop at Lead. |

## Other behavior to check before moving work

The [New team editor](new-team.md) prepares Standard plans and Free queues before
installation. [Named desktop packages](new-team.md#keep-several-teams-in-the-desktop)
let several teams run side by side within the four local provider slots.
Each requires separate approval. The multi-team [queue](decisions.md#decide-on-a-report)
works with private source operators. The desktop [collects notices](attention.md#desktop)
across active teams. Each team's Waiting page controls its own decisions.
You can also give the plan JSON format to an ordinary Lead
session. The [Linux planner](planner.md) can ask one local Lead for
the first proposal and return the draft with feedback for up to seven
revisions. Import a reply to compare assignments, checks and dependencies.
Planning and running the team require separate approvals. The editor and
the Designer share the same offline guide. The desktop does not yet
orchestrate these file exchanges.

| Fork reference | Provider behavior and limits |
| --- | --- |
| **Roster and scheduling**<br>Guide lines 12–41, `models.rs:1–8`, `rights.rs:1–13`, `dispatcher_rebalance.rs:7–11` | [Configure](configure.py) 3–16 ordered slots, four by default. Launch Codex or Claude, or attach an eligible existing Codex, Claude or Kimi Code session. [Desktop approval](../../docs/provider-sdk.md#install-a-session-provider) fixes up to four computers. Select a model and optional reasoning effort for each new session. The owner checks both on input admission. The [source operator](models.md) can match Work, Review, Test and Lead to a subset of those launch settings per draft task. Balancing can move an eligible first assignment to an already bound idle worker. A [standby](roster.md#choose-a-standby-before-release) can take a draft assignment once after a proven refusal before work. A [sub-team](subteams.md) routes decisions and the summary to its parent task's assignee within one approved phase and roster. No independent child installation, general roster swaps, automatic model or effort changes, launch-rights matching or model servers. |
| **Planning and waits**<br>`lead_plan.rs:1–11`, `plan.rs:259–265,489–512`, `park.rs:1–13` | People can [approve the complete initial Standard plan](new-team.md#review-a-complete-plan) in one review or release phases individually. Tasks can depend on up to eight earlier tasks. Parallel phases respect barriers, exact labels and overlapping [output declarations](outputs.md). Broad directories are advisory. The filesystem is unchanged. [Independent phases](README.md#choose-the-build-gate-before-approval) can continue ordinary assignments during Build, Command and manual decisions. Use separate checkouts. Only one gate can be open at a time. [Task waits](README.md#let-a-member-work-on-something-else) release a slot until a timer, earlier acceptance or [external check](conditions.md). One deferral per attempt can resume the same member in Work or the first Review. The Lead may choose among ready items within a capped delegation. Rewriting the approved graph, waiting on owner cards and repeated member deferrals remain outside this contract. |
| **Verdicts**<br>`pipeline.rs:1–7,452–473` | Review, Test and Lead [exclude current and previous authors](test_operations.py). A failed check can [explain the correction](findings.md) in up to 384 UTF-8 bytes. With a reviewed file baseline the task waits for inspection first. The `solo` workflow uses one session for work and self-check, then waits for a person. After independent Review or Test returns the owner can [delegate one extra correction](escalation.md) to the lead. The default is a hold. **Here `none` accepts a worker pass immediately.** Use `check` for the fork's ordinary lead decision. |
| **Attention and recovery**<br>Guide lines 145–161, 181–185, `owner_queue.rs:5–12`, `member_outbox.rs:1–13` | A member can [ask the owner one question](findings.md#ask-the-owner) and receive the answer in the same attempt. Ask the lead a question or request an addition, pipeline or retry proposal. You can [set reminders](attention.md#remind-the-lead-after-a-deferral) for an explicitly deferred yes or no question, or enable follow-ups for future questions. Approve changes explicitly unless automatic admission covers the new task. An [optional notice](budget.md) alerts the Lead once per cumulative slot limit. The fork can track an individual background job. Answer native prompts in the session. A [read-only owner queue](attention.md) groups decisions across named source installations. An [explicit decision](decisions.md) can release an initial Standard plan or a single eligible phase, resume a wait, retry held work or resolve a ready proposal. After a confirmed Work delivery, [close a missing reply](recovery.md), inspect the session and choose another approved worker for a fresh attempt. With prior consent the Linux source operator can [assign a read-only retry](recovery.md#allow-a-read-only-retry) after proven agent failure. A [temporary file](phone-status.md) lets a phone reopen the queue. No automatic prompt answers, restart of a writer or push alerts. The [operator](../../docs/provider-sessions.md) looks up original receipts after interruption. Unknown delivery grants no retry. |
| **Views and history**<br>Guide lines 122–143, `profile.rs:1–7`, `store/rows.rs:8–32`, `lore_sync.rs:1–7` | The [desktop dependency map](README.md#run-a-first-phase) shows up to 64 tasks and allows changes to drafts. A [team report](README.md#read-the-team-report) lists the final attempts and gates. There are also board pages, layers, member tabs and an [offline Designer](designer.md). Profile shows the estimated critical path. History compares completed work with the estimate. The Designer compares [planned and recorded phase paths](designer.md), shows elapsed stages by member including waits, and reports retries and reuse. [Private snapshots](usage.md) show conversation usage and attention counts on desktop or phone. They cannot attribute tokens to individual assignments. [Snapshot import](import_fork.py) reads selected history from layouts 1–3 into a reviewed file. Use [two quiet backups](continuity.md) to seed a private draft once, with eligible dependencies and phase barriers. [Import tests](test_import_fork.py) cover synthetic stores. [Reconcile unfinished work](resume.md) from a frozen source before starting fresh attempts. No live dual writing, transferred approvals or CodeLore sync. |
| **Test infrastructure**<br>`test_queue.rs:1–6`, `test_results.rs:1–8`, `test_runners.rs:1–9` | The Linux runner applies time and memory limits to one build and 1–8 suites. A [prerequisite check](tools.md) reports missing or rejected tools and affected steps before a build. Missing tools or unmapped changes stop affected runs. Cached passes require matching inputs and output pins. The [local pool](runner.md) coordinates concurrent builds. An optional test retry detects and [quarantines flaky suites](runner.md#diagnose-flaky-tests-and-release-quarantine). A clean full recheck can release them. An [independent Linux or macOS worker](offload.md) runs uncached full builds under its own queue. An operator can connect a preconfigured [SSH worker](link.md) for automatic transfer, plan checks and receipt recovery. [Choose among approved workers](link.md#select-an-available-worker) by platform and spare capacity. [Native macOS recipes](worker.md#macos-recipes) support uncached single-source C and isolated Python steps. There is no automatic discovery. An operator can set a minimum quarantine time before a full recheck and [check missing tools](attention.md#inspect-local-build-prerequisites) at a local Build gate. No automatic release on expiry, lead alert for repeated failures or tool installer. [Source archive verification](source_archive.py) checks archive bytes only. |

[guide]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L195-L246
[teams]: https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams
