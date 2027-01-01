# Measure a transferred build on Linux or macOS

The worker measures one approved snapshot on a separate computer. It
has its own resource queue and receipt journal. Use the same reviewed
source kit on the Linux controller and the worker.

* On Linux use Python 3.11+, Bubblewrap with working user namespaces
  and the system tools in the reviewed [recipe](runner.md#write-the-recipe).
* On macOS use Apple's `/usr/bin/python3` (3.9+) with Xcode in
  `/Applications/Xcode.app` or the system Command Line Tools.
  The worker requires `/usr/bin/sandbox-exec` and Apple's
  `dyld-support.sb` profile. See [macOS recipes](#macos-recipes).

The worker never needs a Zerus account, an operator directory, a Git checkout,
an agent session or a Build ticket.

Use an authenticated channel to identify the computer, transfer files
privately and read back the result. The worker opens no network service.
Only send source you may share with the worker's administrator. Review
the source and commands before running them. Keep secrets out of all
inputs. As in the [local runner](runner.md#isolation), the chosen system
tools and libraries are trusted.

## Set up the worker

Choose a new, dedicated absolute path `WORKER` in private local storage
outside every checkout. Use a filesystem with reliable exclusive creates,
directory sync and local `flock` locks. Use canonical paths, including
`/private/tmp` in place of the macOS `/tmp` symlink for disposable
fixtures. This example creates a two-slot pool.

```bash
umask 077
mkdir -m 700 -- "$WORKER" "$WORKER/pool"
printf '2\n' > "$WORKER/pool/capacity"
tool=examples/whitewh/worker.py
python3 -IB "$tool" identity --root "$WORKER"
```

Pin the returned `platform` and `workerSha256` through the trusted channel
before sending the source. The hash identifies the worker's directory on
that machine. It cannot authenticate a sender or a machine. Keep this
directory and its journal in place across runs.

Store the recipe independently in a private folder outside `WORKER` and
outside the incoming transfer. Set `cacheSeconds` to 0 and omit
`buildCacheSeconds` or set it to 0. A job always builds once and runs
the requested suites in recipe order, stopping at the first failing step.
The [Linux sandbox](runner.md#isolation) and [macOS sandbox](#macos-recipes)
share the output pins and diagnostic retry rules. A retry-only pass fails
the request. The worker cannot clear a quarantine, attach asset packs or
reuse a verdict.

## macOS recipes

The [sample C recipe](runner.md#write-the-recipe) works unchanged. The
worker runs a native compiler, linker and the resulting executable in
three separate default-deny sandboxes. A Mac worker can also run Python
builds and tests. For remote jobs the Linux operator, Git checkout and
Build gate stay on the controller. An [installed team on a Mac](console.md#use-tools-with-an-installed-team)
can use these same recipes locally without transferring a snapshot.

* For C use `/usr/bin/cc` or `/usr/bin/clang`, optional flags, a single
  relative `.c` path and `-o /tmp/NAME` where `NAME` matches `output`.
  Supported flags are `-O0` through `-O3`, `-Os`, `-Wall`, `-Wextra`,
  `-Werror` and `-std=c99`, `-std=c11` or `-std=c17`. The worker invokes
  Apple's integrated Clang frontend, then the native linker with the
  local SDK, the worker architecture, macOS 11 deployment target and
  libSystem. Both phases share the build deadline and stream limits.
  A suite can execute `/artifact` directly.
* For a Python build use, for example,
  `["/usr/bin/python3","-ISB","pack.py","/tmp/program"]`. Write the
  file at `sys.argv[1]`. A test can use
  `["/usr/bin/python3","-ISB","check.py","/artifact"]`. Both scripts
  start in the read-only source tree. The worker maps these exact path
  arguments to private files. It leaves script contents and embedded
  strings unchanged. Use relative source paths. Other tools, shells,
  compiler plugins and build systems requiring child processes are unsupported.

The worker supplies a clean environment and grants read access to the
snapshot and required system runtimes. Only the current build phase can
write its named regular output file. Tests get the verified artifact
read-only. A probe checks the profile before admission using synthetic
inputs. It checks access to the private output, denied reads outside the
snapshot, denied source writes, network isolation and denied child creation.
Unsupported sandbox configurations refuse admission. No project command
runs outside confinement.

The 16 MiB file and 1 MiB per-stream limits apply on both platforms.
On macOS a separate monitor enforces the step's wall-clock deadline,
including both compilation and linking. It stops its own sandbox child
if the operator exits, even when the child is asleep.
Darwin lacks the Linux address-space limit used by this runner. The Mac
worker samples each process's resident bytes and checks the peak reported by
`wait4` before accepting an exit. Exceeding `memoryMiB` fails the step.
This allows short-lived overshoot. Choose trusted source and budgets the
machine can sustain. Native isolation checks can be run on the Mac from
the kit root with

```bash
ZERUS_TEST_MACOS_BUILD=1 /usr/bin/python3 -B -m unittest discover \
  -s examples/whitewh -p test_runner_macos.py -v
```

## Review a transfer

Keep the request JSON and snapshot together in a fresh private directory
outside `WORKER` and every checkout. Use canonical absolute paths, mode
700 for the directories and 600 for the three regular files you own.
The controller supplies a canonical uncompressed WhiteWh snapshot and
an exact request. Never unpack the incoming archive yourself.

| Request field | Value |
|---|---|
| `version` | Integer 2 |
| `platform` | `linux` or `macos`, checked against the actual worker OS |
| `request` | A new random 32-character lowercase hexadecimal ID |
| `workerSha256` | The approved worker directory identity, checked before admission and again during receipt verification |
| `scopeSha256` | Digest of the controller's approved source and task scope |
| `snapshotSha256` | SHA-256 of the entire transferred archive |
| `recipeSha256` | SHA-256 of the exact reviewed recipe file |
| `suites` | 1–8 distinct suite names in recipe order |
| `expires` | UTC epoch seconds, an integer in the next 24 hours |

Earlier version 1 requests omit `platform` and can only run on Linux.
Their existing receipts remain verifiable.

The controller must check the intended commit, complete suite selection
and current task itself. The worker sees only the approved request and
the supplied bytes. It accepts regular 644 or 755 files, at most 16 MiB
each, 256 MiB total, 16,384 files and 4,096 directories including the
root. The archive is capped at 320 MiB. The reader checks canonical
headers, order, path safety, sizes and padding. It refuses links, device
entries, unexpected records and path collisions.

Set `REQUEST`, `SNAPSHOT` and `RECIPE` to the three paths. Use Bash.

```bash
inputs=(--root "$WORKER" --request "$REQUEST" --snapshot "$SNAPSHOT"
        --recipe "$RECIPE" --slots 1 --wait 60)
python3 -IB "$tool" plan "${inputs[@]}"
```

Compare `scope.request` with the original approval through the trusted
channel. Check each local tool, the recipe and command digests, suites,
output expectations, budgets, source counts, runtime, worker and pool.
Set `WORKER_SCOPE` to this worker plan's top-level `scopeSha256` and
`REQUEST_ID` to `scope.request.request`.

```bash
python3 -IB "$tool" run "${inputs[@]}" --scope "$WORKER_SCOPE"
python3 -IB "$tool" status --root "$WORKER" --id "$REQUEST_ID"
```

Planning takes no slots. The worker [reserves local capacity](runner.md#limit-simultaneous-jobs-on-one-computer)
before preparing a private copy for commands. By default one slot is
requested without waiting. The maximum wait is 300 seconds. A busy pool
can refuse before admission. After waiting, the worker verifies the
proposal again, probes isolation and writes the exclusive admission
before starting a project command. The request deadline also limits
command execution.

## Verify the result

Read a **fresh status from the pinned worker** through the authenticated
channel. Check its evidence digest separately from the transferred result.
Anyone who changes an unauthenticated result could also replace its hash.

Trusted Python callers can use `worker.identity(root)`, `worker.plan(job)`,
`worker.run(job, worker_scope_sha256)` and `worker.status(root, request_id)`.
Use `worker.Job(root, request, snapshot, recipe, slots=1, wait=0)` with
`pathlib.Path` values. At the controller, require the original request,
worker directory identity, approved worker plan and independent digest.

```python
receipt = worker.verified(
    result, original_request, witnessed_evidence_sha256,
    worker_scope_sha256=approved_worker_scope,
)
if receipt["workerSha256"] != pinned_worker or receipt["verdict"] != "pass":
    raise ValueError("No matching passing measurement")
```

The measured response contains `status`, `receipt` and `evidenceSha256`.
The digest covers the canonical receipt JSON. The receipt includes
the exact request, worker, platform name and runtime digest, start time, resource
wait, verdict, artifact digest and byte count, and ordered structured
step diagnostics. It omits command arguments, source bytes, artifacts,
host paths and raw output. Verification also accepts a correctly
recorded failure. A passing measurement still needs the controller's
separate check of the approved scope and current gate.

Exit 0 means identity, plan or a measured pass. Exit 1 means measured
failure, missing admission or unknown result. Exit 2 means refusal or
an operation that could not complete. After interruption, query the
same worker by the original ID. An admission without a result stays
`unknown`. Never rerun it, move it to another computer, delete the
marker or treat a missing record elsewhere as proof that it did not run.
The two private records per request remain in the worker root.
