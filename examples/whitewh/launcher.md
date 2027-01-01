# Run a local team from the desktop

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
  Configure Codex or Claude on it. Keep the same kit, CLI and working folders
  during the grant.
* Extract the entire archive. In the file manager, open
  **examples → whitewh → launcher.py** and choose **Run**. If your extractor
  drops executable permissions, allow execution of this file in its properties
  after verification. A terminal alternative from the kit root is
  `/usr/bin/python3 -IB examples/whitewh/launcher.py`.

## Authorize and connect

1. Choose **Set up a team**. Select the existing project folder for all
   sessions. Keep the proposed new private folder or enter a short new
   absolute path. Use real paths without symlinks. The Linux limit includes
   the final `/panel/views.sock` and is 107 bytes.
2. Select your installed `hgs` executable. Keep the default four slots,
   or choose a reviewed, private [generated team program](new-team.md)
   for 3–16 slots. Pick Codex or Claude. All slots use the same local
   agent with its configured defaults. Use the [source CLI](control.md)
   instead for mixed agents, existing sessions, remote machines, worktrees,
   per-slot account settings or [continuations](resume.md).
3. **Review access** asks before invoking the selected CLI for discovery.
   It creates a private configuration. Check the computer, program, folder,
   deadline and combined budget for starts and sends. Expand **All settings
   and fingerprints** to check the full request. Installation creates a grant.
   It runs no queue and answers no prompts. The grant lasts at most 24 hours
   and covers at most 128 operations. Session access to files follows each
   agent's own permissions.
4. Choose **Open panel** and wait for **Panel ready**. In the running
   Zerus desktop, go to **Settings → Extensions → Local providers →
   Connect local console…**. Select the displayed **panel** directory.
   Verify the path in the native dialog. Leave the kit window open.
   In **whitewh.teams**, review the plan or open **Designer** to
   [import a draft](new-team.md#open-a-json-plan-in-zerus). Approve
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

Choose **Review phone report** to save an optional [offline snapshot](usage.md).
It contains task numbers, stage progress, counts and usage where available.
It does not send anything to a phone or accept commands.

## Stop and recover

**Stop scheduling** lets an operation in progress settle. **Close panel**
disconnects the display after any admitted action finishes. Neither revokes
access. Select **Revoke access** and verify the resulting status to stop new
admissions. Existing sessions and admitted actions can continue. Wait for
scheduling and the panel to close before exiting.

After cancellation or interruption, use **Open private folder** on the
*same* folder containing `config.json`, `panel` and, after installation,
`operator`. A partial enrollment must match the saved review. Resume it
with its original key. Never create a second grant to recover a missing
reply. After reopening a panel, explicitly reconnect from Zerus.

Keep all private files together. If the program, CLI, project or configuration
has changed, the launcher can refuse to reopen the team. Check the saved
[operator status and revocation procedure](control.md) or
[suspend the original approval](../../docs/provider-sessions.md) on the
owning computer. Do not copy, reset or delete the journal to retry an
uncertain action.
