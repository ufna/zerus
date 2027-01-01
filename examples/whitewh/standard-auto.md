# Auto-accept Standard drafts

Standard teams start with automatic approval off. You can [approve the
initial plan once](new-team.md#review-a-complete-plan), approve individual
phases, or let WhiteWh release submitted drafts as they become ready.
The [Free mode switch](operator.md#auto-accept-new-drafts-in-free-mode)
is separate.

1. In **Plan**, review the tasks, acceptance criteria, assignments, possible
   balancing moves and checks. Confirm the selected accounts and folders
   have the right access. Build, Command and Land require the
   [source operator](control.md).
2. Open **Phases → Standard auto-accept drafts**. Check the phase numbers
   marked **Included**. To keep one manual, select it in **Phases** and
   choose **Hold draft for manual review** before enabling Auto. A held
   draft stays manual even if you turn Auto off and on.
3. Choose **Enable Standard auto-accept drafts** and enter `standard`.
   This covers the included drafts and later phases you submit here in
   this team. You can also enable it on an empty Standard phase.
   The next scheduler step may start work immediately.

## Extend a plan

Use **Phases → Add phase**. Edit the draft normally. When you have one
task left to add, open **Phases → Standard auto-accept drafts** and choose
**Add final task for Auto**. Check the worker and pipeline, then enter the
task, for example `[1,2] Combine both examples`. This submits the whole
selected phase. Ordinary task additions, session steps, template copies,
Designer edits and Lead proposals never submit a phase. For an already
complete draft you can still use **Approve and run**.

Auto checks each submitted phase in order. A parallel phase needs approval
of earlier phases. A barrier also waits until their tasks finish. Within
a released phase, independent tasks can start while others wait for
dependencies, outputs or workers. The usual reviews and separate gates
still apply. WhiteWh checks the remaining first-pass operation budget
again before every release. A new route or capacity failure returns the
draft to manual review. Check **Workflow → Waiting for you** and **Plan**.

## Withdraw approval

**Hold draft for manual review** withdraws one pending submission.
Editing a submitted draft also withdraws that submission. **Turn off
Standard auto-accept** withdraws all pending submissions. Already released
work keeps its approval. Use **Pause assignments** to stop new handouts.

Pausing, switching to Free, changing the team name, goal, roles, member
availability, default routing, pipeline catalog, attempt limit or time
budget policy retires the switch. Restoring settings does not reactivate
it. A restart of the same installation keeps the switch. Index migration
in either direction retires it. Holding a draft or enabling Auto advances
the checkpoint to 2201 or 2202, or 2301 or 2302 with checker findings.

See the [public page and isolated worker tests](test_standard_auto.py).
