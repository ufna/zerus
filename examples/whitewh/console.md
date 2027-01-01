# Connect a source team to Zerus

Use the console when a [Linux source installation](control.md) needs the
desktop plan editor, session tabs, build history or an operator decision.
The team keeps the same project, approvals, folders and journal. No second
installation or provider-specific desktop build is needed.

This is an opt-in connection for one trusted local user. Anyone with access
to that user's private socket can operate the team within the existing
grant, including accepting the proposed local action. Only use a trusted
kit and local desktop. Keep the socket and the private inputs out of
projects, worker folders and source control. The desktop can send the same
team commands as the operator. Neither the socket nor a working folder
isolates the user's native agents.

## Connect

Use a private Bash terminal and the verified kit root. Obtain
`OPERATOR` and `GENERATION` from the exact installation and its
`control.py status` response. Choose a short, unused directory you own.
Use absolute paths with no symlinks.

```bash
umask 077
mkdir -m 700 -- "$HOME/.whitewh-display"
SOCKET="$HOME/.whitewh-display/desk"
tool=examples/whitewh/console.py
team=(--operator "$OPERATOR" --generation "$GENERATION")
python3 -IB "$tool" serve "${team[@]}" --socket "$SOCKET"
```

Wait for `{"status":"ready"}`. Launch a **new** Zerus desktop process on
that Linux computer under the same user. For example, in a second terminal
on a source installation, after exiting the normal desktop, run

```bash
ZERUS_PROVIDER_V1_SOCKET="$HOME/.whitewh-display/desk" "$HOME/.local/bin/hgs-tray"
```

Opening a window of an existing process does not set the variable. Use a
normal desktop outside replay mode. The desktop discovers the two displays
at startup. If discovery failed, check the socket and start a fresh desktop.
This process uses the socket **instead of** the displays of installed local
modules. Settings still manages the separate installations, even when an
ID matches. Start the desktop without the variable to return to them.

Open **Local providers**.

* **whitewh.teams** shows the team's pages, editable drafts, actions,
  membership and notices. A session's member strip opens its team tab.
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

The display never starts a scheduler. Keep one [watch or service](stream-service.md)
running when the team should advance. To change the console's proposal,
stop the foreground console after its current job settles, then start it
again with the **same socket path**. The app can reconnect with Refresh.
Stopping this connection does not revoke the team. To close its authority
use [the source operator's revoke command](control.md). Do not operate
another team's installation from this console.

## Check local build tools

When the team is waiting for a **Build** that nobody has reserved, you
can check a private recipe before preparing a proposal. [Review the recipe
and its SHA-256](tools.md#review-and-check-one-recipe) on this Linux
computer. Keep the recipe outside worker folders. Use the same `team`
and `SOCKET` settings from [Connect](#connect). Start the console with

```bash
python3 -IB "$tool" serve "${team[@]}" --socket "$SOCKET" \
  --tools "$RECIPE" "$RECIPE_SHA256"
```

In **whitewh.operator**, open **Build tools**. The startup check covers
every recipe step, including suites an affected build might skip. Step 0
is the build. Missing or rejected prerequisites also appear under **Needs
attention**. Open the operator to see the affected steps and the suggested
next action. The console keeps paths, commands and the Build ticket private.

The check neither runs nor installs tools. It grants no permissions and
offers no build or branch update. Prepare any proposal separately. The
check is local to this computer and cannot verify a remote worker.

**Refresh** checks whether the snapshot still applies. A changed recipe,
team revision or reservation can withdraw the advice. After a repair,
restart the console to check the tools again. If startup reports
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
python3 -IB "$tool" serve "${proposal[@]}" --socket "$SOCKET" --expect "$APPROVAL"
```

In **whitewh.operator**, open **Review build**. Compare the summary and
digest, then choose **Start build**. The existing runner rechecks the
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
