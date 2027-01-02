# Check build tools before requesting a ticket

Use [tools.py](tools.py) from a trusted copy of the kit on the Linux
computer that would run the [recipe](runner.md#write-the-recipe).
Run it separately on a worker to check that worker's local recipe.
The check needs no operator, repository, ticket, network access or live
session. It reads the recipe and examines the runner's fixed system tools
and runtime directories. It never starts a tool or changes the machine.

## Check an installed Build in Zerus

On Linux, open [Companion tools](console.md#use-companion-tools-in-zerus), select **Run Build**
and choose **Review action…**. Select the checkout and recipe. If the
runner finds missing executables, the review stops and names the tools
and affected steps for that task and attempt. Suite numbers follow the
recipe order. For example, `node (suite 2)` means the second suite needs
the system Node.js runtime.

Ask the administrator to provide the missing tools. Choose **Review
action…** again with the same inputs to recheck. The quarantine option
applies only to quarantined suites. The kit installs nothing and reserves
no attempt during review.
It checks the active Build and the identity and contents of the recipe
again before showing advice. A successful review still requires your
approval to run. For rejected executables or runtime directories, use
the separate recipe check below.

## Review and check one recipe

1. Set `RECIPE` to the canonical absolute path of a JSON file outside Git
   and the operator or worker directory. Use a regular, single-link file you
   own in a private directory you own, typically modes 0600 and 0700. Use
   no symlinks. The path limit is 1024 bytes and the recipe limit is 32 KiB.
2. Review the exact commands, outputs, limits and suite order. Compute the
   file digest with `sha256sum -- "$RECIPE"`. Compare the first field with
   any prior approval. Supply the reviewed 64 lowercase hex characters as
   `RECIPE_SHA256`. An agent should use the digest the operator approved.
3. From the kit root, run the check with Python 3.11 or later.

```bash
python3 -IB examples/whitewh/tools.py --recipe "$RECIPE" --recipe-sha256 "$RECIPE_SHA256"
```

Exit 0 means `checked`. All listed prerequisites passed the local file
checks. Exit 1 means `blocked`. Read the `issues` list in the JSON report.
Exit 2 writes an error code to stderr when the check cannot complete,
including an invalid recipe or a changed file. Review any change before
checking again.

## Check a pending build

With an active source installation you can bind the check to the current
unreserved **Build** before planning a local run. Obtain the
[private ticket](control.md#build-handoff) through the source operator.

```sh
python3 -IB examples/whitewh/tools.py --operator "$OPERATOR" --ticket "$TICKET" \
  --recipe "$RECIPE" --recipe-sha256 "$RECIPE_SHA256"
```

The check rereads the gate after examining the tools. It lists the task
and attempt without printing the ticket. The owner can also [check directly
from the queue](attention.md#inspect-local-build-prerequisites) or
[display the check in Zerus](console.md#check-local-build-tools) without
passing the ticket. Each check inspects every recipe step, even if a
future affected run skips some suites. It cannot establish which recipe
a person will approve or which tools a remote worker has.

After a system change, repeat the command or choose **Recheck tools**
in the console's **Build tools** page. Choose **Refresh** for the latest
result. The console checks at most 13 executables and three runtime
directories. The background check receives only the system tool choices.
The original unreserved Build and private recipe must still match before
the console shows its findings. Review the new build plan separately.

## Use the report

Step 0 is the build. Steps 1–8 follow the suite order in the recipe.
For example, this issue affects the build and the second suite.

```json
{"kind":"tool","name":"as","status":"missing","steps":[0,2],"offer":"Ask for the system assembler."}
```

* `missing` means the checked entry or its target could not be found.
  `rejected` includes a reason such as an untrusted target, unsafe
  permissions or a change during hashing. Review the suggested next
  step with the administrator. The helper offers no automatic repair.
* Tool names are under `/usr/bin`. Every step needs Bubblewrap and
  Python 3. Compiler steps also need the assembler and linker. A build
  configured to use the `ccache` backend also needs `ccache`. Runtime
  names refer to `/usr/lib` for every step and `/usr/include` plus
  `/usr/libexec` when present for compiler steps. A suite that runs
  `/artifact` uses the output of the build.
* The report covers the whole recipe, including suites an affected-only
  plan might skip. Each dependency appears at most once. The limit is
  16 issues and 4096 bytes. No recipe paths, arguments, suite names,
  file maps or command output appear in the report.

After any repair, repeat the check. Compare `recipeSha256` and the local
file identity `recipeFile` with the [runner plan](runner.md#choose-inputs-and-approve)
on the same machine. A worker can compare the recipe digest with its
request. The check cannot verify user namespaces, indirect dependencies,
tool versions or whether a command will succeed. It grants no approval.
The runner and worker still validate their own inputs, locations and
toolchains for the exact planned steps before execution.
