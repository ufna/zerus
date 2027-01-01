# Choose what the Lead can decide

By default, reaching the automatic attempt limit holds the task for you.
To delegate one decision, open a **draft** task and choose **Task settings →
Set attempt limit**. Enter `2 lead` to allow two ordinary attempts and one
possible correction. Use any number from 1 to 5. Enter the number alone to
restore the ordinary hold. Check the **Lead retry** label on the plan before
approving the phase.

This choice applies to that task only. The catalog default, templates, Free
intake and other tasks receive no new authority. The ordinary **Ask about a
task** inbox action still needs your approval.

On the built-in **docs** and **code** routes, **2 decide** also lets the
Lead accept the specific returned agent check. This sends the findings to
slot 1, including quoted reviewer notes when enabled. The Lead can answer
**8** to accept that stage. Its failed verdict stays in history. All
remaining checks still run, including Test and Lead on a returned code
review. If the full request does not fit, the task stays held.

Only choose this when you accept an override. A commit pin, file baseline,
shared answer, sub-team, altered route or non-independent check rules it
out. No measured build, Command, Land or personal decision can be waived.
Turning this on requires checkpoint 2201/2202 or newer. A reply received
after a pause cannot revive an earlier delegation.

## What happens at the limit

When every attempt ended in an independent Review or Test return, slot 1
receives a read-only Lead inbox request. It includes the task, acceptance
criteria and the findings in attempt order. The Lead replies with one number.

* **1** gives the same author one more attempt, starting at Work with the
  latest finding. Each required stage must run again, including any manual
  decision, build, Lead verdict and Land confirmation. No earlier evidence
  satisfies the new attempt.
* **0** leaves the task held. A refusal, invalid reply or changed scope also
  leaves it held. Open **Workflow → Team operations → Lead inbox** to check
  the decision, then open the task to inspect its history.

The extra attempt cannot trigger another escalation. A person can still
authorize later attempts within the existing ten-attempt ceiling. A blocked
stage, manual restart, self-check, gate failure, Lead rejection or attempt
with a file baseline never qualifies as an independent review return.
The Lead must be available, must match the Lead route and cannot have
authored the task or issued any of these returns.

## Limits and recovery

The request consumes one of the 32 inbox entries, one send and, if needed,
one session start. WhiteWh also checks that a full correction fits the
remaining [installation budget](quota.md) with the other releases.
Insufficient capacity leaves the task held. The task retains its output lock.

While the decision is pending, the task shows **Awaiting Lead**. Pause
assignments to withdraw a pending delegation. Resuming cannot restore it.
Changes to the task, phase, role definitions, catalog or direct prerequisites
also withdraw the pending choice. An already authorized correction follows
ordinary pause and resume rules.

After an interruption, continue with the same installation. WhiteWh checks
the original inbox request and receipt. Unconfirmed delivery prevents
reassignment and retry until resolved. A missing reserved receipt blocks
dispatch for operator inspection. Never resend an uncertain request.

Enabling the option advances the checkpoint to 501 or 502. Use a matching
provider and source companions, even if you later clear the option.
