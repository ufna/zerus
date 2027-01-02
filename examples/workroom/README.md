# Workroom

[Workroom](workroom.py) is a single-file team provider for short assignments.
Two ordinary agent sessions work in parallel. A third receives the original
task text and independently checks the result. Workroom keeps its own task
graph, order, review decisions and command receipts in private SQLite state.
It uses only the [session operator](../../docs/provider-sessions.md) and
[display callbacks](../../docs/provider-sdk.md#optional-methods).

An owner with a paused built-in team can use the separate
[handover tool](../team-handover/workroom.md) to review and lend
eligible tasks to this module. The tool retains private history and
translates the dependencies into Workroom task numbers.

## Check the example offline

From the repository root run `python3 -IB -m unittest discover -s examples/workroom -v`.
The tests use temporary storage and synthetic session receipts. One child
exits during a command transaction. Another exits after the operator has
taken an assignment but before the provider receives its receipt. No model
account or running Zerus instance is needed.

## Run a small team

For a local run on Linux or macOS with Codex configured, open **Settings → Extensions →
My extensions → Local providers**. Choose **Add provider…** and select
[`workroom.py`](workroom.py). Check the digest, choose **Enable…** and
select an empty disposable folder. Review the privileges below before
confirming. Choose **Open** to reach the board. Leave Zerus running
while the agents work. No separate controller process or built-in Teams
preview is required. See the [installation and stop procedure](../../docs/provider-sdk.md#install-a-session-provider).

To mix computers or agents, expand the disabled module and choose **Choose
agents and computers**. Set session 1 to worker A, session 2 to worker B
and session 3 to the reviewer. For example, choose Codex on a connected
Mac, Codex on this computer and Claude on this computer. Select a specific
reviewer account if needed. Enter the absolute path on the Mac and select
**Review and enable…**. Choose the local folder in the native picker.
For this example both paths must already expose the same files.

This example uses the desktop default of 128 operations. Three launches leave
enough room for 62 tasks without corrections, or 31 if each needs one
correction. With one final check of the whole batch, plan for at most 41
tasks without corrections or 25 with one correction each. Allow extra
time for the final pass.

Use a trusted operator supporting `provider.session/1`. Review the module
and pin its SHA-256. The package ID is `example.workroom`. Grant exactly
three distinct targets in this order.

1. Worker A, one ordinary launch slot.
2. Worker B, one ordinary launch slot.
3. Reviewer, one ordinary launch slot.

For a first run choose three sessions on one computer with access to
the same **empty disposable folder**. Give each task its own output files.
Ask later tasks to read earlier outputs and write a separate result.
Put those tasks in dependency order. A request to leave a folder empty
or remove other files conflicts with shared work. The module tells agents
to preserve other tasks' files. This is guidance, without OS enforcement.
The provider receives opaque handles. It cannot check that agents have
the same folder, enforce read-only review or restrict the agents' OS
permissions. A working directory alone gives no confinement. Never use
untrusted task text.

If your operator places the three sessions on different computers,
keep the same slot order. Use existing shared storage for assignments
that produce files. Every worker and the reviewer must see the relevant
outputs before checking them or starting dependent work. For checks on
fixed inputs, identical copies on each computer are sufficient. Matching
folder names alone do not share files. Workroom transfers only task
instructions and numeric results.

Allow three starts and two sends per task. Each return needs two more
sends. A budget of 15 operations covers three tasks with one return each.
Keep the operator and its approval active long enough for the sessions to
finish. Installation starts paused and needs no launches until you start
the team.

Open the page. Use **Add task** once for each line.

```text
Write the word ROSE to rose.txt
Write the word MINT to mint.txt
[1,2] Read rose.txt and mint.txt. Write their words in order on one line to pair.txt
```

Choose **Start or resume**. Inspect the two input files and check that
`pair.txt` contains `ROSE MINT`. The two earlier tasks must each pass
review before the third assignment can leave the queue. Each acceptance
records a decision at that moment. When the board is done, choose
**Recheck all outputs** to ask the reviewer to inspect everything again.
Verify the files independently when evidence of the actual change matters.

The visible board and member tabs follow progress automatically. Finish
editing and move focus out of the form to resume updates. If a command
has become stale, save any unsent text before choosing **Refresh**.

While a delivered assignment or review awaits a result, its task row can
show the operator's last observation of that session. Workroom hides
observations over two minutes old on refresh. Even if a session is idle
or has exited, the assignment keeps waiting for its own receipt.

## Manage work

| Action | Behavior |
| --- | --- |
| Add task | Enter one plain-text assignment. An optional prefix like `[1,2] ` requires acceptance of those earlier tasks. A running team can start new work immediately. |
| Edit queued task | Enter `3 [1,2] Write a summary in report.txt` to replace the entire third instruction and its dependencies. Issued instructions stay fixed. |
| Edit dependencies | Choose a queued task, add or remove prerequisites and preview the graph. The task text stays the same. |
| Choose newest or oldest ready task first | Switch the waiting order without changing the graph, roster or active assignments. Reviews and corrections keep priority. |
| Give a queued task to the other worker | Open the current worker's Workroom tab from the Sessions list. A member appears after their first explicit task result. A generic tab has no assignment controls. |
| Pause new assignments | Stop reserving work. Already reserved launches and messages can still go out. Disable the provider to end access. |
| Recheck all outputs | After all tasks pass, request one fresh read-only review per task. Adding tasks waits until the check ends. A failed check blocks that task and its dependents. It cannot issue a correction. |

The final pass is available once per completed batch size. Adding another
task and finishing it allows a new pass over the larger batch. Workroom
counts previously issued operations against its 128-operation check
budget and hides the action if the whole pass would exceed that limit.
With a custom operator, check the actual remaining grant and expiry
separately. A smaller grant may run out sooner.

Task numbers start at one. Odd tasks go to Worker A and even tasks to
Worker B by default. Up to four distinct earlier dependencies per task
keep the graph acyclic. The board holds 64 tasks and displays eight per
page. Only dependencies visible on the same page draw edges. Each row
lists all its prerequisites. A form accepts at most 96 Unicode characters
and the task text alone must fit 120 UTF-8 bytes.

### Change the graph with buttons

For the example above, you can enter the third assignment without the
`[1,2] ` prefix and add both links on the board.

1. Before starting the team, choose **Edit dependencies** and **Edit #3**.
   To edit a queued task later, first choose **Pause new assignments**
   and wait for outstanding results.
2. Choose **Require #1** and **Require #2**. Compare **Saved** with
   **Preview**. The graph shows the selected task and all its direct
   prerequisites, including those on other pages. Browse four choices
   at a time with **Earlier tasks** and **Later tasks**.
3. Choose **Save dependencies** to apply the changed links together or
   **Cancel** to keep the original graph. The board stays paused until
   you choose **Start or resume**.

Only queued tasks after the first can have their links edited. To drop
a link to the first task, choose **Remove #1**. You can remove a blocked
task from the prerequisites but cannot add it through
these buttons. A draft survives a refresh or restart. While it is open,
member tabs stay readable and reassignment waits. If another window
changes the draft, refresh to see its current revision before editing.

## Results and recovery

Workers return 1 for completion or 0 when blocked. Only a completion can
go to review. The reviewer returns 1 for acceptance or 0 for changes.
One return sends the task back to its original worker for correction
and another review. A second rejection, invalid result or blocked worker
holds the task and its dependents. Other independent tasks can continue.
Only the numeric decision crosses the result channel. Agents need a
shared location for evidence. Workroom has no automatic worker replacement
or feedback text channel.

Only `native_step` can request session operations. Poll `step` and `pump`
off the UI thread, with backoff. The report includes `status`, `revision`,
`completed`, `total`, `returns`, `pending` and `idle`. With `idle` true the
operator can wait for a control change. The board can be `blocked` with
a missing receipt still pending. Keep polling the original receipt.

Workroom journals a request before the first receipt query. After a
restart, even a missing receipt allows only another lookup. If the
interrupted process never reached the operator, preserve the installation
and inspect its audit. Never issue a replacement request on an uncertain
outcome. An explicit operator refusal stops new dispatch.

A page or member edit and its outcome commit together. The first final
check raises the SQLite user version to at least 2. Opening the dependency
editor raises it to 3, even if you later cancel. These versions prevent
older Workroom writers from ignoring drafts or interpreting a failed
final check as a request for corrections. A malformed draft stops
work until the state can be restored. The journal
retains all its entries and refuses new edits after 16,384 commands.
A partial loss of the database fails closed. Keep the whole installation
together, including the initialization marker. Follow the
[operator's retirement procedure](../../docs/provider-sessions.md#recovery-and-retirement)
when finished. Revocation does not stop the native agents.
