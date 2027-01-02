# Run tools on a WhiteWh team

## Use tools with an installed team

For a team in **Local providers** on Linux or macOS, keep that installation and the
matching maintainer kit. Both the default `whitewh.teams` and
[named teams](new-team.md#keep-several-teams-in-the-desktop) can use these tools.
The kit runs with your own OS
rights. Use it only from a trusted
source outside projects and agent folders. The attachment enables gate
selection. Each actual build, command or Git change has a separate review.
The desktop stays in charge of sessions. Do not start a second scheduler.

### Use Companion tools in Zerus

1. Extract the trusted ZIP and keep the `whitewh-teams` directory intact.
   Open the active team on the providers page. Under **Companion tools**,
   choose **Connect kit…** and select **SHA256SUMS** at the top of that
   directory. Verify the source independently. The checksums detect
   changes but cannot identify the author.
2. Check the team ID, program digest, kit location and tool version.
   Choose **Trust this version** only if you trust this kit to run with
   your account permissions. Zerus remembers this version for the selected
   installation. A named team uses its own ID automatically.
3. Give Zerus time to initialize a newly enabled team. Before approving
   the phase, select **Attach tools** and choose **Review action…**.
   Check the installation, attempt number and expiry. Choose
   **Apply this action** on the final review page. A team already attached
   with the terminal uses the same journal and can skip this step.
4. Approve the phase. When **Workflow → Waiting for you** names a stage,
   select its action below. Choose **Review action…** and use the system
   pickers for the checkout and files. Leave the commit blank to resolve
   `HEAD`, or supply a full lowercase Git object ID. Review the resolved
   commit, task and attempt before applying. A changed proposal requires
   fresh review.

| Action | What to check |
| --- | --- |
| **Run Build** | Read the [recipe](runner.md) and check its digest, suite names, retries and limits. All suites run by default. Linux also supports [affected suites](#run-affected-suites-on-linux). To release quarantine, fix the failure first and select **Recheck quarantined suites with zero retries** on a new Build attempt. |
| **Run build series** | Review [two to four exact attempts](#approve-a-build-series) on one committed revision. |
| **Run Command** | Read the committed script and [policy](command-stage.md). Verify the script path, output digest, exit decisions and limits. |
| **Update local branch** | For [Land](publication.md), verify the measured commit, Build evidence and previous tip. Enter the full local ref such as `refs/heads/integration`. The branch must be free of checkouts. For a [two-parent candidate](#update-a-local-branch-after-a-merge), supply the original feature commit as well. Select **Pre-update check policy** to require an additional script. The operation never pushes. |

If **Attach tools** was interrupted, choose **Recover attachment** on
the same team. Review the original attachment attempt and confirm the
lookup. It needs no task number and never sends another request. If
the lookup itself is interrupted, review **Recover attachment** again.
A confirmed result releases the waiting team. If the attachment did
not take effect, review **Attach tools** separately for the next attempt.

After an interrupted stage, choose **Check status** for the original stage,
task and attempt. This reads the journal without applying a decision.
Use **Recover result** to look up a notification or report a saved
result. Recovery never repeats a build, script or Git write. **Cancel
Land** can return a pending candidate for correction. An unknown Git
outcome requires manual inspection of the branch and history. Never
repeat that update. See [recovery details](#recover-a-tool-result).

**Disconnect** removes the desktop's trust in the kit for this team.
The installation, stage history and any actions already started remain.
To use a different kit version, disconnect and review the new version.
Keep the original kit while resolving outstanding actions. The desktop
and terminal can inspect the same attempt. Each uses its own review
and confirmation.

### Run affected suites on Linux

For a single **Run Build**, leave **Base commit ID** blank to run all
suites. To run only suites mapped to changes, enter the full lowercase
commit ID of the last verified ancestor. Choose it independently. A
newer base can omit changes that still need testing.

The runner builds the entire committed snapshot at the selected checkout's
`HEAD` from scratch. It maps each changed path since the base to the
[recipe](runner.md) and runs the union of those suites. Check **Base
commit**, **Commit**, **Changed paths** (the count), **Skipped suites**
and each selected suite before approving. Numbers match the recipe even
when earlier suites are skipped. A pass covers the selected suites only.
**Check status** and **Recover result** keep the original base.

An empty change set or any unmapped path stops the review. Check the
base or clear it for a full run. Use a full run for a pipeline with
Land, a quarantine recheck, a build series or macOS. Changing the
selection requires a new review. An interrupted attempt still consumes
its ticket.

### Update a local branch after a merge

Leave **Feature commit ID for a two-parent merge** blank for an ordinary
commit directly on the target tip. If two branches have advanced, check
[eligibility](candidate.md#check-eligibility) before Build. The feature
must be one commit directly on the shared base. The other branch can
have several commits. If the two sides changed one file differently,
resolve the conflict on top of the target and review a new direct child.

1. Prepare and review the [combined candidate](candidate.md) in a
   separate checkout. Record the original feature commit independently.
   Choose **Run Build** for the combined commit and wait for Lead.
2. In **Update local branch**, use that checkout. Check **Full commit ID**
   against the combined commit or leave it blank for the current HEAD.
   Enter the destination ref and the full lowercase ID of the original
   feature commit. Never take that ID from an unverified merge.
3. Check **Previous commit** (first parent), **Feature commit** (second
   parent), **Merge base**, **Measured tree** and the build evidence.
   Keep the target free of checkouts until the update finishes. If it
   moved, prepare, review and build a new candidate.

Preparing a candidate still uses a separate tool. The installed action
verifies an existing commit and moves only the selected local ref.
After a lost reply check the original attempt. A confirmed update can
be reported again with **Recover result** without another Git write.

### Approve a build series

Use this when several completed pieces of work are already in one
commit. For example, task 1 packages the application and task 2 checks
the manual. Give independent work its own phase and choose **Run in
parallel**. Let both finish Work. The first task can wait at Build while
the other finishes Work and Review.

1. Choose **Run build series** and enter `1:1 2:1` for the first attempt
   of both tasks. Include the current Build. Each number before a colon
   identifies a different released task. The next number selects its
   current attempt. The team's scheduler still chooses the order.
2. Select a quiet Git checkout and one [recipe](runner.md). Confirm the
   resolved commit already contains **all** listed work. A completed
   Work stage cannot establish this. Uncommitted files and other
   worktrees are outside the measured snapshot.
3. Check every title, attempt, step limit and digest in the review. Apply
   once. Each attempt can consume its own ticket once. Each runs a full
   fresh build with all suites. The total step limits across all selected
   builds may be at most 30 minutes. Retries share the suite limit.

Approval for new builds ends after 30 minutes or when team access ends,
whichever comes first. **Pause assignments** stops future admissions
even after Resume. An admitted build can finish. Closing the window
does not cancel the tool. A running tool occupies the team's tool slot
and blocks renewal. Only the desktop can advance the team between checks.

A failed build, changed assignment, new attempt, changed checkout or
recipe, or an unexpected gate stops the series. A shared baseline,
Command, Land or a quarantine recheck needs its own review. Use **Check
status** for each task and attempt after any interruption. Recover a
saved result individually. A series never resumes from a receipt.

Use a team generated by this kit for a series. Older supported programs
retain individual Build actions. They cannot detect a pause that ends
between checks.

### After renewing desktop access

Keep the same installed team. Its attachment, attempts and saved results
remain in place. Check the new **Approval expires** time. Review any
unfinished approval again, including a pending recovery. Use the original
attempt number when looking up a result. If your older kit cannot read
the renewed team, connect and verify a compatible kit version on that
installation. You can skip **Attach tools** if the original attachment
already succeeded.

Renewal keeps the [original operation limit](quota.md) and the number
of session acquisitions and sends already spent. The default is 128.
Separate automation policies keep their own deadlines.

### Use the terminal

Run the following from the kit root. Set `PROGRAM_SHA256` to the reviewed
digest of the exact installed file. Use the application ID reported by
your desktop executable's `--build-info` under `CFBundleIdentifier`.
The installed app normally uses `com.hgdev.hgs-tray`. A development
checkout can use `dev.zerus.next` or `com.hgdev.hgs-tray.local` and has its own registry. For
`whitewh.teams-docs`, set `TEAM_KEY=docs` in place of the empty value.
Keep this key for every operation, including status and recovery.

```bash
APP_ID=com.hgdev.hgs-tray
if [ "$(uname -s)" = Darwin ]; then
  REGISTRY="$HOME/Library/Application Support/$APP_ID/local-providers-v1"
  PYTHON=/usr/bin/python3
else
  REGISTRY="${XDG_DATA_HOME:-$HOME/.local/share}/$APP_ID/local-providers-v1"
  PYTHON=python3
fi
TEAM_KEY=
installed_tool() {
  if [ -n "$TEAM_KEY" ]; then
    set -- "$@" --desktop-key "$TEAM_KEY"
  fi
  "$PYTHON" -IB examples/whitewh/console.py installed "$@" \
    --registry "$REGISTRY" --program "$PROGRAM_SHA256"
}
installed_tool attach
```

On a Mac use Apple's Python 3.9 or later and the
[macOS toolchain and recipe limits](worker.md#macos-recipes). Review a
fresh full build of a committed tree. Use one C source file or isolated
Python steps. Set `cacheSeconds` to zero and omit build caching, separate
compilation units and asset packs. A Command or a pre-update check runs
one committed Python script in a read-only copy, with no build artifact.
Use relative paths. On macOS the script cannot start child processes or
write temporary files. The desktop tool and the independent
worker use the same local executor. A failed system check stops the action.
The [source operator and connected panel](#connect) still require Linux.

Teams installed from `a9a544373` or `e171a0aca` keep their program,
digest and scheduling rules. This kit recognizes both exact templates,
including named teams on macOS. The oldest help text can still refer to
Linux. Review new actions with the new kit. To run independent phases
during a check, create a team with the current program.

Check the installation, generation, program and expiry against your team.
For a named team, also check `package` against its full ID in Settings.
Only after reviewing them, use the outer `scopeSha256` as `APPROVAL` and
run `installed_tool attach --expect "$APPROVAL"`. This attaches once.
The team survives a console restart. If the reply is lost, repeat this
same reviewed attachment. An interrupted attempt is resolved first. Only
a proven refusal permits another attempt. Reinstallation changes the pin.

Approve the phase in Zerus. In **Workflow → Waiting for you**, find the
stage, task number and attempt. The tool resolves the private ticket.
For the current stage only, preview one of the following proposals with
absolute paths and the full Git commit ID.

```bash
installed_tool build --repo "$REPO" --head "$HEAD_ID" --recipe "$RECIPE"
installed_tool command --repo "$REPO" --head "$HEAD_ID" --policy "$CHECK"
installed_tool land --repo "$REPO" --head "$HEAD_ID" --branch refs/heads/integration
```

For [affected suites](#run-affected-suites-on-linux), add
`--base "$BASE_ID"` to both the review and the approval of
`installed_tool build`. Check `base`, `changed`, `selected` and `skipped`.

For a [combined candidate](#update-a-local-branch-after-a-merge), use
the candidate checkout and its full commit ID. Add
`--merge-from "$FEATURE"` to both the review and the approval of
`installed_tool land`. Compare `old`, `mergeFrom`, `mergeBase` and
`mergeTree` with the reviewed candidate. Other actions reject this flag.

If a test fails and then passes on a retry, the Build fails and the
runner quarantines the suite. A later Build that includes it returns
`suite_quarantined` before execution. Inspect the failure and fix the
cause. At a **new Build attempt**, on either platform, review a clean run.

```sh
installed_tool build --repo "$REPO" --head "$HEAD_ID" --recipe "$RECIPE" --recheck
```

Check the commit, attempt and suite names under `recheck`. Repeat the
same command with `--expect` and the new `scopeSha256`. All selected
suites run from scratch with zero retries. Only an applied pass releases
the listed suites. A lost result uses [recovery](#recover-a-tool-result)
on the original attempt. A recheck cannot replay that attempt.

Read the [recipe](runner.md) or [command policy](command-stage.md) before
accepting. Check task and attempt, commit, file digests, suites and time
limit. For [Land](publication.md), check the exact local branch and old
object ID. Add `--policy "$CHECK"` for a pre-update check. Only a fresh
full Build can qualify. Repeat that one command with `--expect` and its
own reviewed `scopeSha256`. A changed proposal needs new review. The
operator never pushes or approves a different head.

### Recover a tool result

After an interruption, check the exact attempt first. Substitute
`command` or `land` for `build` as needed.

```bash
installed_tool status --stage build --task 3 --attempt 1
installed_tool recover --stage build --task 3 --attempt 1
```

Status is read only. Recovery previews a decision. Add `--expect` with
its reviewed digest to apply it. Recovery never re-runs project code and
never repeats a Git write. It can submit a durable measurement that has
no earlier notification, look up an admitted notification, or report a
confirmed or cancelled local update. A Build notification with an
`unknown` outcome permits only lookup. If the guest proves that it never
committed the notification, status becomes `refused`. A fresh review
can send the identical saved measurement under a new ID, up to four
notification attempts in total. The measurement itself is never repeated.
If status reports `missingNotification`, the journal records an admission
whose receipt is missing. This outcome cannot authorize another delivery.

If there is no measurement, or the result should be discarded, open
**Workflow → Waiting for you → Hold task and discard build result**.
Check the task and attempt, then type `hold`. This closes the Build
without credit. A running process might still finish, but the closed
attempt cannot accept its late result. Inspect the work before authorizing
a new attempt. Resolve any unknown notification first.

An unknown Git outcome requires inspecting
the ref and history. Never retry that update.

For a queued, checking or held update that should not proceed, review
`installed_tool cancel --stage land --task 3 --attempt 1` and repeat with
its `--expect` digest. If the branch moved before queueing and Land
status is `absent`, use the same command to decline the pending
candidate. Check the commit and Build evidence in the review. If a
queue entry appears first, check status again and review that entry
separately. An `unknown` Git outcome cannot be cancelled or retried.
Cancellation returns the task for correction without changing Git.
It cannot undo a publication. Disabling the team blocks new decisions and
can leave local evidence needing manual inspection.

## Use an existing source operator

Open a [Linux source team](control.md) in the running Zerus desktop to
edit drafts, inspect build history or review an operator decision.
The team keeps its project, approvals, folders and journal. You can
keep using your installed local providers alongside the console.

For a fresh local team, the [graphical launcher](launcher.md) can
prepare the settings and switch reviewed proposals over one connection.
The terminal steps below cover the separate command-line workflow.

This is an opt-in connection for one trusted local user. Anyone with access
to that user's private socket can operate the team within the existing
grant, including accepting the proposed local action. Only use a trusted
kit and local desktop. Keep the socket and the private inputs out of
projects, worker folders and source control. The desktop can send the same
team commands as the operator. Neither the socket nor a working folder
isolates the user's native agents.

## Connect

Use a private Bash terminal in the verified kit root on the same Linux
computer and account as Zerus. Set `OPERATOR` to the active installation
directory and `GENERATION` to its exact `generation` from
`python3 -IB examples/whitewh/control.py status --operator "$OPERATOR"`.

Choose a dedicated folder outside the operator, working folders and
repositories. Create the folder once. Use an absolute path without
symlinks. You must own the folder and its mode must be exactly 0700.
Keep the full path including `/views.sock` within 107 bytes.

```bash
umask 077
PANEL="$HOME/WhiteWh-panel"
mkdir -m 700 -- "$PANEL"
```

Start the console in that terminal. `--panel` requires the existing folder.
It creates the `views.sock` endpoint and keeps private connection records
in `.zerus-provider-v1` inside the folder.

```bash
tool=examples/whitewh/console.py
team=(--operator "$OPERATOR" --generation "$GENERATION")
python3 -IB "$tool" serve "${team[@]}" --panel "$PANEL"
```

1. Wait for `{"status":"ready"}` and leave the console running.
2. In your open desktop, choose **Settings → Extensions → Local providers
   → Connect local console…**.
3. In the system folder picker, select the folder you just prepared
   (`WhiteWh-panel` in the example). Check the folder and confirm the
   connection. Keep the operator directory and the Python file private.

The panel provides two pages, session groups and **Needs attention**
notices alongside your installed providers. Leaving the page keeps the
connection open. Choose **Disconnect** to end it. For session tabs from
this source operator see [Advanced socket mode](#advanced-socket-mode).

* **whitewh.teams** shows the plan, editable drafts and team actions.
  A concurrent page read, including a CLI view, retires an older offer.
  Refresh before acting. The private build ticket stays in the kit.
* **whitewh.operator** shows the remaining session budget, the latest 20
  build reservations in pages of five, and an optional tool check or
  proposal. Use **Refresh** to see a new result. New reservations can
  shift these pages.
  For older history, continue with the runner's `nextBefore` cursor.
* Optionally start the console with `--usage` to read a private
  [usage snapshot](usage.md) from approved owners once at startup.
  Counts cover whole conversations. Shared totals are omitted. If a
  session changes during collection, refresh the snapshot separately.

Connecting does not start a scheduler. Keep one [watch or service](stream-service.md)
running when the team should advance. To change the console's options or
proposal, wait for the current job to settle, stop the console with Ctrl+C,
and serve again in the same folder. **Reconnect manually** using **Connect
local console…** whenever the socket is replaced, even at the same path.
Refresh only reads an existing connection. Stopping the console leaves the
team's grant in place. To close its authority use [the source operator's
revoke command](control.md).

## Check local build tools

When the team is waiting for a **Build** that nobody has reserved, you
can check a private recipe before preparing a proposal. [Review the recipe
and its SHA-256](tools.md#review-and-check-one-recipe) on this Linux
computer. Keep the recipe outside worker folders. Use the same `team`
and `PANEL` settings from [Connect](#connect). Start the console with

```bash
python3 -IB "$tool" serve "${team[@]}" --panel "$PANEL" \
  --tools "$RECIPE" "$RECIPE_SHA256"
```

In **whitewh.operator**, open **Build tools**. The startup check covers
every recipe step, including suites an affected build might skip. Step 0
is the build. Inspect each missing or rejected prerequisite, its affected
steps and the suggested next action. The console keeps paths, commands and
the Build ticket private.

The check neither runs nor installs tools. It grants no permissions and
offers no build or branch update. Prepare any proposal separately. The
check is local to this computer and cannot verify a remote worker.

After a repair, choose **Recheck tools** on the **Build tools** page.
The console checks the same recipe in the background. Only one check can
run at a time. Choose **Refresh** to see the result. A successful check
clears the notice. If the check was interrupted, choose **Recheck tools**
again. Neither opening the page nor refreshing it starts a check.

The console withdraws advice if the recipe file, team revision or pending
Build changes, including when another operator reserves the ticket. Verify
the new inputs and start a new console for that Build. If startup reports
`check_build_and_recipe`, verify the current Build and run the [standalone
check](tools.md) against the reviewed file.

## Prepare a build

Have the team reach its Build gate. Review the [runner inputs](runner.md)
and save the [private ticket](control.md#build-handoff) once. Choose a
committed local checkout and a private recipe. The deadline must fit
inside the grant. Keep the same arguments between review and serving.

```bash
proposal=("${team[@]}" --repo "$REPO" --head "$HEAD" --recipe "$RECIPE"
  --full --fresh --build-file "$BUILD_FILE" --until "$DEADLINE")
python3 -IB "$tool" review "${proposal[@]}"
```

Inspect the operator, commit, task, attempt, recipe and test selection.
Set `APPROVAL` to the reviewed `scopeSha256`. For affected tests use
`--base "$BASE"` in place of `--full`. A release requires a full check.
Reusing a successful measurement or artifact requires a compatible
policy. The preview shows the proposed reuse.

```bash
python3 -IB "$tool" serve "${proposal[@]}" --panel "$PANEL" --expect "$APPROVAL"
```

Reconnect the panel. In **whitewh.operator**, open **Review build**.
Compare the summary and digest, then choose **Start build**. The runner rechecks the
scope and deadline on its own connection. A refused, expired or changed
proposal never authorizes a different build.

## Prepare a local branch update

Wait for the team's Land decision on the **same** measured build.
Review [the local Git rules](publication.md), the branch's current head
and the optional exit-code policy. Keep `BUILD_FILE` from the build.
Set a new deadline and use a **new** approval for this step.

```bash
proposal=("${team[@]}" --repo "$REPO" --head "$HEAD" --branch "$BRANCH"
  --build-file "$BUILD_FILE" --land-check "$POLICY" --until "$DEADLINE")
python3 -IB "$tool" review "${proposal[@]}"
```

Use a full local branch name such as `refs/heads/integration`. Omit
`--land-check "$POLICY"` only when no additional check is required.
Start the console with the reviewed arguments and its new `--expect`.
Reconnect the panel.
Check **Review local Git update**. **Update local branch** can change
that exact local ref. The console never pushes. A hold, return, expired
deadline, existing queued update or moved ref cannot be treated as success.

## Interrupted actions

The button receipt records the decision to submit one operation. Check
the actual measurement or publication outcome separately. A second
connection cannot reuse the same approval. After loss or interruption,
inspect the [runner receipt](runner.md#recover-after-interruption) or
[publication journal](publication.md) for the original ticket. Never
resubmit on an unknown result. A previous command may have been accepted
before the worker started. A missing result grants no retry. Closing a
connection or revoking a grant cannot undo an already admitted action.
If the worker stopped after queueing a branch update, only its original
process could have advanced that entry. Inspect the queued proposal in
the publication journal and use its original queue digest to cancel it.
Another console or the standalone advance command cannot inherit it.

The preparation CLI, trusted checkout creation, SSH worker selection and
long-running scheduler remain separate from this display. The source console
supports local committed builds and local branch updates. Use the existing
kit commands for working-file overlays, remote builds and checkout batches.

## Advanced socket mode

Use the startup display socket if you need member tabs from this source
operator. This mode replaces installed provider
displays for the whole desktop process. Settings still manages the
separate installations, even when an ID matches. Use one connection
mode at a time.

Use the same private folder and team settings from [Connect](#connect).
For this mode substitute `--socket "$SOCKET"` for `--panel "$PANEL"`
in the serve commands. Give the socket an absolute path.

```bash
SOCKET="$PANEL/desk"
python3 -IB "$tool" serve "${team[@]}" --socket "$SOCKET"
```

Wait for `{"status":"ready"}`. Exit the normal desktop. In a second
terminal, set `DESKTOP` to the Linux desktop executable and start it
outside replay mode with the same socket path.

```bash
ZERUS_PROVIDER_V1_SOCKET="$HOME/WhiteWh-panel/desk" "$DESKTOP"
```

The desktop discovers providers at startup. Opening an existing window
does not change its environment. Open **Local providers** to see both
pages and notices, including any missing prerequisites from `--tools`.
A session's member strip opens its team tab. To return to installed
provider displays, restart the desktop without the variable.
