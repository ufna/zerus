# WhiteWh Teams on ordinary Zerus sessions

[WhiteWh Teams](../examples/whitewh/whitewh.py) is an independent Python
implementation of selected workflows from the
[WhiteWh fork](https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a).
That revision is the comparison point throughout this page. The example
uses the public session and display contracts. It owns a private plan,
attempts, stage runs and decisions. It neither reads the fork's stores nor
changes the bundled Teams scheduler or its project Tasks.

You can [assign an ordinary running Codex or Claude session](provider-sessions.md#use-an-existing-session)
to a slot. Each selection identifies one live conversation on one computer.
The session keeps its history, account and working directory.
The provider can send instructions there, including work that changes
files. Use sessions and folders appropriate for that access. The provider
receives an opaque handle. It cannot browse other sessions, read the
conversation or infer a replacement from the name.

## What to check as an operator

1. Follow [Install a session provider](provider-sdk.md#install-a-session-provider)
   with the reviewed Python file. Check its digest and the four slots in
   order. They are **Lead**, **Worker A**, **Worker B** and **Reviewer**.
   For each slot, select its agent and computer. Choose **Use an existing
   session** to find a worker by name. Check the session ID, account and
   folder in the native dialog. Other slots can start fresh sessions.
   Each slot needs a distinct worker. If tasks share
   outputs, ensure every intended reader sees the same files.
2. Add two independent tasks. Add a third as `[1,2] Combine both examples`.
   Inspect the dependency graph and the assigned roles. A draft by itself
   should issue no assignments. Asking the lead for a recommendation is a
   separate action that can contact a session before phase approval.
3. Approve the phase. Compare each session's launch, run and conversation
   identifiers with its original selection. A used session appears in the
   provider group after its first result. Have the reviewer return one
   job and inspect the new attempt. The third assignment must wait for
   both accepted jobs.
   Verify the files independently. An authenticated integer establishes
   who reported a verdict, without proving what they inspected.
4. Pause assignments and check existing work can finish. Disable access
   when finished. If an owner is unavailable, follow the
   [revocation procedure](provider-sessions.md#recovery-and-retirement).
   Confirm access ended before removal. The sessions remain open. Handle
   any running activity and native prompts in their original sessions.

Choose the `desktop` pipeline for a manual build decision.
Use `release` only with a trusted source operator that verifies evidence
and delivers it through [trusted input](provider-sessions.md#display-and-trusted-input).
The isolated build below exercises that interface using a fixed program in a
disposable Git checkout. It makes no claim about the worker's project.

## Which fork features carry over?

The [fork's team guide](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md)
describes the product. The linked implementation files explain particular
decisions. The middle column describes the example. The last column names
work outside this implementation or evidence still needed for a comparable
claim.

| Fork capability | WhiteWh provider | Remaining difference |
| --- | --- | --- |
| [Tasks and attempts][tasks], [storage and migration][store] | A separate SQLite checkpoint per installation records tasks, attempts, stage results and decisions. The source operator migrates and rolls back an index. | No import of fork databases, native Tasks, existing team histories or in-flight assignments. A session grant transfers none of those records. |
| [Roles, agents and computers][roles] | Four ordered slots. The trusted operator chooses computer, account and folder, plus either a fresh launch or one exact live session. Roles and stage routes belong to the provider. | The trial uses local Codex and Claude. No per-task model or effort switching, dynamic roster allocation or sub-teams. |
| [Designer][designer] and [catalog][catalog] | The person edits a plan, roles, pipelines and templates. The lead can recommend a preset. The optional [offline graph](../examples/whitewh/designer.md) exports all phases and returns reviewed draft edits through the same view API. | The fork's catalog is shared and versioned. A numeric recommendation cannot supply a full plan, arbitrary graph changes or reviewed catalog proposals. |
| [Approval, dependencies and barriers][plan], [rebalancing][rebalance] | Approval per draft, barriers or parallel phases, prerequisites, output labels, pause and queued reassignment. [Free mode](../examples/whitewh/README.md#keep-a-phase-open) accepts individual approvals in an open phase. Two interchangeable workers can opt into balancing before first assignment. Up to eight phases and 64 tasks. | Dependencies name earlier tasks. A matching output label is a scheduling rule and supplies no filesystem lock. No account-based rebalancing, external intake key or automatic draft approval. |
| [Stage verdicts][pipeline] | A declined review opens a correction attempt within the configured limit. A numeric result can flag incomplete work, failing tests or a scope violation. | No free-text reports or lists of findings, arbitrary command stages, landing authority or proof of inspection. Held work needs attention. |
| [Team views][views] and [profile][profile] | Paged board and layers, dependency graphs, member tabs, attempts, estimated critical path and elapsed stage times. Commands use revision-checked, single-use offers. | Graph edges on a page connect visible nodes. The fork also attributes time and tokens across models and computes losses and utilization. |
| [Session Workflow][workflow] | A member tab can add draft steps for one session. Each step runs work and self-check there, then waits for the person's decision. | The fork has a separate chat attachment, canvas, designer and execution journal. Compatibility with its graph format and running workflows is unproven. |
| [External waits][park] and [owner questions][queue] | An explicit gate waits for a decision or a trusted build notification. Native session prompts remain with their owner. | A waiting gate stops new assignments. No polling of CI, parked-member scheduling, cross-team inbox or automatic handling of permissions. |
| [Member outbox][outbox] and [workspace][workspace] | A worker reports to its own Zerus owner. The operator retrieves that exact request's result. Existing and new sessions can share a reviewed folder. | No fork outbox protocol, automatic worktree or branch creation, checkout synchronization or qualification across a network partition. |
| [Build snapshots][broker], [test runners][runners] and [merges][merge] | A separate [workspace tool](../examples/whitewh/workspace.md) takes up to 16 selected tracked files from a shared checkout and all other files from pinned HEAD. An operator can verify a build outside the provider and deliver the exact gate ticket, decision and evidence digest. | A snapshot is an input. It cannot grant an execution or a build verdict. No automatic checkout broker, compiler cache, remote runner pool, affected-test policy, merge queue or publication. |

## Prepare a maintainer kit

From a trusted Zerus checkout export an exact commit to a new file.
The [exporter](../examples/whitewh/export_kit.py) packages the single-file
extension, its companions, the SDK files used in their tests and the
operator guides. It reads committed blobs only. It never uses an account
or an installation's data. The command prints the selected revision and
the installable file's digest. Verify both before sharing.

```bash
python3 -IB examples/whitewh/export_kit.py /path/to/WhiteWh-Teams-kit.zip
```

In a new directory, unpack the ZIP, change into `whitewh-teams` and
follow the enclosed README. Check that the tests run without a source
checkout on the Python path. Keep a separate copy of the results. Export
does not sign, publish or grant access to the program.

## Repeat the isolated acceptance test

On Linux use a CLI built from this checkout, Python 3.11 or newer, private
tmux support, usable Bubblewrap, Git and `/usr/bin/cc`. From the repository
root, run

```bash
export HGS_TEST_BIN="$PWD/target/debug/hgs"
export ZERUS_TEST_BWRAP=1
python3 -B -m unittest discover -s examples/whitewh -v
python3 -B tests/test_whitewh_provider.py -v
```

The [provider tests](../examples/whitewh/test_whitewh.py) check local
decisions and failure handling with a simulated operator. The
[integration test](../tests/test_whitewh_provider.py) creates fresh homes, state,
configuration, project folders and tmux sockets under `/tmp`. It runs the
actual owner CLI, guarded terminal delivery, result inbox and sandboxed
Python provider. The agents are scripts. The desktop manager test starts
immediately below the native picker. This command requires no real account,
desktop installation, remote computer or user session. A skip leaves that
case open.

| Case | Required observations |
| --- | --- |
| `test_preview_off` | Select four already running sessions in one approval. All four slots reuse the original launches and no extra team process starts. |
| `test_preview_on` | Select Worker A and the reviewer. Launch the lead and Worker B on demand. The same 30 jobs finish with the built-in Teams preview enabled in the fixture. |
| `test_desktop_manager_with_selected_members` | Reject a stale run before granting access. Enable the reviewed selections, return and correct one job, then add a single-session step from the member tab and accept it after self-check. Disable, reject an obsolete tick and remove. Both original sessions survive. |
| `test_revoke_with_a_result_outstanding` | Revoke while an existing worker holds a result. The owner marks its later answer closed and retains the late value. Reopening the removed installation preserves the journal and cannot continue the plan. |

Both 30-job runs share these acceptance checks.

* **Scheduling.** Finish job 2 while job 1's first reply is held. Pause
  and reassign job 3 to Worker B. Resume and stage a second digest and
  schema. Close the operator, submit the held reply and reopen. Drain that
  exact request before admitting the successor. Require a returned review
  on job 1, a second assignment that mentions the failing tests and both
  predecessors accepted before job 3. Check each prerequisite verdict at
  reservation, before the next operator call can collect more results.
* **Rollback and evidence.** Job 5 needs review, test and lead. Roll back
  while job 15 waits for its build. Preserve the gate ticket and change
  member selections with each generation. Reject mismatched build evidence
  and a stale notification. The [build fixture](../examples/provider-build/README.md)
  independently verifies the sum of squares as 9455. Repeating the same
  notification must recover its outcome. Only then can the lead decide.
* **Second draft.** Set job 18 to depend on 16 and 17 through Worker B's
  tab. Refuse the reviewer's selection and a replay. Editing the plan
  alone must leave the effect journal unchanged.
* **Counts and isolation.** Expect 30 acceptances in 31 attempts. Four
  slot requests and 65 sends make 69 native requests across three
  generations. The build decision is separate. Compare the owner requests,
  wire digests, actual terminal inputs and process starts. Preserve the
  provider's history after removal. [Tide](../scripts/extensions/provider_lab/tide.py)
  uses overlapping local IDs and finishes independently. Compare the original
  CLI and operator bytes, an actual private project Task and file hashes in
  the Tasks, Teams and replica directories, including synthetic markers.

## What still needs independent verification?

Keep the [independent provider test](extension-provider-qualification.md#independent-provider-test)
open. The local fixture has no running built-in team and exercises neither
native dialogs nor live models. It does not establish a production migration,
a real worker replacement or operation on an unchanged released CLI without
existing-session support. To qualify a broader claim, repeat with frozen CLI
and desktop hashes on Linux and macOS, real account selections, a worker
change, a partition during revocation, and crashes around each admission and
receipt boundary. Test the reduced assembly separately. Measure complete
change availability and actual review independently on the required 100-change
corpus. Retain redacted identifiers and outcomes, excluding prompts, account
details, grant keys and result tickets.

[tasks]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/model.rs#L2438-L2559
[store]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/store.rs#L566-L588
[roles]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L12-L41
[designer]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/client/src/ui/teams/TeamDesigner.tsx#L26-L45
[catalog]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/catalog.rs#L1-L24
[plan]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/plan.rs#L331-L365
[rebalance]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/dispatcher_rebalance.rs#L1-L18
[pipeline]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/pipeline.rs#L396-L445
[views]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/docs/teams-guide.md#L122-L143
[profile]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/profile.rs#L1-L23
[workflow]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/client/src/ui/sessions/WorkflowTab.tsx#L1-L25
[park]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/park.rs#L1-L17
[queue]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/owner_queue.rs#L1-L25
[outbox]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/member_outbox.rs#L1-L23
[workspace]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/project_workspace.rs#L1-L25
[broker]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/broker.rs#L1-L27
[runners]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/test_runners.rs#L1-L12
[merge]: https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/merge_queue.rs#L1-L10
