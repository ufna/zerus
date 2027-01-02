# WhiteWh Teams for Zerus

[Zerus source](https://github.com/ufna/zerus/tree/ZERUS_REVISION)
at `ZERUS_REVISION` and the [comparison revision](https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a)
identify this independent implementation. This kit is distributed under
the included MIT license. It makes no claim of endorsement or transfer of
maintenance. See [the comparison matrix](../../docs/whitewh-qualification.md)
for the scope of the port. The [scenario guide](examples/whitewh/compatibility.md)
compares each workflow with the fork.

Start with one team in **Settings → Extensions → My extensions → Local
providers**. To run measured checks with that team on Linux or macOS, keep the
extracted kit in a trusted folder outside agent workspaces. No second
installation is needed.

For an existing deployment, reconcile the original attempts with the
[transfer guide](examples/whitewh/resume.md) before enabling a new team.
The [operator report](examples/whitewh/usage.md) summarizes usage and
waiting decisions for a desktop or phone. For cross-computer work, see
[file exchange](examples/whitewh/sync.md) and
[build worker selection](examples/whitewh/link.md#select-an-available-worker).

## Create a team

Open [New team](new-team.html) from this folder. Pick a template or open a
JSON proposal from an agent. Review the team and each assignment, then
download the Python provider. The page works offline. Save the JSON too
if you want to edit the plan later. See [the agent format and CLI](examples/whitewh/new-team.md)
to prepare or verify the exact same program from a terminal. The wizard
enables review notes by default. The
[named team example](examples/whitewh/new-team.md#keep-several-teams-in-the-desktop)
shows how to keep the same team key and note setting in both commands.
To start with one local Lead and review several rounds, follow
[Planning rounds](examples/whitewh/planner.md). You can also give the
downloaded request to an ordinary session yourself.

The **Game project** template uses the `code` pipeline. Replace the sample
filenames and choose a shared folder at installation. The Test stage asks
a member for a verdict. To measure a committed candidate, choose a
pipeline with Build and attach the tools below. If you need selected
uncommitted edits, the [shared project recipe](examples/whitewh/auto.md#separate-a-shared-task-from-pre-existing-edits)
uses a separate private operator. Choose that setup before starting work.

## Install the extension

Choose the evidence you need before generating your program.

* **A person's decision.** Use the `desktop` pipeline for manual build
  evidence on Linux or macOS.
* **A measured check.** Use the default `whitewh.teams` ID or a
  [named team](examples/whitewh/new-team.md#keep-several-teams-in-the-desktop) on Linux or macOS.
  The `release` pipeline measures Build and ends at Lead. For a local
  branch update choose [Land](examples/whitewh/publication.md). A custom
  pipeline can use [Command](examples/whitewh/command-stage.md).

Open **Settings → Extensions → My extensions → Local providers → Add
provider**. Select one Python file and assign one session per slot.

* **Generated team.** Select the program you downloaded or generated.
  Match the number and order of slots you reviewed in the plan. For
  example, a three-slot plan uses a Lead, one worker and a reviewer.
* **Empty team.** Select **examples/whitewh/whitewh.py**. Its four slots
  are Lead, Worker A, Worker B and Reviewer, in that order.

Review the program, digest and assignments before enabling it. Start with
disposable folders and sessions. To reuse conversations, check for
`sessionAuthority.existingSession` with `hgs extension provider --describe`
on each computer. Existing agents must still be running
their original conversation. A resumed conversation or a fork cannot
replace that identity. Agents retain their own OS permissions.
Arrange shared outputs separately. [Change the roster](examples/whitewh/roster.md)
before installation to choose 3–16 slots. Check `sessionAuthority.maxTargets`
on each owner before using more than eight there. Use a host supporting
512 KiB session programs. [Importing history](examples/whitewh/operator.md)
creates a new private installation file.

For measured checks, [attach the matching kit](examples/whitewh/console.md#use-tools-with-an-installed-team)
**before approving the phase**. In the active team's **Companion tools**,
choose **Connect kit…** and select **SHA256SUMS** in this folder.
Verify both versions before trusting the kit to run with your computer
account permissions. Once the team is initialized, choose
**Attach tools → Review action…** and confirm the installation. Use
**Recover attachment** if that step is interrupted. Review each proposed
check and Git update separately.
If a result is missing, [check its status](examples/whitewh/console.md#recover-a-tool-result)
on that same installation. Never repeat an uncertain Git update.

Follow [Run a first phase](README.md#run-a-first-phase). For a continuous
queue, use [Free mode](README.md#keep-a-phase-open).
The kit supports a [supervised queue](examples/whitewh/stream-service.md)
and a [build on request](examples/whitewh/free-build.md). The optional
[workspace utility](examples/whitewh/workspace.md) collects selected
changes for a shared-folder build.
Disabling ends the grant after all owners confirm. The conversations stay
available. Unpacking this kit grants no access. There is no catalog entry,
publisher signature or automatic update in this kit.

If you already use the [Linux launcher](examples/whitewh/launcher.md) or
[private operator](examples/whitewh/control.md), keep that team and
[connect its console](examples/whitewh/console.md#connect). Installing
the program again creates a second scheduler with separate history.

## Run the author tests

The kit includes the SDK and test fixtures. You can run the tests without
a Zerus checkout or agent account. Verify the archive's origin separately.
From the extracted kit root on Linux, check the files against the manifest.

```sh
sha256sum -c SHA256SUMS
```

### Run the guide scenarios offline

Use Python 3.11 or newer, Git at `/usr/bin/git`, a C compiler at
`/usr/bin/cc`, Bubblewrap at `/usr/bin/bwrap` and working unprivileged
user namespaces. Require every [guide scenario](examples/whitewh/guide.md)
to pass without skips.

```sh
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p test_guide.py -v
```

### Check the full kit

Install Node.js with `node` on your path for the JavaScript tests.
Run the full Linux suite offline with the SSH test disabled.

```sh
env -u WHITEWH_TEST_SSH_ALIAS ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -v
```

Linux skips the native Mac tests and this command skips the SSH round trip.
For the optional compiler cache tests, provide `/usr/bin/ccache`. To test
the launcher window on a Linux host with GTK and Xvfb, run
`ZERUS_TEST_WHITEWH_GTK=1 xvfb-run -a /usr/bin/python3 -B -m unittest discover -s examples/whitewh -p test_launch_plan.py -v`.
For complete coverage, use the same kit for the remaining checks.

* On a Mac with Apple developer tools, run the [native worker tests](examples/whitewh/worker.md#macos-recipes)
  and the [installed tool checks](examples/whitewh/console.md#use-tools-with-an-installed-team).

  ```sh
  ZERUS_TEST_MACOS_BUILD=1 /usr/bin/python3 -B -m unittest discover -s examples/whitewh -p test_runner_macos.py -v
  ZERUS_TEST_MACOS_BUILD=1 /usr/bin/python3 -B -m unittest discover -s examples/whitewh -p test_installed_tools.py -v
  ZERUS_TEST_MACOS_BUILD=1 /usr/bin/python3 -B -m unittest discover -s examples/whitewh -p test_tool.py -v
  ```

* The [SSH round trip](examples/whitewh/sync.md#disposable-checks) sends
  Python modules and a synthetic Git bundle to another computer. Only opt
  in from Linux after verifying the SSH alias, host key and noninteractive
  access to a disposable test target. Set `WHITEWH_TEST_SSH_ALIAS` to that
  alias for the `test_sync.py` command in the linked instructions.

Compare the verbose results by full test name across runs. Each skipped
test must have a matching pass elsewhere. Report any uncovered tests,
failures or errors. The native CLI and
[scripted terminal tests](https://github.com/ufna/zerus/blob/ZERUS_REVISION/tests/test_whitewh_provider.py)
require the full Zerus checkout.

## Change a workflow

For one installed team, use **Designer → Pipeline catalog → Design a
pipeline**. Add Review, then Lead, then save under a free name. The catalog
holds up to ten entries. For a preset offered to new installations, add
`"peer-lead": ["review", "lead"]` to `CATALOG` in the provider and test
the full execution, including a rejected review. Existing installations
have their own saved catalogs. A new constant alone cannot migrate them.
Preserve existing plans and review a separate migration before changing
their stored schema. A change to the Python file changes the digest that
users approve.

Keep the provider ID when maintaining this product. For an independent
product, change the ID in the header, the Designer and archive companions
and their tests together. Update the display labels in the provider and
the graph page. Never drop the checks that bind a companion to its program.

Keep product decisions in the provider. The [author SDK](../../docs/provider-sdk.md)
and [session operations](../../docs/provider-sessions.md) describe the generic
host. Use the optional [offline graph](designer.md) and
[archive helper](README.md#check-a-source-archive-with-the-operator)
only with the trusted source operator. Neither companion is installed
in the desktop.
