# Run a source team from the desktop

Use this window to set up a Linux [source installation](control.md),
connect it to a running Zerus desktop and run approved work. Start with
a disposable project. The launcher belongs to this kit. It does not install
itself or copy the team into the Zerus registry.

## Before opening the kit

* Verify the kit, its origin and the program you intend to run. The launcher
  has your full local account permissions. It works with a private folder
  outside Git, the kit and the project. Anyone who controls your local account
  can also operate the connected [console](console.md).
* Use Linux, a configured Zerus installation with local console support, Python
  3.11 or newer at `/usr/bin/python3`, PyGObject, GTK 3 and Bubblewrap with
  working user namespaces. Open Zerus once to initialize this computer.
  Configure Codex or Claude for new local sessions. Keep the same kit, CLI,
  machine identities and working folders during the grant.
* Extract the entire archive. In the file manager, open
  **examples → whitewh → launcher.py** and choose **Run**. If your extractor
  drops executable permissions, allow execution of this file in its properties
  after verification. A terminal alternative from the kit root is
  `/usr/bin/python3 -IB examples/whitewh/launcher.py`.

## Start from a team plan

1. In **new-team.html** at the top of the kit, choose a template, edit
   the work and select **Download JSON** on Review. You can also use a
   [Lead's proposal](planner.md) in the same [team format](new-team.md).
   Keep the file private. The launcher builds the program for you.
2. In the launcher, choose **Open team plan…** and select the JSON.
   The preview reads a regular UTF-8 file up to 64 KiB, checks the plan
   and shows each task, its acceptance criteria, dependencies and checks.
   Scroll through the plan to see every slot and the file and program
   digests. Nothing is written or sent during preview.
3. Check how many starts and sends one pass needs. The count excludes
   retries. For a plan above 128 operations, choose a [larger limit](quota.md)
   during setup. This changes the program digest shown at approval. A task with
   the `none` pipeline can pass on its worker's word alone.
4. Choose whether to **Allow review notes**. New local drafts start with
   this selected. It allows 1,024-byte messages and up to 384 bytes of
   [written feedback](findings.md) per check. Workers can receive notes
   on a retry. Keep secrets out of them. Clear the box for numeric replies.
   Long tasks can still require 1,024-byte messages.
5. Choose **Set up this team**. Select the shared project folder, new private
   folder and installed `hgs` as described below. The slot count comes
   from the plan. **Choose by slot** shows each member's name. Check
   the operation limit against the estimate and allow enough time.
6. Choose **Review access** and confirm the executable for discovery.
   The launcher rechecks the exact plan bytes and saves private copies as
   `plan.json` and `team.py`. Later edits to the selected file have no
   effect. Continue to [Authorize and connect](#authorize-and-connect).
   When the panel opens, the phases are already drafts. Review them in
   **Plan** before approving work and choosing **Run approved work**.

## Set up an empty team or use a reviewed program

1. Choose **Set up a team**. Select the existing project folder for all
   sessions. Keep the proposed new private folder or enter a short new
   absolute path. Use real paths without symlinks. The Linux limit includes
   the final `/panel/views.sock` and is 107 bytes.
2. Select your installed `hgs` executable. Keep the default four slots,
   or choose a reviewed, private [generated team program](new-team.md)
   for 3–16 slots. For an empty team, **Allow review notes** starts
   selected. Clear it to keep 256-byte messages and numeric replies.
   A selected program keeps its own message and reply limits.
   Pick **Codex** or **Claude** to use that agent throughout.
   To mix them, select **Choose by slot**, set the count to the program's
   exact size and choose each agent in program order. For example, the
   default team can start Codex, Claude, Claude and Codex. All new slots
   share the chosen local folder and use the agents' configured defaults.
3. **Review access** asks before invoking the selected CLI for discovery.
   It checks support, reads the computer ID and saves a private configuration.
   Continue to [Authorize and connect](#authorize-and-connect).

## Import a prepared configuration

Choose **Import configuration** for different working folders, account,
model or effort settings, remote computers or existing sessions. This
creates a **new installation** from a [control.py configuration](control.md#prepare-a-review).
Use **Open private folder** for an existing installation or an interrupted
review. Never import an old configuration to retry an uncertain grant.

1. Select the private UTF-8 JSON file, up to 128 KiB, with one slot per
   target and 3–16 targets in program order. Keep the file in a private
   directory outside Git and the working folders. Each existing session
   needs its complete original identity. Omitting `existing` authorizes a
   new session. Check any [continuation](resume.md) against its source.
2. Select your trusted installed `hgs` independently. Its canonical path
   must match the configuration. Choose a new private folder outside the kit,
   repositories and project folders. Use absolute paths without symlinks.
   Keep the full path through `/panel/views.sock` within 107 bytes.
3. Choose **Review configuration**. The window checks the source, then
   checks a byte-for-byte copy saved as `config.json` in the new folder.
   It uses the original program and CLI locations. It runs no executable
   from the configuration and contacts no owner. Later edits to the source
   file do not change this private copy.
4. Verify each remote SSH alias, trusted host key, machine ID, CLI and
   working folder on its owning computer. Local review cannot check remote
   filesystem identities or owner capabilities. Enrollment can contact up to
   eight computers and can fail after another computer has accepted.

## Authorize and connect

1. Check every slot and scroll to **Complete approval**. Verify the program
   and CLI digests, computer IDs, folders, directory identities, agent
   settings, any existing sessions, result sharing, deadline and limits.
   `originSha256` covers the original session identity including the private
   fingerprint. The grant lasts at most 24 hours and covers the selected
   total of starts, attachments and sends. The initial setting is 32,
   with a maximum of 1,024. A configured hourly cap applies per owner.
2. **Allow and install** contacts the owners and records the grant. It starts
   no sessions, runs no queue and answers no prompts. Each agent keeps its
   own file access. Cancel leaves the private review available for later.
3. Choose **Open panel** and wait for **Panel ready**. In the running
   Zerus desktop, go to **Settings → Extensions → Local providers →
   Connect local console…**. Select the displayed **panel** directory.
   Verify the path in the native dialog. Leave the kit window open.
   In **whitewh.teams**, review the plan. For an empty team you can
   also open **Designer** to [import a draft](new-team.md#open-a-json-plan-in-zerus). Approve
   only the work you intend to run.

## Run and measure

**Run approved work** advances the existing scheduler. It can start sessions,
send instructions and act on new approvals within the grant. It stops at a
decision, a draft, a blocked or completed plan, or expiry. An open Free
queue can keep waiting. Use **Refresh** for a fresh status. Native prompts
remain in their sessions. After a decision or a measured step, run the
queue again if it has stopped.

To measure a committed change, reach a **Build** step and select **Prepare
build**. Choose the local checkout and an already reviewed private
[recipe](runner.md). A blank commit field selects the checkout's current
HEAD for review. A blank base selects the full test suite. Supply a full
base commit ID for affected tests where the policy permits it. A release
requires a full run. Inspect the proposal and select **Offer in Zerus**.
In **whitewh.operator** refresh and review the new proposal. **Start build**
starts the measurement. Check the actual outcome in the operator page.

At the **Land** step choose **Prepare Git update**. Select the same checkout,
the full target name such as `refs/heads/integration` and an optional
[Land check](publication.md). Verify the old target, candidate, recipe and
measurement, then offer the update. In the connected operator page refresh
and review before choosing **Update local branch**. This changes one local
branch. It never pushes.

Changing proposals keeps the same connection and retires earlier unused
buttons. Preparing a proposal can save a private gate reference. It cannot
run a build or change a branch. If the panel reports an uncertain outcome,
inspect the [original receipt](console.md#interrupted-actions) before taking
another action. An accepted button press alone does not establish success.

In **Prepare build**, select a private recipe and choose **Check tools**
to see which dependencies are missing and which steps need them. This
reads the recipe and installed files. It never runs a tool, installs
anything or approves the action. Select it again after a repair.

Choose **Review phone report** to save an optional [offline snapshot](usage.md).
It contains task numbers, stage progress, counts and usage where available.
It does not send anything to a phone or accept commands.
To reopen the current queue from a phone, choose **Set up status file**
and follow the [temporary link instructions](phone-status.md).

## Stop and recover

**Stop scheduling** lets an operation in progress settle. **Close panel**
disconnects the display after any admitted action finishes. Neither revokes
access. Select **Revoke access** and verify the resulting status to stop new
admissions. Existing sessions and admitted actions can continue. Wait for
scheduling and the panel to close before exiting.

After cancellation or interruption, use **Open private folder** on the
*same* folder containing `config.json`, `panel` and, after installation,
`operator`. Keep any `setup.json`, `team.py` and `plan.json` alongside
them. The launcher checks the exact configuration, saved plan and reviewed
scope. The configuration can contain private session fingerprints.
A partial enrollment must match the saved review. Resume it
with its original key. Never create a second grant to recover a missing
reply. After reopening a panel, explicitly reconnect from Zerus.

Keep all private files together. If the program, CLI, project or configuration
has changed, the launcher can refuse to reopen the team. Check the saved
[operator status and revocation procedure](control.md) or
[suspend the original approval](../../docs/provider-sessions.md) on the
owning computer. Do not copy, reset or delete the journal to retry an
uncertain action.
