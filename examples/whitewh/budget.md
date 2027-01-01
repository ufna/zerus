# Notify the Lead when a slot reaches its time budget

Open **Workflow → Team operations → Member time budgets** and select
**Set a time budget**. Use the slot number shown alongside the member's role.

| Entry | What you authorize |
| --- | --- |
| `2 45` | Track slot 2 for 45 minutes. Keep notification manual or switch back to manual. |
| `2 45 auto` | Also request one read-only message to the Lead when slot 2 reaches 45 minutes. This can start slot 1. |
| `2 0` | Clear the limit on slot 2. |

Use 1 to 1440 whole minutes. Existing budgets stay manual. **Notify the
Lead** remains available for a reached limit with room for a request.
Either path uses the same notice. Switching modes at the same limit
preserves the request number. Changing or clearing a limit cannot withdraw
a request that is already queued. A different limit or a fresh budget
after clearing allows a new notice.

WhiteWh totals the slot's time across the installation, including current
sends and time waiting for results. Each send counts from reservation to
result. Session starts are excluded. This measures cumulative slot time,
independently of task estimates or any individual background process.
A newly configured limit can already be reached. A budget never stops a
task, changes its verdict or authorizes another attempt.

## When the message goes out

The scheduler checks on each step. Opening the page only shows elapsed
time. A parked or stopped installation has no separate budget timer.
The next scheduler step checks the threshold again. Keep the operator
running to receive alerts during work.

* Assignments and explicit Lead requests take priority. The automatic
  message can run alongside confirmed worker activity. It waits during
  pause, a hold, an unresolved delivery or a gate, and while released work
  still needs a gate or slot 1. Resume assignments after a pause.
* Multiple due slots take turns in slot order. Each request uses one of
  32 inbox entries, one send and, if needed, a Lead start. WhiteWh keeps
  room for one pass through the selected draft and unfinished releases
  within the [operation limit](quota.md). Retries and future additions may need more.
  A full inbox, unavailable Lead or insufficient capacity can leave a
  limit marked **Reached** without a request. A smaller operator grant
  can also refuse the request.
* Open **Team operations → Lead inbox** to check the numbered request.
  The Lead can acknowledge it with `1` or defer with `0`. A refusal or
  invalid answer also consumes the notice. The reply never approves work.

## Restart and rollback

WhiteWh records the request number together with its first reservation
before contacting the operator. Resume with the same installation. Unknown
delivery waits for the original receipt. A missing reserved receipt blocks
dispatch for [operator inspection](../../docs/provider-sessions.md#recovery-and-retirement).
Never recreate a budget to retry an uncertain message.

Enabling automatic notice advances the checkpoint to 701 or 702. Index
upgrade and rollback preserve this guard and the request history, even
after you turn the option off. Keep a matching provider and source tools.
