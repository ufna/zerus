# WhiteWh Teams for Zerus

[Zerus source](https://github.com/ufna/zerus/tree/ZERUS_REVISION)
at `ZERUS_REVISION` and the [comparison revision](https://github.com/WhiteWh/zerus/tree/cefaef467a2131980cadfed8ef52fb7985e4953a)
identify this independent implementation. This kit is distributed under
the included MIT license. It makes no claim of endorsement or transfer of
maintenance. See [the comparison matrix](../../docs/whitewh-qualification.md)
for the scope of the port. The [scenario guide](examples/whitewh/compatibility.md)
compares each workflow with the fork.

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
to prepare or verify the exact same program from a terminal.
To start with one local Lead and review several rounds, follow
[Planning rounds](examples/whitewh/planner.md). You can also give the
downloaded request to an ordinary session yourself.
For plans that include a measured `release` pipeline, use the private
Linux source operator for the entire plan. Select `desktop` instead for
a manual build decision in the app.

## Install the extension

For a complete command-line workflow from the extracted kit, start a
[private source operator](examples/whitewh/control.md). Keep this
installation separate from the desktop installation. A local Git release
can require a [confirmed branch update](examples/whitewh/publication.md)
before the task is accepted. A [foreground watch](examples/whitewh/auto.md)
can drive approved work and measure one named attempt on Linux.

Select the generated program or, for an empty four-slot team,
**examples/whitewh/whitewh.py** in **Settings → Extensions → My
extensions → Local providers → Add provider**. It is the only file to
install. Review the program and digest before enabling it. Check for
`sessionAuthority.existingSession` with `hgs extension provider --describe`
on each computer to reuse conversations. Choose four default slots for
the lead, two implementers and the reviewer, in that order. Start with
disposable folders and sessions. Existing agents must still be running
their original conversation. A resumed conversation or a fork cannot
replace that identity. Agents retain their own OS permissions.
Arrange shared outputs separately. [Change the roster](examples/whitewh/roster.md)
before installation to choose 3–16 slots. Check `sessionAuthority.maxTargets`
on each owner before using more than eight there. Use a host supporting
512 KiB session programs. [Importing history](examples/whitewh/operator.md)
creates a new private installation file.

Follow [Run a first phase](README.md#run-a-first-phase). For a continuous
queue, use [Free mode](README.md#keep-a-phase-open).
The kit supports a [supervised queue](examples/whitewh/stream-service.md)
and a [build on request](examples/whitewh/free-build.md). The optional
[workspace utility](examples/whitewh/workspace.md) collects selected
changes for a shared-folder build.
Disabling ends the grant after all owners confirm. The conversations stay
available. Unpacking this kit grants no access. There is no catalog entry,
publisher signature or automatic update in this kit.

## Run the author tests

The frozen SDK snapshot and build helpers allow the extension to run its
tests independently of a Zerus checkout or agent account. In the extracted
directory, on Linux with Python 3.11 or newer, Git, Bubblewrap and usable
unprivileged user namespaces, run

```sh
sha256sum -c SHA256SUMS
ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -v
```

Require a successful run without skips. Verify the archive's origin separately.
The manifest detects changes to a known copy. The native CLI and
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
