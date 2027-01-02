# WhiteWh Teams on ordinary Zerus sessions

[WhiteWh Teams](../examples/whitewh/whitewh.py) is an independent Python
implementation of selected workflows from the
[WhiteWh fork](https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a).
That revision is the comparison point throughout this page. The example
uses the public session and display contracts. It owns a private plan,
attempts, stage runs and decisions. The [operator](../examples/whitewh/operator.md)
can read selected history from an offline copy of the fork's store.
The installed program has no database access to either the fork or
the bundled Teams scheduler and Tasks.

The separate [Session Workflow provider](../examples/whitewh/workflow.md)
uses the same session API. Verify the one-slot installation with
`ZERUS_TEST_BWRAP=1 HGS_TEST_BIN=/absolute/path/to/hgs python3 -B tests/test_whitewh_resume_desktop.py WorkflowDesktop -v`
on Linux with tmux. This uses a real owner, a scripted agent and a second
manager process for the review. Check that the run produces one delivery
and that preview, enable and replay produce none.

You can [assign an ordinary running Codex or Claude session](provider-sessions.md#use-an-existing-session)
to a slot. Each selection identifies one live conversation on one computer.
The session keeps its history, account and working directory.
The provider can send instructions there, including work that changes
files. Use sessions and folders appropriate for that access. The provider
receives an opaque handle. It cannot browse other sessions, read the
conversation or infer a replacement from the name.

## What to check as an operator

For a Lead-authored plan, use the [planning operator](../examples/whitewh/planner.md)
before installing the team. Ask for two tasks, then ask the same session
to move one task to a later phase and another worker. Compare the returned
files in the offline editor. Check that cancelling retains the earlier draft.
Require one launch or attachment and two sends. Read the original round
again and confirm the audit has no new effects. Revoke the planning grant
before binding the same session to the new team.

Repeat with a fresh installation and the reviewed two-phase plan.
Choose **Review whole plan**, cancel it and confirm the audit is empty.
Review again, approve once and run the scheduler. Check the first review
receipt precedes the second worker's start and a further step sends
nothing. An appended draft must require a new decision.

1. Follow [Install a session provider](provider-sdk.md#install-a-session-provider)
   with the reviewed Python file. Check its digest and ordered slots. The
   [configurator](../examples/whitewh/roster.md) supports 3–16 slots.
   The four defaults are **Lead**, **Worker A**, **Worker B** and **Reviewer**.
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
For a measured `release` on Linux or macOS, [attach the kit](../examples/whitewh/console.md#use-tools-with-an-installed-team)
to the same desktop team through **Companion tools**. Select the extracted
`SHA256SUMS` and check its digest before trusting it. A team installed from
a different program may need its own compatible kit. Linux also supports a source operator that verifies evidence
and delivers it through [trusted input](provider-sessions.md#display-and-trusted-input).
The isolated build below exercises that interface using a fixed program in a
disposable Git checkout. It makes no claim about the worker's project.

### Continue a team across a deadline

With a review result outstanding, follow [Extend access](provider-sessions.md#extend-a-running-session-provider).
Check that the installation keeps the same workers and one pending result
ticket across a desktop restart. Complete the original ticket once. The
budget should show only the original starts and sends. An earlier Build
review must be stale, while its saved outcome can still be recovered after
a fresh review. Try extending during a measurement and expect a busy
refusal. Reconnect after a partial owner reply and verify the same deadline.
Repeat with a resumed attachment and check that preflight leaves the old
deadline intact.

The operator tests advance a simulated clock across multiple deadlines.
The isolated CLI fixture uses scripted terminals and real owner admission.
Record a separate wall-clock run before claiming a multi-day project.

### Run a second phase during a check

Use two separate checkouts. Approve a release and let it reach Build.
Review its local tool request. In a second phase choose **Run in parallel**
and approve an independent task. Let a worker finish that task, then use
the first review. Verify one applied receipt for the original ticket.
The next Build must refuse that approval. Repeat with a dependency, the
default barrier and a shared output. Each must prevent the overlap.

Run `test_parallel_gates.py` and `test_tool.py` for the scheduler and
installed journal. The tests use scripted session results. The Linux
Build and Command suites also hold the operator lock in a separate
process during measurement settlement. Check a source change after
reservation, hold the task without credit and reject the late result.

### One desktop review for several builds

Use [Run build series](../examples/whitewh/console.md#approve-a-build-series)
on two parallel release phases in an installed team. Try to include
the second task before Work finishes. Expect a refusal. After both
tasks finish Work, verify that the chosen commit includes both changes.
Check the task and attempt list, decline once and confirm that the first
ticket is unspent. Approve once. Expect two fresh results with different
tickets and the same approval digest. Neither ticket may run again.

Run `test_series.py`. Change the recipe between builds, and separately
pause and resume before the next poll. The second gate must remain
unspent. Interrupt a reserved attempt and inspect its original receipt.

## Which fork features carry over?

Use the [20 feature checks](../examples/whitewh/compatibility.md#feature-scorecard) for
source references and the outstanding differences. Test the programmable
part of each scenario alongside its operator steps. The
[JSON control commands](../examples/whitewh/control.md) run a separate
private installation without desktop registry access. Run the
[five guide exercises](../examples/whitewh/guide.md) first to check the
scripted session responses, isolated compiler and Git state changes.
For a single installed team, use the [installed tool acceptance
test](../examples/whitewh/compatibility.md#installed-team-acceptance).
Record the program and CLI digests, exact attempts, input blobs and final
ref. Label scripted, manager-driven and graphical checks separately.

* Prepare linked [work areas](../examples/whitewh/operator.md#separate-work-areas)
  in a private repository. Keep staged and untracked data in the
  original checkout and check it afterwards. With a [batch of linked
  checkouts](../examples/whitewh/checkouts.md), replace one slot before
  installation and verify that no owner was enrolled. Then use
  [per-task branches](../examples/whitewh/branches.md) with one worker
  and two assignments. Verify that dirt blocks switching, the second
  branch starts at the approved base and a lost outcome never replays.
  Repeat with [commit handoff](../examples/whitewh/branches.md#pin-the-commit-for-review).
  Check that Review, Test and Lead still get the first range after
  the worker moves on. Return a change and check the new attempt.
  Refuse an unchanged tree, modified build head and working-file overlay.
  Check one [automatic budget notice](../examples/whitewh/budget.md)
  across a restart and an index rollback.
* Verify a shared-folder snapshot with one overlay and an unrelated
  unfinished file. Inspect the [runner receipt](../examples/whitewh/runner.md)
  and compare affected and full test selection. Verify a pinned artifact
  hit in a second checkout and a fresh full run with all suites.
  Pin an [asset pack](../examples/whitewh/assets.md) and change a
  resource before execution. Verify that neither the existing artifact
  nor the pass can be reused.
* Send a committed full suite to a [separate worker](../examples/whitewh/offload.md).
  Check wrong-worker refusal, a lost notification and expiry at reservation.
  A local second process tests the protocol. Record transport and machine
  identity separately for a cross-computer trial.
* Assign different writers and reviewers, reassign a returned task and
  check that neither author can approve it. [Close one missing reply](../examples/whitewh/recovery.md)
  after a confirmed submission. Lose the closure response, reconcile,
  and check that a late result earns no credit. Assign a different
  approved worker. Require a fresh attempt with its own request and
  independent review. Repeat with a result that wins the race and
  with an unknown delivery. Neither permits replacement by this path.
* [Defer an assignment](../examples/whitewh/README.md#let-a-member-work-on-something-else)
  to a version check. Run another job on the same slot. Check the
  [owner queue](../examples/whitewh/attention.md), then admit the expected
  build through the [observer](../examples/whitewh/conditions.md). Verify
  the resumed message has a new request ID, the same member and attempt,
  and a receipt of its own. Reject a result for a superseded wait.
* On a team with review notes, [allow one question](../examples/whitewh/findings.md#ask-the-owner)
  before releasing Work. Give the worker a task with a missing input.
  Choose that input only after receiving the question. Confirm the
  aggregate notice contains only the task number. Restart the operator
  before answering and again before dispatch. Compare the output
  independently. Require one continuation on the same slot, attempt
  and session. A later check must omit the answer from its prompt.
  Separately try declining, removing the worker and changing the question.
* Open the [team report](../examples/whitewh/README.md#read-the-team-report)
  after a completed phase. Compare each final attempt and its member
  slots with the journal. Distinguish unchecked work, a self-check, a
  human decision, an independent review and a measured build. Check
  pagination in both directions. A missing stage must be visible and
  opening a report must consume no session operations.
* Approve Free mode, issue a limited [intake key](../examples/whitewh/operator.md#give-a-monitor-one-urgent-action)
  and interrupt the monitor before and after the provider's commit.
  Only the original request may settle. Check the atomic five-task limit
  and retirement of automatic approvals when the phase policy changes.
* Require [landing before acceptance](../examples/whitewh/publication.md)
  on a dedicated local branch. Verify that Lead alone leaves the task open.
  Test a changed tip, an unanswered Git commit and rollback of the
  provider generation. A fresh review cannot reuse an old landing ticket.
  Advance both sides independently and measure the [exact combined
  tree](../examples/whitewh/candidate.md) before updating the branch.
* Compare [two closed backups](../examples/whitewh/continuity.md). Reject
  archived tasks hiding unresolved attempts. Verify no dispatch at the
  first open and no duplicated drafts at the second.
* [Watch an approved attempt](../examples/whitewh/auto.md) and check that
  a pool wait allows revocation. Include a second changed file inside
  the allowed set during that wait and check there is no reservation.
  Confirm the controller cannot run a second attempt under one approval.

These are separately exercised behaviors. They do not prove unattended
orchestration across computers.

## Inspect elapsed time and measured builds

For a pending local Build, [check the prerequisites](../examples/whitewh/attention.md#inspect-local-build-prerequisites)
of a reviewed recipe from the owner queue. Verify the step numbers and
ensure a changed gate invalidates the response. A missing tool must
cause neither installation nor build admission. For a quarantined suite,
test the [minimum waiting period](../examples/whitewh/runner.md#diagnose-flaky-tests-and-release-quarantine)
before and at its boundary. Only an applied fresh full pass clears a
hold. Recover a lost notification without rerunning the build.

Open **History** for a task in the desktop. Compare completed work with
the estimate, then check time spent on earlier attempts, reviews and
gates. The [offline Designer](../examples/whitewh/designer.md) can rank
these intervals and show each completed stage. Time includes waiting.
An unfinished stage contributes no duration.

Export with `--measurements` to distinguish a fresh run, a reused build
with new tests and a cached verdict. Check an interrupted request and a
failed suite too. A reservation alone cannot establish that a step ran.
The delivery status tells you whether the plan received the result.
Inspect acceptance on the task separately.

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
tmux support, usable Bubblewrap, Git and `/usr/bin/cc`. Build the CLI
with `CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked` as in Quick checks.
The source operator limits the executable to 512 MiB. From the repository
root, run

```bash
export HGS_TEST_BIN="$PWD/target/debug/hgs"
export ZERUS_TEST_BWRAP=1
python3 -B -m unittest discover -s examples/whitewh -v
python3 -B tests/test_whitewh_provider.py -v
python3 -B tests/test_provider_session_host.py -v
python3 -B tests/test_model_server_sessions.py -v
python3 -B tests/test_whitewh_recovery.py -v
python3 -B tests/test_whitewh_resume_desktop.py -v
```

On a development checkout with Bubblewrap on Linux or Apple developer
tools on macOS, exercise the native controller and a private registry.

```sh
cargo test --locked --manifest-path client/src-tauri/Cargo.toml --lib installed_companion_round_trip -- --ignored --nocapture
```

The test drives three named teams through staged tool code. It scripts the
pickers, approvals and owner responses. It uses real worker processes,
a compiler and a private Git branch. It cancels the first measurement,
then builds a [two-parent candidate](../examples/whitewh/console.md#update-a-local-branch-after-a-merge).
An omitted or wrong feature ID must leave the branch and Build receipt
intact. The reviewed pair must advance the local branch exactly once.
The test checks the latest record after disable and verifies removal. The third
team advances through independent desktop ticks while one tool action
measures two attempts. Read both outcomes through the native controller.

The [provider tests](../examples/whitewh/test_whitewh.py) check local
decisions and failure handling with a simulated operator. The
[integration test](../tests/test_whitewh_provider.py) creates fresh homes, state,
configuration, project folders and tmux sockets under `/tmp`. It runs the
actual owner CLI, guarded terminal delivery, result inbox and sandboxed
Python provider. The agents are scripts. The desktop manager test starts
immediately below the native picker. One case attaches Kimi and Claude,
checks the original conversation IDs in a mixed group, then adds a task
from the Kimi tab. Both work and verification must reach that session.
This command requires no real account,
desktop installation, remote computer or user session. A skip leaves that
case open.

For [model servers](../examples/whitewh/models.md#use-a-model-server),
use private loopback endpoints. Confirm that WhiteWh starts Codex and
Claude, returns a task for correction and completes its second review.
Run Tide on the same CLI in reverse agent order. Check that changing the
address refuses an unstarted request, temporarily losing preview access
keeps it pending and a changed Codex footer prevents the first job.
These fixtures check launch settings, identity and delivery. A live API
and an authenticated inference result require separate evidence.

For the opt-in native check, set `HGS_TEST_BIN` and `HGS_CODEX_TEST_BIN`
to absolute paths and run `python3 -B tests/test_provider_model_native.py -v`
in a disposable environment with tmux and loopback access. The provider
must stop at the hook review. Only in that isolated fixture, set
`ZERUS_TEST_DISPOSABLE_HOOKS=1` to also model a separate owner answering
the review. Require one delivery of the exact job body to the selected
model and one start and one send in the journal. Title requests can quote
the prompt. The loopback server returns a fixed response. The separate
footer probes use untracked native terminals with fixture metadata for
inspection only.

For the Linux [two-client check](../tests/test_whitewh_model_native.py),
use standalone native executables, tmux and nested Bubblewrap support.

```sh
HGS_TEST_BIN="$PWD/target/debug/hgs" \
HGS_CODEX_TEST_BIN=/path/to/codex HGS_CLAUDE_TEST_BIN=/path/to/claude \
ZERUS_TEST_DISPOSABLE_HOOKS=1 bash scripts/extensions/qualify_native_team.sh
```

The script prints the three hashes and client versions, then uses a
private home and a loopback-only network. Use trusted binaries on a test
machine. Native owner checks require visible process ancestry. The fixture
shares the host PID namespace, so same-user processes can see and signal one
another and a forced exit can leave test processes running.

The desktop controller installs WhiteWh under a simulated owner decision.
Codex writes an incorrect answer to a file. Claude runs a check on the
file, returns it for correction and checks the corrected file again.
Both native clients run the result tool.
Only the fixture owner handles the hook review and Claude's terminal
choices. Look for a read-only question and a **Needs attention** notice
before the owner answers. The notice must clear while the first check is
still running. Require two starts, four confirmed deliveries and results
1, 4, 1, 1 in order. A second case leaves a clipped Bash panel unanswered.
Model responses are scripted. This test exercises the controller below
the desktop dialogs.

Run [file exchange](../examples/whitewh/sync.md) with
`WHITEWH_TEST_SSH_ALIAS` set only for a trusted disposable test destination.
Exercise the [native worker](../examples/whitewh/worker.md#macos-recipes)
on macOS. A Linux skip cannot stand in for that run.
Use [the recovery cases](../tests/test_whitewh_recovery.py) to check a
failed original worker against a native supervisor observation. In the
[transfer exercise](../tests/test_whitewh_resume_desktop.py) require a
fresh approval, decline the first answer, restart the manager, confirm
the second answer and verify removal. The source databases are synthetic.
For a real transfer, keep the old writer stopped throughout and reconcile
each original attempt using the [transfer procedure](../examples/whitewh/resume.md).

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
