# Delegate a group of tasks

A sub-team has a lead, workers, a plan and an explicit report to its
parent. They all use the same installation, roster, session permissions
and operation budget. The lead is the member assigned to the parent
task. It decides each child's Lead stage and summarizes the accepted
children in its own session. The parent still follows its own pipeline.

## Example with four slots

1. Add two draft tasks. Open each one and choose **Assign work** with
   slot 3. If the task has several controls, look under **Task settings
   → Choose members and roles**. Choose **Change pipeline** and enter `check`. Each child now
   has an implementation and a Lead decision. Use `code` when you also
   want Review and Test before the decision.
2. Add `[1,2] Summarize the two changes`. Give this parent task to slot 2
   with the `docs` pipeline. Slot 4 will review the summary. Slot 1 is
   still the team lead.
3. On task 3 choose **Task settings → Choose members and roles →
   Sub-team**. Check the names and assignments. Choose **Route child
   decisions to slot 2** and enter `1,2`. Inspect the proposed group. You
   can restore draft routes while keeping the tasks and dependencies.
4. To pass written results in a team with [written answers](findings.md),
   choose **Preview workflow → Require and share answer** for both
   children and the parent. On the parent also choose **Share dependency
   results** and confirm slot 2. Check the [message limits](predecessors.md).
5. Approve the phase. The children can now start. Their Lead decisions
   go to slot 2. A negative decision follows the child's correction
   policy. The summary waits until both children have been accepted.
6. Open **Sub-team** on a released task to see
   progress, including the lead of each child. Read the actual summary
   in the assigned session. The scheduler records a numeric result
   and never decides acceptance from the text of that summary.

## Assignment and recovery

Choose up to eight earlier direct dependencies in one draft phase.
Each child belongs to one group and must have a Lead stage. An explicit
Lead route must match the new lead. A pool restriction still applies.
Use another worker for each child and keep the parent's independent
checks separate from current and previous authors. Clear conflicting
assignments before grouping. Linked tasks stay on their chosen slots
during automatic balancing. Saving a phase as a template preserves the
links with new task numbers.

If a confirmed refusal marks the lead unavailable, open **Sub-team**.
You can explicitly appoint another eligible slot once pending requests
and gates have settled. The change covers unfinished decisions and
the parent summary. Earlier verdicts retain their original assignments.
A held task needs an explicit new attempt. Its [output locks](outputs.md)
stay in place. A missing receipt never authorizes sending again.
If the unavailable lead was also the tester or reviewer of another
unstarted child, open that child's **Task settings → Set stage slots**
and move the affected check to an eligible member first.

One approval releases the whole group. Nested groups, separate child
approvals and transferring membership to a different installation are
outside this workflow. By default the parent sees task numbers. With
sharing enabled, its Work instruction also includes the accepted child
answers. In the [four-slot example](test_predecessors.py), slot 2 gets
the corrected answer and the second child's answer. Slot 4 gets the
parent summary alone. Full conversations and working files stay in place.
Arrange access to the shared work before approval.
