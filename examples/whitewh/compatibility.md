# WhiteWh Teams scenario comparison

This compares the [five scenarios in the WhiteWh guide][guide] at
`cefaef467a2131980cadfed8ef52fb7985e4953a` with the code in this kit.
Rust references below are relative to [the fork's Teams directory][teams]
at that commit. This is a source comparison. The linked tests exercise
specific behaviors in isolated fixtures.

The desktop installs one reviewed [provider](whitewh.py). It schedules
sessions, records their numeric verdicts and owns the plan. The **Test**
stage records what an agent reports. To require a measured run, add a
**Build** gate and verify the evidence for that attempt. Operator steps
below use separate tools with a [trusted source operator](../../docs/provider-sessions.md).

## Five scenarios

| Fork scenario and source | How to exercise it here | What differs |
| --- | --- | --- |
| **Git feature**<br>Guide lines 197–205, `dispatcher.rs:7899–7936`, `stages.rs:1–9` | The operator can [prepare a worktree and branch](integration.py) per member or task. Choose `code` for Review → Test → Lead. For [affected tests](runner.md), use a custom pipeline with Build and run the operator with `--base`. See [checkout tests](test_integration.py) and [suite selection tests](test_runner.py). | Fresh desktop launches share one folder per computer. For separate checkouts use existing sessions or individual source SDK targets. Arrange access for reviewers. No branch switching at dispatch, checkout holds, file sync or shared compiler cache. |
| **Game in a shared folder**<br>Guide lines 207–216, `broker.rs:8–36`, `isolation.rs:3–9` | Choose the shared folder and `code`. An operator can [export a snapshot](workspace.md) or use a Build gate to [run a recipe](runner.py) against pinned HEAD with up to 16 selected tracked files from the working copy. Other edits stay out. See [overlay tests](test_workspace.py). | Select files by hand. The snapshot allows 256 MiB of regular files. It cannot link large asset trees or coordinate live editor builds. Linux [sandbox isolation](runner_sandbox.py) applies to recipe steps only. The session Test stage uses the agent's own environment. |
| **Docs or research**<br>Guide lines 218–226, `catalog.rs:400–416`, `pipeline.rs:350–368` | Set writer and reviewer roles. Choose `docs` for acceptance on review pass or `check` for a lead decision. Pin a named reviewer or route by role. See [roster tests](test_roster.py) and [stage tests](test_whitewh.py). | Session approval determines the folder and account policy. Read-only instructions leave agent permissions unchanged. A verdict carries a number, so inspect the actual document and sources separately. |
| **Free stream**<br>Guide lines 228–236, `ops.rs:1953–2008,3173–3196` | Approve the last phase in Free mode. **Add and approve** admits a job. **Close intake** lets work drain. An [operator key](intake.py) can request one preapproved urgent title in this phase up to 16 times within one hour. See [stream](test_stream.py) and [intake tests](test_intake.py). | The fork's keys add separate urgent phases of 1–5 tasks. Here the key expires with its process or deadline. Draft approval stays manual. An installation holds eight phases and 64 tasks. Desktop approval covers up to 128 starts and sends combined over 24 hours. |
| **Release with a full run**<br>Guide lines 238–246, `commands.rs:6165–6187`, `dispatcher.rs:8485–8499`, `merge_queue.rs:1–9` | Use standard phases. `release` runs Review → Build → Lead. Add Test before Build in a custom pipeline for a session check too. An operator runs `--full` on a committed candidate and can [queue a local fast-forward](integration.py) after task acceptance. See [landing tests](test_integration.py). | Full means all suites in the reviewed recipe, run fresh. The operator must request it explicitly. Task acceptance can precede landing. Landing needs separate approval and a direct, single-parent child of the target tip. Keep the target branch unchecked out and avoid concurrent Git operations. No exit-code-driven land stage, automatic merge rollback or push. |

## Other behavior to check before moving work

| Fork reference | Provider behavior and limits |
| --- | --- |
| **Roster and scheduling**<br>Guide lines 12–41, `models.rs:1–8`, `rights.rs:1–13`, `dispatcher_rebalance.rs:7–11` | [Configure](configure.py) 3–16 ordered Codex or Claude slots, four by default. [Desktop approval](../../docs/provider-sdk.md#install-a-session-provider) fixes up to four computers. Balancing can move an eligible first assignment to an already bound idle worker. No roster swaps, automatic model or effort changes, launch-rights matching, model servers or delegated sub-teams. |
| **Planning and waits**<br>`lead_plan.rs:1–11`, `plan.rs:259–265,489–512`, `park.rs:1–13` | People edit drafts and approve phases. Tasks can depend on up to eight earlier tasks. Parallel phases respect barriers and equal output labels. Labels have no path-overlap or filesystem semantics. A gate waits for outstanding work to finish and blocks new assignments across the team. No autonomous replanning, CI watches or parked-task resumption. |
| **Verdicts**<br>`pipeline.rs:1–7,452–473` | Review, Test and Lead [exclude current and previous authors](test_operations.py). A failed check can request a correction. The `solo` workflow uses one session for work and self-check, then waits for a person. Exhausted attempts wait for a person. The fork escalates them to the lead. **Here `none` accepts a worker pass immediately.** Use `check` for the fork's ordinary lead decision. |
| **Attention and recovery**<br>Guide lines 145–161, 181–185, `owner_queue.rs:5–12`, `member_outbox.rs:1–13` | Ask the lead a question or request an addition, pipeline or retry proposal. Approve each change explicitly. Budget notices to the lead are manual. Answer native prompts in the session. No automatic prompt answers, crash restart, cross-team queue or mobile stall alerts. The [operator](../../docs/provider-sessions.md) looks up original receipts after interruption. Unknown delivery grants no retry. |
| **Views and history**<br>Guide lines 122–143, `profile.rs:1–7`, `store/rows.rs:8–32`, `lore_sync.rs:1–7` | Paged board, layers, member tabs and [offline Designer](designer.md) show the plan. Profile shows an estimated critical path and elapsed stage times including waits. It omits token attribution. [Snapshot import](import_fork.py) reads selected history from layouts 1–3 into a reviewed file. Eligible titles can seed new drafts. [Import tests](test_import_fork.py) cover synthetic stores. No live migration, transferred approvals, resumed assignments or CodeLore sync. |
| **Test infrastructure**<br>`test_queue.rs:1–6`, `test_results.rs:1–8`, `test_runners.rs:1–9` | The Linux runner applies time and memory limits to one build and 1–8 suites. Missing tools or unmapped changes stop affected runs. Cached passes require matching inputs and output pins. No platform runner pool, resource queue, automatic flaky quarantine or tool installation offers. [Source archive verification](source_archive.py) checks archive bytes only. |

[guide]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L195-L246
[teams]: https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams
