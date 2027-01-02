# Check several WhiteWh teams

## Desktop

Open **Local providers** and expand **Needs attention**. Each active team
can report up to eight items. A decision and a limit warning can appear
together. Check the package ID under the team name before choosing **Open**.
It selects that provider without sending a command. For a report, go to
**Workflow**, then **Waiting for you** to inspect the attempt. Only the
team's current controls can apply a decision.

When a Lead request reaches its wait limit, **Needs attention** shows
the count alongside any replies to review. This works
with installed teams and [connected Linux consoles](console.md#connect).
Their groups and notices stay separate even when two teams use the same ID.
Open **Workflow → Team operations → Lead inbox** to see which requests
are still queued, starting or running. **Waiting for you** shows the count
as well. In **Lead timers → Set wait limit**, choose 1 to 1440 minutes
(default 20), or 0 to turn off this notice. Time in the queue counts.
Pausing assignments freezes the clock. A working sample for the Lead's
delivered request suppresses the warning for up to two minutes. When the
sample expires the original age applies. A warning cannot establish
delivery or prove the Lead stopped. Reading it sends no message and
changes no approvals.

This list refreshes with session groups while the desktop is visible.
Busy or unavailable providers may have no entries. The extension sees its
own [operation ceiling](quota.md). A smaller host grant can run out sooner.
Check the operator's audit before diagnosing a stalled installation.
Older hosts and programs still show the individual provider pages.

## Remind the Lead after a deferral

Open **Workflow → Team operations → Lead inbox**. Open a yes or no
question that the Lead explicitly deferred with result 0. Choose
**Remind the Lead** and set the first delay. Ten minutes gives intervals
of 10, 20, 40 and 60 minutes. The first interval can be 1–60 whole minutes.
Each follow-up waits for another explicit deferral. Another inbox message
resets the delay. Four follow-ups is the maximum for that question.

To cover future questions instead, choose **Lead timers → Enable team
reminders** once. Choose 1 to 1440 minutes for the initial delay. Delays
above an hour stay fixed. Only questions submitted after this choice
qualify. Each must receive an explicit defer first. The scheduler selects
the oldest outstanding deferral and doubles the delay across the inbox,
up to an hour. A new message starts the interval over. The limit of four
follow-ups applies separately to each question. Stop the individual timer
before enabling the team setting, or use **Stop team reminders** before
arming an individual timer.

Each reminder is a new, read-only question in the same Lead chat. It
has a separate history entry and consumes one send and one inbox slot.
Open the original question for a link by number to its latest follow-up.
A yes or no answer ends the series. A missing or uncertain delivery
cannot trigger a reminder. No timer answers a permission prompt,
reopens a proposal, starts a new session or decides a task.

Keep the operator running, including after enabling a timer on a finished
plan. The team can show **Parked** during that wait. Gates, held work,
other assignments and exhausted budgets can delay or prevent a reminder.
The scheduler sends at most one when it resumes. Choose **Stop reminders**
on the original question to cancel. Pausing assignments in the team,
losing the Lead or migrating the checkpoint also ends the authorization.
Stopping just the scheduling process leaves the timer in place.
A message already reserved can still arrive. Once armed, the checkpoint
requires a program with reminder support even after cancellation. Older
programs cannot safely enforce the permission.

For a temporary [status file on a phone](phone-status.md), open the Linux
launcher. It uses this same queue.

## Source installations

Use the read-only queue on the Linux computer that holds the
[source operators](control.md). It checks only the folders you name. It
does not discover desktop installations, contact owners, run an installed
program, answer questions or change any team.

## Read a page

Set `DOCS` and `SHIP` to the absolute paths of two private operator folders.
Use short, non-sensitive labels. Run from the kit root.

```sh
tool=examples/whitewh/attention.py
python3 -IB "$tool" --operator "docs=$DOCS" --operator "ship=$SHIP"
python3 -IB "$tool" --operator "docs=$DOCS" --operator "ship=$SHIP" --json --limit 8
```

Name 1–16 distinct operators. Labels start with a letter and use up to 32
ASCII letters, digits, underscores or hyphens. The queue puts each team's
uncertain outcomes first, then takes one item per team in input order,
repeating until it fills the page. The default is 12 rows, with a maximum
of 40. Every page includes a summary for each operator.

When `nextOffset` is a number, repeat the same operator list and order
with that offset and the page's full `queueSha256`. For example, after
the first eight rows set `QUEUE_SHA256` to the value you just reviewed.

```sh
python3 -IB "$tool" --operator "docs=$DOCS" --operator "ship=$SHIP" \
  --json --limit 8 --offset 8 --expect "$QUEUE_SHA256"
```

Exit 0 means every requested operator could be read. Exit 1 still returns
the report, with an `unavailable` entry for each failed read. A busy team
can be read again after its current operation settles. Exit 2 means invalid
input or a changed queue. Start again at offset zero after a change.

## Resolve an item

For plan or phase approval, a retry, a resume or a decision on a ready Lead proposal, use
[the decision companion](decisions.md). The listing remains read-only.
While the lead is deciding whether to retry a returned task, the queue
suppresses the owner's retry action.

Suppose a row says `ship held task=3 phase=2 attempt=2 author=2 stage=review
outcome=failed`. Select the operator named `ship`. Compare its current
`generation` and `scopeSha256` with that team's JSON summary.

```sh
python3 -IB examples/whitewh/control.py status --operator "$SHIP"
python3 -IB examples/whitewh/control.py view --operator "$SHIP"
```

In the current view open task 3, confirm phase 2 and attempt 2, then read
**Attempts and evidence**. Slot 2 is the author. Inspect the failed review
and actual work before deciding on a correction. For any command use the
operator's fresh offer and follow [the command procedure](control.md#draft-approve-and-run).
The queue grants no authority.

| Row | Where to check |
| --- | --- |
| `plan` | Read [the complete initial Standard plan](decisions.md#release-a-plan-or-phase). One decision can release all its phases. |
| `draft` | Review just the numbered phase. Only a Standard draft without balancing can use this queue action. Free intake requires its own separate review. |
| `command`, `notification`, `delivery`, `missing`, `pending` | Look up the original private receipt. A pending reservation can be normal. Unknown delivery never authorizes replay. |
| `decide` | [Review the report](decisions.md#decide-on-a-report) and the original work. Accept the current step, request a correction or leave it waiting. |
| `owner`, `build`, `land`, `git_unknown` | Open **Waiting for you**. Inspect the [build](runner.md) or [Git decision](publication.md) for the exact attempt. Never repeat an uncertain branch update. |
| `inbox`, `delayed`, `recommendation` | Open the numbered **Lead inbox** request or **Designer**. Each `delayed` entry uses the team's wait limit. |
| `parked`, `budget` | Check the task's condition or **Team operations → Time budgets**. Budget time includes waiting for results and excludes session starts. |
| `question` | In that team's **Plan**, open the task and choose **Read question**. [Answer the member or decline](findings.md#ask-the-owner). The queue omits the text and cannot resume this wait. |

## Inspect local build prerequisites

For one active **Build** on the current page, add the operator label, a
reviewed [recipe](tools.md) and its lowercase SHA-256. For example, with
the same `tool`, `DOCS` and `SHIP` variables used above, run

```sh
python3 -IB "$tool" --operator "docs=$DOCS" --operator "ship=$SHIP" \
  --tools ship "$RECIPE" "$RECIPE_SHA256" --json
```

Look at `toolCheck` for the step numbers, missing tools and suggested
actions. The check covers the entire recipe on this Linux computer.
It uses the generation, revision, task and attempt from the displayed page.
It cannot install tools, start a build or change an approval. A different
page, a changed gate or a stale digest needs a new check. The advisory
result sits outside `queueSha256`. Exit 1 also indicates blocked tools
when this option is present. Exit 2 means the check could not complete.

## Limits

The queue checks private paths, the saved coordinator binding, program
digest and this kit's supported programs, including generated rosters.
Each read takes a short, nonblocking shared lease and checks the active
SQLite files for changes. A different kit, incomplete migration, active
journal or inconsistent checkpoint can make a team unavailable. Never
remove a sidecar to force a read.

The digest covers the reported identities, revisions and ordered items.
Teams are sampled individually. Refresh for new decisions. A clear queue
does not prove a session is idle. Titles, messages, credentials, raw
failure text, wait tokens and gate tickets stay out of the report.
The [fork's owner queue](https://github.com/WhiteWh/zerus/blob/cefaef467a2131980cadfed8ef52fb7985e4953a/src/state/teams/owner_queue.rs)
also handles native questions. Answer those directly in the original
session. This tool cannot observe or defer them.
