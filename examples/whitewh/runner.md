# Run an approved build and its tests

Use [runner.py](runner.py) from a trusted source operator for a WhiteWh
build stage. It builds one artifact, tests it and sends a verdict for
the exact build ticket. The provider sees only the ticket, verdict and
evidence digest. A pass lets the lead review the task. A failure follows
the team's correction and attempt policy.

A reviewed [asset pack](assets.md) can supply up to 512 MiB of extra data
under `/assets`. Pass the same `--assets` directory to `plan` and `run`.
Its manifest digest is part of the approval, cache key and measured pass.
For local affected runs on [a shared game's working set](assets.md#build-a-working-set-in-a-large-shared-game),
pass `--assets /private/selection.json` on both commands.

A separate [Linux or macOS worker](worker.md) can measure an uncached
full run on a committed snapshot. The Linux controller can [select an
approved SSH worker](link.md#select-an-available-worker) without a
local compiler. Check the [macOS recipe limits](worker.md#macos-recipes)
when targeting Apple developer tools.

Use Linux with Python 3.11+, Git, Bubblewrap at `/usr/bin/bwrap` and working
unprivileged user namespaces. Keep the operator directory private. Review
the local kit, source, recipe, system tools and OS libraries before use.
Run only code you trust to use the chosen resources. Never put secrets in
the project, command arguments, suite names or outputs. Install only the
provider in Zerus. Leave this companion on the operator computer.

## Write the recipe

Save a JSON file you own outside the checkout and the operator directory.
Keep it in a private folder. Do not copy commands from a task, a member
message or an unreviewed repository. Here is a recipe for a project with
`sum.c` that prints `9455` and a newline.

```json
{
  "version": 1,
  "cacheSeconds": 0,
  "build": {
    "argv": ["/usr/bin/cc", "sum.c", "-o", "/tmp/program"],
    "output": "program",
    "seconds": 15,
    "memoryMiB": 512
  },
  "suites": [
    {
      "name": "arithmetic",
      "paths": ["sum.c", "include/"],
      "argv": ["/artifact"],
      "stdoutSha256": "b952b8fce3a53e3f044b151f151ee15d05c5f08cf1aec73bc797ea579df97b53",
      "seconds": 5,
      "memoryMiB": 128
    }
  ]
}
```

Each command starts in the read-only snapshot at `/src`. The build writes
one regular, nonempty file named by `output` under its private `/tmp`. Each
test gets those bytes read-only at `/artifact`, with a new empty scratch
area. A suite may execute the artifact or run a test such as
`["/usr/bin/python3", "-ISB", "tests/check.py"]` that reads it.

* Specify one build and 1–8 named suites. Supported entry points are
  `/usr/bin/` tools `python3`, `cc`, `gcc`, `c++`, `g++`, `clang`, `clang++`,
  `rustc` and `node`, plus `/artifact` for tests. Arguments are literal.
  Tools must already be installed with a compatible system runtime.
* Use 1–300 seconds of wall time and 64–2048 MiB of address space per
  process. Each sandbox has 64 MiB of scratch. The artifact limit is
  16 MiB. Stdout and stderr each have a 1 MiB limit per command.
  The first failing step fails the gate. These limits do not provide
  a machine-wide memory quota.
* A zero exit is required. Add `sha256` to the build to check the artifact
  against a known digest. Add `stdoutSha256` to a suite to check exact stdout
  bytes including newlines. Both pins are optional when caching is off.
* To investigate intermittent failures, add `"retries": 1` or
  `"retries": 2` to a suite. The default is zero. Builds run once.
  Retries share the suite's original deadline. A full recipe allows
  at most 2,700 seconds across its build and eight suites, plus setup
  and result handling. The installed runner checks that the team is
  still active before each step and retry and before saving the result.

## Choose inputs and approve

1. Compare the ticket, task and attempt in the operator's `build` report
   with **Workflow → Waiting for you**. Set `TICKET` to that ticket.
   Set `OPERATOR`, `REPO` and `RECIPE` to canonical absolute paths and
   `HEAD_ID` to the independently reviewed full commit ID at HEAD.
2. Select `--full` to measure all suites from scratch. To select affected
   suites, replace it with `--base "$BASE_ID"` using a full ancestor commit
   ID. Exact file names and directory prefixes ending in `/` match the
   changed paths, including deletions and both sides of renames. Unknown
   paths or an empty change set require a new selection. Review the map
   for indirect dependencies.
3. For shared folders append one `--file relative/path` per selected working
   file to the Bash array below. The [snapshot rules](workspace.md) apply.
   The runner takes each selected file in full and includes it in the test
   selection. Every other path and executable bit comes from HEAD.

If the pipeline includes `land`, use `--full` with no working files.
The runner refuses affected-only or overlaid inputs for that pipeline.

```bash
inputs=(--operator "$OPERATOR" --ticket "$TICKET"
        --repo "$REPO" --head "$HEAD_ID" --recipe "$RECIPE" --full)
python3 -IB examples/whitewh/runner.py plan "${inputs[@]}"
```

Check the installation, project, generation, task, attempt, HEAD, tree,
snapshot digest, working-file count and hashes, recipe digest, selected
steps, budgets, output and any proposed reuse. Compare `recipeSha256`
with `sha256sum -- "$RECIPE"`. Set `SCOPE` to the reviewed `scopeSha256`.

```bash
python3 -IB examples/whitewh/runner.py run "${inputs[@]}" --scope "$SCOPE"
```

Require both `status: applied` and `receipt.verdict: pass`. Exit 0 means a
plan or an applied pass, 1 means another recorded state and 2 means the
operation could not complete. Missing tools are named before reservation.
There is no installer and no fallback to direct execution. Resume the
normal operator loop after an applied verdict.

## Diagnose flaky tests and release quarantine

Retries run the same approved command against the same snapshot and
artifact in fresh sandboxes. They share the original suite deadline.
Only ordinary failures with exit codes 1–125 qualify. Signals, recognized
crash markers such as `AddressSanitizer`, timeouts, excess output and
incorrect output digests stop the run. A pass after failure records
`flaky`, **fails the ticket** and puts that suite in quarantine.
Repeated failures stay failed. Later suites in the same run show
`not_run`.

Inspect the private history and a single ticket with

```bash
python3 -IB examples/whitewh/runner.py history --operator "$OPERATOR" --suite arithmetic --limit 10
python3 -IB examples/whitewh/runner.py diagnostics --operator "$OPERATOR" --ticket "$TICKET"
```

History scans 1–20 reservations per page, newest first. Omit `--suite`
to include every step. Pass the returned `nextBefore` to `--before` until
the cursor is null. A filtered page can be empty. Diagnostics show
the tool, command digest, budget, outcome and each attempt's duration,
exit or signal, stream byte counts and hashes when available. Overflow
counts and hashes cover only the captured prefixes. Timeouts and older
receipts may lack details. These reads return 0 on success regardless of
verdict and 1 for a missing ticket.

Quarantine follows the exact suite name across recipes and linked
worktrees in this operator and Git repository. Keep names stable.
Other suites may run independently. Affected plans, even with `--fresh`,
stop at `suite_quarantined`. Time alone cannot establish that the suite
is healthy.

For a minimum waiting period on the local runner, replace `--recheck`
below with `--quarantine-days 7` on both commands. Use an integer from
1 to 3650. This option requires an active quarantine and a full committed
run. Planning refuses until every affected hold has reached that age
since the original failed measurement started. A remote measurement uses
the trusted worker's clock. Clock skew can shift the earliest eligible
time. Check the original tickets,
the chosen `quarantineDays` and each Unix timestamp in `recheckAfter`.
A successful plan still needs a reviewed run, a clean result and confirmed
delivery. No timer starts a build or publishes a branch. Without a time
policy you can request a full recheck at any time using these steps.

1. Investigate the original ticket in `diagnostics`. Compare its recipe
   and command digests with the proposed fix. Review the corrected test
   and committed source. Obtain a new build ticket through normal review.
2. Set `TICKET` and `HEAD_ID` to the new values. Use a full run with
   `--recheck` and no working files. Compare `scope.quarantine` with
   the original failed tickets and evidence hashes. Check every suite
   in the recipe. A recheck disables all reuse and retries.

```bash
inputs=(--operator "$OPERATOR" --ticket "$TICKET"
        --repo "$REPO" --head "$HEAD_ID" --recipe "$RECIPE" --full --recheck)
python3 -IB examples/whitewh/runner.py plan "${inputs[@]}"
# Set SCOPE to the newly reviewed scopeSha256.
python3 -IB examples/whitewh/runner.py run "${inputs[@]}" --scope "$SCOPE"
```

3. Require an applied pass. An uncertain notification leaves the hold
   in place. [Recover its outcome](#recover-after-interruption) using
   that same ticket. Diagnostics show current `held` and `clearedBy`
   entries for the ticket's suites. Later plans record the release
   ticket in `scope.suiteResets`. Earlier passes for those suites remain
   ineligible for landing and verdict reuse.

## Limit simultaneous jobs on one computer

Operators running as the same Linux user can share a local slot pool.
Choose an absolute path for a **new, dedicated directory** in private
storage outside Git checkouts. Use a local filesystem supporting Linux
`flock` on files and directories. To create a pool with four slots once,
run

```bash
(umask 077 && mkdir -m 700 -- "$POOL" && printf '4\n' > "$POOL/capacity")
```

Append these options to the `inputs` array **before** planning and use
the identical array for the reviewed run.

```bash
inputs+=(--pool "$POOL" --slots 2 --wait 60)
```

* The private `capacity` file holds an integer from 1 to 32 and a newline.
  Leave the folder, file and reservation markers untouched while in use.
  To resize, drain all jobs, change the file and review fresh plans.
* Each job requests 1 slot by default, up to the whole pool. The runner
  takes all requested slots together. `--wait` is an integer from 0 to 300
  seconds. The default 0 tries once. Omit all three options to run
  independently. Slots are cooperative weights, with no CPU or memory
  enforcement beyond the existing sandbox limits.
* Review `scope.resource` for the pool identity, capacity, count and wait.
  Planning never joins a queue. Up to 64 active and waiting jobs share a
  pool. Registered jobs go in order, so a large request at the front
  may leave some slots idle while earlier jobs finish.
* Waiting holds no operator lock and reserves no build ticket.
  `resource_busy` or `resource_queue_full` stops before admission. On
  obtaining slots the runner rechecks the proposal, source, recipe,
  tools, gate and cache offers. Slots cover the run through notification.
  The receipt records `resourceWaitMs`. Suite timeouts remain separate.
* On exit or process death Linux releases the marker lock. The next
  participant removes abandoned markers. A suspended holder still owns
  its slots. Recover an interrupted build by its original ticket as usual.
  Loss of a slot never authorizes another build or notification.

Trusted Python callers can preview `runner.pool_info(pool, count=2, wait=60)`
with a `pathlib.Path`, or use `with runner.slots(pool, count=2, wait=60) as lease:`
around other local work. The lease adds `waitedMs` to the preview. Keep
operator locks outside the wait and avoid forking while holding slots.
For a runner job set `Job(..., pool=pool, slots=2, wait=60)` directly.
An optional `runner.run(..., authorize=check)` calls the trusted zero-argument
check once immediately before reservation, after any wait. Raise to refuse.
For a time limit also pass `deadline=(unix_seconds, monotonic_seconds)`
with absolute cutoffs. The runner checks both after obtaining the writer
lock and verifying any cached bytes, just before recording the request.

## Reuse across worktrees

The recipe above keeps all caches off. Enable at most one mode for
deterministic work. Full runs always rebuild and run every suite.

| Recipe fields | What an affected run can reuse | What runs on a hit |
|---|---|---|
| `cacheSeconds: 0` with no other cache | Nothing | Build and selected suites |
| `cacheSeconds: 0`, `build.units.cacheSeconds: 900` | Objects for unchanged C or C++ files | Compile changed units, link and run selected suites |
| Same units with [`backend: "ccache"`](#use-ccache-for-header-changes) | Compiler results that still match after preprocessing | Preprocess each unit, compile misses, link and run selected suites |
| `cacheSeconds: 0`, `buildCacheSeconds: 1800` | The single pinned artifact | Every selected suite |
| `cacheSeconds: 1800` with no `buildCacheSeconds` | A passing verdict for the same ordered steps | No project command |

### Reuse C objects across commits

On Linux, use the [prerequisite check](tools.md) to check a local recipe
without running it. For a small C project built from committed sources,
use this shape for the recipe's `build` step. Replace the digest with the
verified SHA-256 of a trusted clean link for the selected revision.
Keep the top-level `cacheSeconds` at zero and omit `buildCacheSeconds`.

```json
{
  "argv": ["/usr/bin/cc"],
  "seconds": 30,
  "memoryMiB": 512,
  "output": "program",
  "sha256": "<reviewed final binary digest>",
  "units": {
    "sources": ["src/main.c", "src/value.c"],
    "headers": ["src/answer.h"],
    "cacheSeconds": 900
  }
}
```

List 2–8 sources in link order and up to 64 common headers, at most
16 MiB together. Choose one language per build.

| Language | Driver | Sources | Headers |
|---|---|---|---|
| C | `/usr/bin/cc` or `/usr/bin/gcc` | `.c` | `.h` |
| C++ | `/usr/bin/c++` or `/usr/bin/g++` | `.cc`, `.cpp`, `.cxx` | `.h`, `.hh`, `.hpp`, `.hxx` |

Use relative ASCII paths. Each component starts with a letter, digit
or underscore and may also contain dots and hyphens.
Every compiler call sees the selected source and **all** listed headers
in a private read-only tree. For the first source the fixed command uses
`-I/src -c /src/src/main.c -o /tmp/unit0.o`. The linker sees a fresh
tree containing just the numbered objects. One deadline covers all
compilation and linking. There are no extra flags. Working files, assets
and remote workers are ineligible. Keep using ordinary recipes for them.

1. Review and approve a full or fresh build to seed the cache. Use
   deterministic inputs and a trusted, stable system toolchain. The runner
   checks direct tools and system directory identities. It cannot detect
   every change to a nested system header or compiler component. Clear
   cached data after changing the system SDK.
2. For a new ticket, plan an affected build in a linked worktree of the
   same repository. Check the revised commit, final digest, suite map and
   `scope.objectReuse` in source order. A null entry requires compilation.
   Each hit identifies the original ticket, time, evidence and object
   digest. Change a single source and only its unit needs rebuilding.
   Change a shared header and every unit rebuilds.
3. Check `receipt.objects`, the final binary digest and each selected test.
   A hit always requires a new link. The runner checks it against the
   expected binary before launching any suite. Use `--fresh` to compare
   against a complete rebuild. `--full` also forces a rebuild.

The key binds the installation, project, generation, program, private
store, common repository, runner, system tools, input names, modes and
Git blob IDs. All parsed recipe fields except the expected final binary
digest must match. A separate clone misses. Each approval still covers
the complete source and exact recipe. No host cache directory enters a build.
The operator retains at most 16 objects of 2 MiB each in private SQLite.
Only a passing, applied run compiled entirely from source can supply a
future hit. A mixed run never refreshes that evidence.

The lifetime is 1–86400 seconds. The runner checks it again at admission.
An eviction during a build leaves its private copies and receipt valid.
If the original notification is missing or unresolved, inspect that
ticket first. Expiry alone cannot repair missing evidence. Use a fresh
build on a new ticket or clear the operator cache. Never rerun an
uncertain ticket. [Tests](test_object_cache.py) compare compiler calls,
final outputs, expiry, corrupt entries and receipt checks after eviction.

### Use ccache for header changes

Add `"backend": "ccache"` inside `build.units` in the example above.
Keep the compiler in `argv`. The [prerequisite check](tools.md) includes
`/usr/bin/ccache`. The runner fingerprints that executable alongside the
compiler and refuses a missing or untrusted tool. This mode uses ccache's
local result format and per-call statistics. The [linked worktree
tests](test_ccache.py) cover C++ with and without the wrapper. Versions
4.12.2 and 4.14.1 have been tested on Linux. For packages linked to
hwloc, the wrapper uses portable CPU discovery inside the sandbox.
It needs no access to the computer's sysfs.

1. Start with `--fresh` or `--full`. Each compilation starts with a new
   private cache in sandbox memory. The operator keeps one embedded result
   per eligible unit in the same 16-slot store. Each entry and each
   compiled object must fit in 2 MiB. Units that print diagnostics do
   not seed entries.
2. Plan an affected build in another linked worktree. The complete input
   hashes remain in `scope.objectInputs`. For this backend,
   `scope.objectReuse` lists **candidates**. Each requires the same source
   blob, paths, modes, tools and recipe settings except the final digest.
   Header bytes may differ. The runner verifies the original applied
   receipt and the entry digest
   before copying a single candidate into the new sandbox.
3. Check `receipt.ccacheHits` in source order for actual reuse. For
   example, if only `value.c` uses a changed definition, the runner can
   reuse `unit0.o` and recompile `value.c`. It invokes ccache in preprocessor
   mode and checks every hit against the original object digest before
   linking. The final pin and all selected tests still apply. Use a
   fresh build to replace the stored entries after changing headers.

The wrapper receives fixed arguments and a private environment. It uses
no user or system ccache configuration, persistent cache directory,
daemon or network. Only a fixed result key and its bytes can be retained.
The linker and tests receive neither the wrapper nor the cache. Recipes
cannot invoke ccache as a command or choose its location or settings.

### Share a built artifact

1. Verify the exact output from a trusted build. Set `build.sha256` to
   the reviewed 64-character lowercase SHA-256 digest. Add
   `"buildCacheSeconds": 1800` beside `"cacheSeconds": 0`. Keep that
   same recipe for both worktrees. A suite's stdout pin remains optional.
2. Plan and approve an affected run with `--base "$BASE_ID"` and no
   `--file`. A successful build and tests populate the cache. Only an
   applied pass can supply an artifact. Full runs always bypass artifact
   storage. Selected working files require the separate choice below.
3. For a new ticket, select a second linked worktree at the **same
   commit**, adjust the base if needed, and plan again. Inspect
   `scope.buildReuse` for the original ticket, evidence digest, time,
   artifact size and SHA-256. A null value means no build hit. Approve
   this new scope independently. On a hit the first receipt step is
   `{"name":"build","state":"reused"}`. Each selected test still runs
   in its own sandbox and a failure still fails the gate.

The key covers the private operator, installation, generation, project,
program, common Git directory identity, HEAD, tree, complete snapshot,
recipe bytes, runner and tool environment. A separate clone misses even
at the same commit. The input file map can select different suites
provided the tool environment is unchanged. This saves the complete
build step for identical inputs. It cannot reuse individual compiler
objects across source changes.

Choose a lifetime of 1–86400 seconds, long enough for the original run
and later tests. Hits never extend it. The operator verifies the bytes
against the approved pin and original receipt during planning, admission
and final checks. A changed hit cannot silently switch to a different
build. Use `--fresh` on both plan and run to force a new measurement.
For artifact caching, the reservation retires the old matching entry.
A successful affected run can then populate it again.

**Storage is private and persistent.** Up to four artifacts of 16 MiB
each live in a separate table of the operator's `operator.db`. Treat
backups as containing the same data. The oldest entry is evicted first.
Expiry stops reuse. Bytes can remain until replacement or clearing.
With the runner idle, clear the operator's artifact cache using

```bash
python3 -IB examples/whitewh/runner.py clear-build-cache --operator "$OPERATOR"
```

Clearing leaves approvals, receipts and the notification journal intact.

### Cache a shared working copy

The default keeps artifacts built from uncommitted changes out of the
artifact cache. To retain them in the private operator database, set
`"cacheWorkingFiles": true` alongside a positive `buildCacheSeconds`,
`"cacheSeconds": 0` and the trusted `build.sha256` pin. Review the
recipe again. The same storage limits and clearing command apply.

1. Use `--base "$HEAD_ID" --file sum.c` for an affected run that selects
   a changed, tracked file. Check `scope.cacheWorkingFiles` and the file
   hashes. The entire selected file goes into the snapshot, including
   anyone else's edits to that file. Other files come from HEAD.
2. For another ticket, review the same selection and inspect
   `scope.buildReuse`. Reuse requires the exact paths and bytes as well as
   the full snapshot, repository, commit and other inputs listed above.
   A clean checkout cannot supply this hit. Each new approval pins the
   identities of the current files. Replacing a file after review, even
   with identical bytes, requires a new plan.
3. Check that the build step says `reused` and each chosen test ran.
   `--fresh` forces compilation and refreshes the entry on success.
   For one delegated attempt see [automatic measurement](auto.md).

Keep the updated kit to read these receipts. An older reader can refuse a
recorded hit on working files. Both unit cache modes require committed inputs.
Clearing a cache does not guarantee secure erasure. If the cache changes or expires
during an admitted run, inspect its status before taking further action.

### Reuse a verdict

Pin the build digest and every suite's stdout digest. Set `cacheSeconds`
to 1–86400 and omit `buildCacheSeconds`. An affected run may use the
latest matching applied pass from the same generation and Git repository,
including another linked worktree. The complete snapshot, recipe, tools,
runner and ordered step selection must match. This mode retains evidence
only. `scope.reuse` identifies the original ticket and evidence digest.
The new receipt has an empty step list. Use `--fresh` to measure again.

## Isolation

Tool identity includes direct executable hashes, kernel, machine
architecture and system directory identities. It cannot certify every
transitive library. Use `--fresh` after runtime changes.

Each command uses a new offline Bubblewrap namespace with an empty home,
fixed environment, private temporary filesystem, selected executables
and read-only OS library and compiler directories. No user home, original
checkout, operator state, credential environment or network is shared.
The runner discards both raw streams and temporary sources. Only the
selected artifact or unit cache retains build output. Test sandboxes receive
one verified copy at `/artifact` and cannot see the cache.
Receipts keep approved labels, digests, limits, outcomes and timings.

## Recover after interruption

```bash
python3 -IB examples/whitewh/runner.py status --operator "$OPERATOR" --ticket "$TICKET"
python3 -IB examples/whitewh/runner.py recover --operator "$OPERATOR" --ticket "$TICKET"
```

The runner and source archive companion share the ticket exclusion check.
Only one attempt may reserve it. The operator writes an immutable approval
record before project execution and a separate receipt before notification.
`missing` means this runner has no reservation. `unconfirmed` needs manual
inspection. `unknown` allows only lookup of the admitted notification's
original outcome. `stale` and `refused` are terminal for that request.
The source command never initiates a delivery, builds or retests.
[Installed tool recovery](console.md#recover-a-tool-result) can request
separate approval to deliver a saved measurement without a prior admission
or after a proven refusal.

Trusted callers holding the operator lock can call
`runner.verified(host, ticket)` to read an applied pass after journal,
generation and evidence checks. It returns `installation`, `project`,
`generation`, `program`, `ticket`, `task`, `attempt`, `repository`, `head`,
`tree`, `selected` (working-file count), `full`, `snapshotSha256`,
`recipeSha256`, `artifactSha256` and `evidenceSha256`. Task acceptance and
permission to land remain separate decisions.

Run the disposable fixtures from the kit root with
`ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p test_runner.py -v`.
