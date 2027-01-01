# WhiteWh offline Designer

Use the graph to follow a dependency across phases, find a held task, or
rework a draft before approval. The optional [Designer](designer.py) exports
one self-contained HTML file. The file works offline in a current desktop
browser. It contains the plan, stage history and estimates, so keep it and
downloaded proposals in a private folder.

Install only [whitewh.py](whitewh.py) as a provider. Run the companion from
a trusted source checkout on the computer with the **source operator**.
It needs Python 3.9 or later and the normal
[session provider isolation runtime](../../docs/provider-sessions.md).
The operator installation must be active, with the same reviewed provider
bytes. No operator loop, session, model, web server, browser extension or
third-party JavaScript is needed to edit a saved graph. Desktop-managed
installations have their own approval and registry. Use the built-in
[provider views](README.md#run-a-first-phase) there.

## Export a plan

1. Return to the WhiteWh **Plan** page. Close other provider views and
   suspend the source operator's tick loop during export. The current
   phase is selected again on success. Its visible page can change.
2. Set `OPERATOR` to the canonical absolute path of the approved private
   source-operator directory. Set `GRAPH` to a new file ending in
   `.html` in your private output directory. From the repository root run

   ```sh
   python3 -IB examples/whitewh/designer.py export \
     --operator "$OPERATOR" --output "$GRAPH"
   ```

3. Open that file in your browser. The graph reflects the revision shown
   at the top. You can resume the operator now. If the plan advances you
   will need a fresh export before submitting edits.

For the **Builds** tab, add `--measurements` to the export command. This
includes the latest 64 measured requests, their activation IDs, run modes
and bounded suite results, budgets, durations and attempts. Commands and
logs stay out of the export. Earlier activations are labelled separately
and have no link to the current plan. The flag is optional for timing,
draft editing and review.

**Export changes the navigation state.** The public display API provides
one page at a time. The companion follows the same navigation controls as
the operator. It visits each task by number, reads its direct prerequisites
and walks the history pages. Navigation advances the provider revision,
retires old forms and consumes entries from the provider's 16,384-decision
limit. There is no background polling. Reserve exports for actual reviews.

## Find an answer offline

Open **Help** or press **?** outside an editor. The field guide opens in
Russian for a Russian browser locale and English otherwise. Switch between
**EN** and **RU** on the same chapter. The Russian edition keeps the
English names of the controls you need to find. Both editions travel
inside the exported HTML file.

Search for a word or phrase such as `standby` or `unknown delivery`.
The guide searches its own text. It never searches the plan, stores a
preference on disk or sends a query. Use **Chapters** on a narrow screen.
In search, press **↑** or **↓** to select a result and **Enter** to read
it. Outside search, use **←** and **→** to turn pages and **/** to search
again. Clear the query to restore all chapters. **Esc** closes the guide.

The five recipes cover Git worktrees, a shared game folder, independent
review of documents, Free intake and a release with a local Git update.
Other chapters explain approvals, roles, waits, returns, uncertain delivery,
timing and builds. Steps that mention live WhiteWh or a source operator
take place outside this file. Reading the guide leaves local edits intact.

## Read and edit the graph

- Columns show dependency waves. Each lane belongs to the task's work
  owner. Select a card for its full title, route, acceptance, output lock,
  findings, attempts and next tasks. The numbered links in task details
  help trace overlapping lines in dense plans. Search by title or number
  and press Enter to jump. Use the percentage control to fit the graph.
- Solid lines are explicit dependencies. The amber path uses planned
  minutes and includes phase barriers. A dashed amber edge marks an
  implied wait across a barrier. Actual completion can take longer due to
  limited workers, output locks, approvals, retries and checks. **Workload**
  compares work estimates by owner with completed stages and elapsed
  time, including waiting, from the source snapshot.
- Choose **Add task** to append to an existing draft phase. New jobs
  appear as **Unassigned** until the team applies its default pipeline
  and worker role on import. Export again to inspect the assignments.
  On a draft card, change its title, minutes or prerequisite checkboxes,
  then choose **Update draft** before switching cards. Select at most
  eight earlier tasks from the same or earlier phases. **Undo** restores
  the last local change. Released work is read-only.
- **Review changes** shows the proposed differences. **Download JSON**
  saves a proposal. Closing the page discards the in-memory edits and
  leaves the original HTML unchanged. A proposal can contain instructions
  that an agent would receive later. Review every field before import.

## Find where time went

### On the desktop

Open **Workflow** → **Profile** to see the estimated critical path and the
member totals. Plans follow the current work owner. Elapsed time stays with
the slot that handled each stage, including checks and waits.

Choose **Compare task estimates** on any member page. Use **Next** and
**Previous** to browse seven tasks at a time in task number order across
all phases. **Open task** leads to the full assignment and, for released
tasks, the attempt history. **Back to member profile** returns to the slots.

Each estimate covers Work. Recorded seconds run from reservation to result
and include waits within that interval. Work includes earlier attempts.
Checks and gates have separate totals. Pending stages have no duration yet.
A dash means there is no valid finished measurement. A measured zero
appears as **0s**. If a clock runs backwards, that span is unavailable.
The comparison shows seconds over or under the estimate only for accepted
tasks with complete timing. Missing final stages or overlapping stages
on the same task leave the difference blank.

### In the offline Designer

Turn on **Heat** in **Graph**. Cards show elapsed Work across attempts.
The scale runs from zero to the longest Work total in the whole snapshot.
Warmer cards took longer. Dots still show task state and the critical
path still uses estimates.

Open **Time** to compare phases. Each planned critical path starts inside
its phase. The Graph still accounts for earlier dependencies and barriers.
**Work on path** sums recorded Work on those same tasks once they are
accepted. **Measured path** finds the longest chain by finished stage time
including checks and gates. It can follow different tasks. It requires a
complete set of accepted tasks with recorded spans.

Select a phase to inspect both paths. Open a member to follow their stages
and jump to a task. Estimates use the current work owner. Recorded time
stays with the slot that handled each attempt. The timeline aligns slots
by seconds from the first recorded stage in that phase. No absolute
timestamps are added. **No recorded stage** totals the gaps between stages
after merging overlaps. The gaps can include work outside this phase. The
timeline and gaps require complete data. No idle cause is inferred.

Rank tasks by Work, time over estimate, checks, gates, rework or longest
single stage. Search by title or number to narrow the task rows and totals.
The phase comparison always covers whole phases. An amber bar means Work
exceeded its estimate. Rework is the Work from earlier attempts on a
retried task and is already included
in Work. Select a row to compare each stage with the longest stage on
that task and see its attempt, role and outcome.

Elapsed times include waits. Only finished spans contribute to the sums.
Pending stages appear separately. A dash means no measurement applies or
was recorded. A measured zero appears as **0s**. Tasks can overlap, so
their totals can exceed the time since the phase started. These figures
do not estimate token use.

## Review and apply

Set `CHANGES` to the downloaded JSON file. The review runs offline and
prints the proposal and its digest. It checks structure, bounds and the
provider release. Only the subsequent operator check can verify current
task identity and whether each phase is still editable.

```sh
python3 -IB examples/whitewh/designer.py review --changes "$CHANGES"
```

Review the project, generation, revision, original values and proposed
changes. Set `APPROVAL` to the displayed SHA-256 only after that review.
With the same operator back on **Plan** and the tick loop suspended, run

```sh
python3 -IB examples/whitewh/designer.py apply \
  --operator "$OPERATOR" --changes "$CHANGES" --approve "$APPROVAL"
```

Import checks the exact approved proposal, installation and revision,
reads every affected baseline and validates the whole batch before the
first task change. Every edit uses a one-use display ticket. The provider
and operator record each decision. Inspect the result in WhiteWh before
resuming the operator. Approving a phase remains a separate decision
in WhiteWh.

**Import is a sequence of commands.** A concurrent edit, interrupted
request or exhausted decision budget can leave earlier edits committed.
On failure inspect the operator audit and plan. Resolve any unknown
command by its original outcome, then export again and review remaining
changes. Never replay a proposal to settle uncertainty.

## Implementation and checks

The trusted companion opens the existing operator with `Host`, checks its
public installation metadata and uses `SessionViews.request` for views,
navigation, draft edits and outcome lookup. During export it reads stage
timings from the provider checkpoint in a read-only transaction under
the operator lease. The revision and task identities must match the plan.
The companion never pumps effects, approves a phase or supplies a build
verdict. The browser has no command connection and exports no session
handles, tickets or credentials. Its renderer uses text nodes for task
data and has a content security policy that blocks network resources.
See [designer.html](designer.html), [designer.css](designer.css) and
[designer.js](designer.js) for the embedded renderer. Both Designer and
New team embed [guidebook.html](guidebook.html), [guidebook.js](guidebook.js)
and [guidebook.css](guidebook.css).

Run the suite from the repository root. The Linux opt-in exercises the
real isolated display worker with a simulated owner grant and checks
that the session effect log stays empty.

```sh
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover \
  -s examples/whitewh -p test_designer.py -v
```
