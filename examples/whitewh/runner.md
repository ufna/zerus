# Run an approved build and its tests

Use [runner.py](runner.py) from a trusted source operator for a WhiteWh
`release` task. It builds one artifact, tests it and sends a verdict for
the exact build ticket. The provider sees only the ticket, verdict and
evidence digest. A pass lets the lead review the task. A failure follows
the team's correction and attempt policy.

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
  16 MiB and the stdout limit is 1 MiB per command. The first failure,
  crash, timeout or wrong output fails the gate. There is no automatic
  retry. These limits do not provide a machine-wide memory quota.
* A zero exit is required. Add `sha256` to the build to check the artifact
  against a known digest. Add `stdoutSha256` to a suite to check exact stdout
  bytes including newlines. Both pins are optional when caching is off.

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

## Reuse and isolation

Only deterministic recipes should enable reuse. Pin the build digest and
every suite's stdout digest, then set `cacheSeconds` to 1–86400. An affected
run may reuse the latest matching applied, passing measurement from the
same installation generation and Git repository, including another linked
worktree. The complete snapshot, recipe, tools, runner and ordered step
selection must match. `scope.reuse` identifies the original ticket and
evidence digest. The new receipt has an empty step list. Reuse never
extends the original lifetime. Add `--fresh` to measure affected suites
again. Full runs always measure every suite.

The cache holds evidence only. There are no retained binaries or compiler
objects. Tool identity includes direct executable hashes, kernel, machine
architecture and system directory identities. It cannot certify every
transitive library. Use `--fresh` after runtime changes.

Each command uses a new offline Bubblewrap namespace with an empty home,
fixed environment, private temporary filesystem, selected executables
and read-only OS library and compiler directories. No user home, original
checkout, operator state, credential environment or network is shared.
The runner discards stderr, raw stdout, temporary sources and artifacts.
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
original outcome. `stale` and `refused` are terminal. Recovery never builds,
retests or initiates a fresh delivery.

Trusted callers holding the operator lock can call
`runner.verified(host, ticket)` to read an applied pass after journal,
generation and evidence checks. It returns `installation`, `project`,
`generation`, `program`, `ticket`, `task`, `attempt`, `repository`, `head`,
`tree`, `selected` (working-file count), `full`, `snapshotSha256`,
`recipeSha256`, `artifactSha256` and `evidenceSha256`. Task acceptance and
permission to land remain separate decisions.

Run the disposable fixtures from the kit root with
`ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p test_runner.py -v`.
