# WhiteWh rosters and team operations

The supplied [provider](whitewh.py) uses four slots. For a larger team or
a single worker, generate the reviewed Python file with [configure.py](configure.py).
This example has one Lead, four workers and one Reviewer.

```sh
python3 -B examples/whitewh/configure.py --slots 6
python3 -B examples/whitewh/configure.py --slots 6 \
  --output "$HOME/whitewh-six.py" --expect REVIEWED_SHA256
```

Inspect the source and first command's output before replacing
`REVIEWED_SHA256` with that program digest. The second command creates a new
file. Install that file using the [desktop approval flow](README.md).

## Match slots to accounts

Choose **3 to 16 slots** before installation. The manifest count and
`TARGET_COUNT` must agree. Each target has exactly one slot. Assign the
agent, registered account, computer and folder to each destination during
approval. Choose an existing session there if you want to continue it. Check
the identity, working folder and access of every session before approval.
One computer may need an updated owner to support more than eight targets.

| Slot | Six-slot example | Default work |
| --- | --- | --- |
| 1 | Lead | Inbox, Designer advice and final Lead checks |
| 2 through the penultimate slot | Workers A through D | New tasks in rotation |
| Last | Reviewer | Independent review |

Slots are permanent for this installation. A label, role or task assignment
cannot change accounts. The provider only receives ordered target IDs and
session handles. Sessions are acquired on first use and appear as team members
after a confirmed numeric reply. Use a fresh installation for a different
count or different approvals.

The [source kit](models.md) can restrict one task or check to approved
models within a role. Do this after selecting roles and before releasing
the phase. Check **Choose members and roles** for the remaining slots.

## Route work by role

Open **Designer → Members and roles**. A slot label identifies one session.
Use **Set slot label** with `2 Editor` to change it. **Set role members**
defines a reusable list of interchangeable slots. Try these commands for the
six-slot example.

| Input | Meaning |
| --- | --- |
| `writing 2,3` | Give earlier preference to slot 2 when queues tie. |
| `checks 6,5` | Prefer the Reviewer, with worker D available for checks. |
| `writing -` | Remove an unused role after clearing its default. |

Use up to eight roles. Names begin with a lowercase letter and have up to
16 lowercase letters, digits or hyphens. A role referenced by unfinished work
stays fixed. Set **Default worker role** to `writing` for new jobs or enter
`-` to return to rotating all workers. A named role chooses among its worker
slots using unfinished estimated work plus one minute per remaining assigned
check as a scheduling weight. The Lead and Reviewer can perform explicitly
assigned work or single-session steps.

Open a task and choose **Task settings → Choose members and roles**.

* **Assign by role** sets a draft or held task's worker role. **Assign work**
  pins a specific slot and replaces its worker role.
* **Route a check** accepts `review checks`, `test 4`, `lead 1` or
  `review -` to clear that override. A named check resolves to a specific
  independent slot. **Set stage slots** on the settings page replaces all
  three overrides in review, test, Lead order. Zero restores a default.
* **Preview workflow** on the task shows the actual route before approval.
  The `check` pipeline asks the Lead to decide. The explicit `none` pipeline
  accepts a successful work result without additional checks.

By default the next worker in rotation tests a worker's changes. With three
slots the Reviewer can also test. Review, Test and Lead cannot use any current
or earlier author of the same task. After a return, move an invalid check to
an independent slot before reassigning or retrying. A previous author can
still perform an intentional `verify` self-check as the current worker.
The history keeps each attempt's actual slot. If an older installation has
an unsafe check in flight, its receipt is recorded and the task is held.

## Choose when work can move

Assignments stay fixed by default. In a draft phase choose **Allow either
worker** on a four-slot team or **Balance compatible workers** on a larger
team only when their folders and access are interchangeable. A named job
stays within its role. Unrestricted jobs can use any worker. The scheduler
prefers ready work on its assigned worker and may move an urgent task first.

For a single released task use **Task settings → Choose members and roles
→ Rebalance this task**. Enter the alternative slot shown. The control
appears when the selected worker has a delivered job in progress and an
eligible bound worker has no outstanding team request. The owner still checks
native availability. This pins the selected alternative even when phase
balancing is off.

Both operations require a ready task before its first reservation. They
preserve the planned checks by default and never start a replacement session.
Explicitly assigned work, session steps, copied template assignments and
corrections stay put. Automatic balancing also skips pinned check routes.
An uncertain delivery cannot authorize a move. Once a held attempt has a
settled outcome, a person can select a different worker and authorize a new
attempt.

For a draft `code` task in a balanced phase, **Preview workflow** can
offer a specific Work and Test exchange. For example, with Work on slot 2
and Test on slot 3, allow Work on 3 and Test on 2 if 2 is busy. Review
and Lead stay fixed. Both slots must qualify for both assignments. The
exchange requires a delivered job on 2 and a bound slot 3 with no pending
work. The scheduler records both roles with the first Work reservation.
Test waits for slot 2 even if another member is idle. Pinning a route
clears the choice. Only use this when both workers have equivalent access.
If a member's session changes, the exchange stays pending while that
slot is unavailable. Inspect the original session before resuming the
slot. Only new assignments can use it. The refused attempt stays held.
Changing the roles or routing during the outage can still retire the
exchange.

For a submitted assignment whose worker cannot report, you can
[close the original reply and choose a successor](recovery.md).

## Choose a standby before release

Open a draft task, then **Task settings → Choose members and roles → Set
standby worker**. Enter one of the eligible worker slot numbers, or `-`
to clear the choice. Check that the selected account can work on the same
inputs in its own approved folder. The provider cannot copy live edits or
grant access. Assigning a worker or role again clears the choice.

The standby must preserve the worker role and every independent check.
Choose between a standby and dynamic balancing, member deferral, sub-team
delegation, a self-check, a shared-edit baseline or Lead escalation for
this task. Check the draft again after changing a pipeline. Templates do
not copy standby choices.

* If the first launch is definitively refused, the alternate can start
  without spending a work attempt. The refused launch still costs an operation.
* If the session operator directly rejects the first work request before
  accepting it, the first attempt stays held in history. A second attempt
  on the alternate needs room in the task's attempt limit. The alternate
  receives the original work instructions.
* A busy worker, an uncertain result or a later refusal on a send receipt
  never triggers a switch. A stale receipt can follow actual delivery.
  Delivery ends a standard standby. For explicitly repeatable inspections
  you can [preapprove one new attempt after a verified exit](recovery.md#allow-a-read-only-retry).
  The provider never tries a second alternate automatically.

The draft estimate includes the standby launch and, where allowed, a new
first assignment. **Standby activated** on the task shows the two slots.
Setting a standby selects checkpoint level 601 or 602. Clearing it preserves
this level so earlier programs cannot misinterpret the history.

## Delegate the next choice

Open the phase and choose **Workflow → Board and layers → Lead scheduling**.
Select a limit from one to eight requests and choose **Let the Lead choose**.
The Lead sees the numbers and titles of up to four ready ordinary tasks
in that phase. Its number selects the next task. Zero keeps normal order.
The task set, checks, slots and approval rules remain in force. Urgent work
and independent checks can still run. Allow room in the operation budget
for the Lead session and each request beyond the ordinary pass estimate.

The scheduler waits at most two minutes per choice and ignores changed or
stale proposals. Open **Lead inbox** for the outcome. **Return to normal
order**, a pause or an error ends the delegation. A delivered consultation
can still receive its original reply. Releasing another phase gives it no
such permission. This choice raises the checkpoint to 1201 or 1202, or
1301 or 1302 for an installation with review notes.

## Operate a queue

Open **Workflow → Team operations** for these controls.

* **Add urgent draft task** queues work for phase approval. In an open Free
  phase, **Add and approve urgent task** approves the new job immediately.
  Prefix a job with `[1,2]` to wait for those tasks. **Change priority**
  accepts `5 urgent` or `5 normal` before the first reservation. Urgency
  advances ready work ahead of ordinary jobs. It cannot interrupt work,
  skip checks or bypass pause, barriers, prerequisites or output locks.
* **Lead inbox** sends a question, task idea or request for advice to
  slot 1. This explicitly requests a Lead turn even when the team is still
  drafting. Each message uses a session send and may need a first start.
  Paused teams wait for resume. The inbox retains up to 32 requests.
* **Member time budgets** accepts `2 45` for a 45-minute limit on slot 2
  or `2 0` to clear it. Time accumulates across sends from reservation to
  result, including waiting and current work. Starts are excluded. At the
  limit, **Notify the Lead** queues one notice for the selected slot. A
  different limit enables another notice. Use [`2 45 auto`](budget.md)
  to request the notice automatically. Time budgets are advisory.

Open a numbered request in **Lead inbox** to read the exact message and
reply. The Lead can answer yes or no, recommend a pipeline for a draft,
recommend a new attempt on held work, or propose a normal or urgent addition
to a draft, an open Free phase or a running Standard phase.
A request reaching the [Lead wait limit](attention.md) shows a warning.
Replies are numeric. Declining a proposal records the
reason locally. A draft still needs phase approval. An open Free phase can
also use [automatic approval](operator.md#auto-accept-new-drafts-in-free-mode).

For a running Standard phase, select it in **Phases** and use **Send a task
idea** in **Lead inbox**. Check the dependencies, priority, worker and route.
**Add and approve** releases only that task, even with Standard auto-accept on.
It can start immediately. A pending proposal expires when the phase finishes.
Changes to the plan, route or remaining budget can also invalidate it. Urgent
child phases stay fixed.

**Workflow → Waiting for you** shows inbox counts alongside gates, drafts
and held jobs. **Board and layers → Hide finished** filters completed work
without changing dependencies or history. Profile and member lists show
eight slots per page.

## Compatibility and checks

An unmodified four-slot plan keeps the original checkpoint levels 1 and 2.
Different counts, imported history, role and operations pages, new role
policies and changes of an earlier author use levels 101 and 102. The extra
100 prevents older fixed-slot programs from operating on features they
cannot enforce. Use the same slot count and original approvals for updates.
Index migrations preserve that guard and all outstanding requests. Never
edit the checkpoint version to force an older program to open it.

The provider keeps one unresolved operation per slot. Each step makes at
most four calls, with at most one new start or send. Larger teams rotate
receipt checks across busy slots. A missing reserved receipt blocks new
work. Use the [operator recovery procedure](../../docs/provider-sessions.md#recovery-and-retirement).

Run the isolated tests from the repository root.

```sh
python3 -B -m unittest discover -s examples/whitewh -p 'test_roster.py'
python3 -B -m unittest discover -s examples/whitewh -p 'test_operations.py'
```

On Linux set `ZERUS_TEST_BWRAP=1` to include the 16-slot operator test. It
uses synthetic approvals, real SessionViews and one private reservation.
No native session starts.
