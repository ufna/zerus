# Supply assets to a build

For a game with large tracked or untracked data, [select a working
set](#build-a-working-set-in-a-large-shared-game) directly from a shared
checkout. For a separate, reusable collection, prepare a private pack.

Use the [Linux runner](runner.md) when a shared project needs data such as
a large texture or model outside the Git snapshot. Prepare a dedicated
directory on a local filesystem with reliable file identities and change
times. The build and all suites see the same reviewed bytes under
`/assets`. Only the operator's `plan` and `run` commands accept this input.
An ordinary job has no asset mount.

## Prepare the pack

Use a private directory you own, outside all Git checkouts, operator
state, recipes and slot pools. Use separate files you trust to give to
**every command** in the recipe. A build may include these bytes in its
output and a configured artifact cache may retain them. Keep secrets
out of the files and their names.

For example, set `PACK` to a new absolute path under private storage and
`TEXTURE` to a reviewed regular file. Run these commands in Bash.

```bash
(
  set -e
  umask 077
  mkdir -- "$PACK"
  mkdir -- "$PACK/textures"
  install -m 600 -- "$TEXTURE" "$PACK/textures/room.bin"
  printf '%s\n' textures/room.bin > "$PACK/.whitewh-assets"
  sha256sum -- "$PACK/textures/room.bin"
)
```

In the recipe, read `/assets/textures/room.bin`. The control file
`.whitewh-assets` stays private. It must list every asset exactly once,
one relative path per line, with a final newline. The directory may
contain only the named files, their parent folders and this list.

* Include 1–32 nonempty files, up to 512 MiB combined. Use individually
  owned regular files without execute, group-write or other-write bits.
  Symlinks, hard-linked files and special files are refused.
* Use up to four path components, each starting with an ASCII letter
  or digit and containing only those characters, underscores, dots or
  hyphens. No consecutive dots. Each component may have up to 80
  characters and the full relative path up to 160.
* Keep the root at mode 700 and use private subdirectories. Keep the
  pack unchanged from planning through notification. The existing
  [snapshot limits](workspace.md) still apply to all tracked source files.
  A large tracked file cannot be excluded from Git by adding it here.

## Approve the exact bytes

Prepare the usual `inputs` array from [Choose inputs and approve](runner.md#choose-inputs-and-approve).
For a shared checkout include only the selected working files. Append
the asset directory **before planning**.

```bash
inputs+=(--assets "$PACK")
python3 -IB examples/whitewh/runner.py plan "${inputs[@]}"
# Review the complete scope and set SCOPE to its scopeSha256.
python3 -IB examples/whitewh/runner.py run "${inputs[@]}" --scope "$SCOPE"
```

Compare every `scope.assets.files` entry (relative path, length and
SHA-256) with the intended input. Check the combined `bytes` count.
`manifestSha256` hashes the canonical JSON file list, and `identity`
binds the private location, membership and filesystem metadata. The
approval and both cache keys cover all these values. Even replacement
with the same bytes can require a new approval. Keep caching off for
commands that depend on filesystem timestamps or other variable data.

## Resource use and recovery

The runner hashes the files in chunks. A job using a slot pool also
previews the inputs before waiting. During admission the runner stages
one sealed in-memory copy per file and probes Bubblewrap's
`--ro-bind-data` support before reserving the ticket. Each command
gets a separate read-only copy from those descriptors. The host
directory is never mounted. Allow **roughly twice the total pack size**
in additional memory per active job, up to about 1 GiB, plus source,
build and process memory. Command address-space limits do not cover the
staging and mount copies. Size the [slot pool](runner.md#limit-simultaneous-jobs-on-one-computer)
accordingly. Mount preparation counts against each command's time limit.

The runner checks all host file identities, sizes, change times and
directory membership before admission, before commands and again before
recording a result. It never needs a second read of large files between
suites. If the check fails after reservation, the ticket stays
`unconfirmed`. Follow [recovery](runner.md#recover-after-interruption).
The receipt binds the measured input through its scope digest, and
`runner.verified` includes `assetsSha256` for jobs using a pack.

## Build a working set in a large shared game

For a local **affected** build, pass a private JSON file as `--assets`
to select exactly which parts of a large Git checkout the recipe needs.
This works even when the checkout contains tracked assets above the
ordinary [source limits](workspace.md#limits). Choose a new file under
a private directory you own outside Git, the operator and the slot pool.
Use mode 0600 for the file and 0700 for its parent. Keep it separate
from the recipe.

```json
{
  "format": "whitewh.working-set/1",
  "sources": ["Hangar.uproject", "Source/", "Tests/"],
  "assets": ["Content/Maps/hangar.umap", "Content/Props/Door.uasset"]
}
```

Each path starts at the checkout root. The recipe sees three kinds of input.

| Input | Build location and contents |
| --- | --- |
| `sources` | Files under `/src` from the pinned HEAD. A trailing slash selects an entire source directory. Other source names select exact files. |
| `--file` | Whole working files overlaid on those tracked source paths. An unselected coworker's edits stay out. |
| `assets` | Selected working bytes under `/assets`, for example `/assets/Content/Maps/hangar.umap`. These can be tracked or untracked. |

Use the [runner's input array](runner.md#choose-inputs-and-approve)
with `--base`. Include the changed source files, if any, before planning.

```bash
inputs+=(--assets "$PRIVATE_FOLDER/selection.json" --file Source/Door.cpp)
python3 -IB examples/whitewh/runner.py plan "${inputs[@]}"
# Inspect scope.source.paths, scope.assets.files and the selected suites.
python3 -IB examples/whitewh/runner.py run "${inputs[@]}" --scope "$SCOPE"
```

Keep the selection and reviewed files stable. Both `scope.source` and
`scope.assets` carry the same `workingSetSha256`. It binds the private
selection's location, identity and contents. The normal cache and
receipt checks include the sealed asset manifest. All selected assets
count as changes when choosing suites, including untracked files.
Map every affected path in the recipe. A committed change since
`--base` outside the working set stops the build. For a test of current
working edits alone, use the current HEAD as the base.

Choose 1–32 source roots and 1–32 exact asset files. Each path allows
eight components and up to 240 characters using the pack's naming rules.
Keep the lists disjoint and avoid overlapping roots. The JSON file can
be up to 16 KiB. Source limits apply to the selected Git entries. The
512 MiB combined asset limit and sealed-copy memory costs still apply.
The runner opens only named asset paths and reads no unrelated asset
contents. It never mounts the shared project. A teammate can edit
another level while this check runs.

This partial snapshot cannot be used for `--full`, landing, a pinned
commit review, quarantine rechecks, the C object cache or a remote
worker. Use complete input for those jobs. A passing result covers the
selected build and suites. It says nothing about an entire game package
or a running editor.

The [disposable game test](test_assets.py) exercises a real isolated build
and suite with a tracked blob over the normal limit and a 300 GiB sparse
working file left out. It checks selection and isolation. A sparse
fixture provides no throughput measurement. Run it on Linux with
`ZERUS_TEST_BWRAP=1 python3 -B -m unittest discover -s examples/whitewh -p test_assets.py -v`.
