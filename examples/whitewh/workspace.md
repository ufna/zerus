# Prepare a selective build from a shared checkout

When two workers edit the same checkout, a maintainer can export one
worker's finished files over a known commit. [workspace.py](workspace.py)
reads the **whole working copy of each selected file**. All other paths,
bytes and executable bits come from the pinned commit. Unrelated edits,
staged versions, deletions and untracked files stay out. If two people
edited the same file, review their combined changes before including it.

For a game whose complete Git tree exceeds the archive limits, the
[Linux runner can build a selected working set](assets.md#build-a-working-set-in-a-large-shared-game).
To move one file between two approved source slots, use the
[SSH exchange](sync.md). Each transfer creates a new file.

The output is an uncompressed source tar. A digest identifies its bytes.
Build and test it separately. The tool runs no project code and sends no
decision to [WhiteWh](README.md#choose-the-build-gate-before-approval).

## Review first

Use the reviewed source kit on Linux with Python 3.9+ and Git at
`/usr/bin/git`. Trust the local repository and its Git metadata. Supply
its absolute, canonical checkout root in `REPO` and the independently
reviewed full lowercase commit ID at HEAD in `HEAD_ID`. Choose a **new**
`.tar` path in `OUT` under an existing private directory you own
(mode 0700), outside any checkout. Use a local filesystem that supports
hard links. Keep that directory under your control.

From the kit root, replace the two example paths with the exact files
you reviewed. This Bash example keeps the arguments together.

```bash
inputs=(--repo "$REPO" --head "$HEAD_ID" --out "$OUT"
        --file src/parser.rs --file tests/parser.rs)
python3 -IB examples/whitewh/workspace.py plan "${inputs[@]}"
```

`plan` hashes the complete proposed archive without creating it. Check the
repository, HEAD, tree, destination, every selected path, original Git blob
ID and new SHA-256 against the bytes you reviewed. Check the file count,
size and predicted `artifactSha256`. Set `SCOPE` to the **scopeSha256** of
that exact proposal. It also binds the checkout, selected file identities
and output directory.

```bash
python3 -IB examples/whitewh/workspace.py write "${inputs[@]}" --scope "$SCOPE"
sha256sum -- "$OUT"
```

Compare the result with `artifactSha256` before using the tar. `write`
rechecks the proposal, writes and reads back a private staging file,
rechecks its inputs and publishes by an exclusive hard link. It never
replaces an existing path. After an interruption inspect the destination
against the reviewed digest. A changed input needs a new review. The
tool leaves the index, refs and working files alone. Paths start at the
repository root. Unpack only into a new empty directory.

## Limits

* Select 1–16 distinct, modified regular files already in HEAD. Use exact
  checkout-relative paths. Each change can be up to 4 MiB, 16 MiB combined.
  Additions, removals, permission-only changes and partial-file edits need
  a different base commit or a separate workflow.
* The source limit is 16,384 regular files, 16 MiB per blob and 256 MiB in
  total. The tar limit is 320 MiB. The companion uses raw Git blobs without
  filters or archive substitutions. Git LFS pointers remain pointers.
* Use a complete local checkout or a linked worktree with an absolute
  Git directory marker. The tool rejects symlinks in HEAD or on selected
  paths, selected hard links, submodules, ambiguous names, alternate object
  stores, replacement refs, shallow and partial clones, and some custom
  Git configurations. Other workers can keep editing unrelated files.
  There is no filesystem lock.
* No builds, installs, agent calls, network fetches or test attestations
  occur. Keep the approved proposal with your independent build evidence.

To run the disposable repository tests from the kit root, use
`python3 -B -m unittest discover -s examples/whitewh -p test_workspace.py -v`.
