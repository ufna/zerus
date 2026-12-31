# Select tracked edits for a shared build

Use [selection.py](selection.py) to find which files inside a reviewed
scope currently differ from a pinned Git commit. It works in a full local
checkout or a linked worktree. It reads no session history, invokes no
build and submits no decision.

**Review earlier edits first.** The comparison includes every difference
between HEAD and the current working bytes of an approved file. It cannot
tell who made a change or when it was made. A file edited by two people
contributes both edits. Choose exact paths or a separate worktree when a
directory includes other work.

## Review a selection

Use a trusted local repository and its Git metadata on Linux. From the
verified kit root, set `REPO` to the canonical absolute checkout root and
`HEAD_ID` to the full lowercase commit ID independently reviewed at HEAD.
Each `--path` names one exact file or a directory prefix ending in `/`.
Names are relative to the checkout root and compared literally.

```bash
python3 -IB examples/whitewh/selection.py \
  --repo "$REPO" --head "$HEAD_ID" --path src/parser/ --path tests/parser.rs
```

Inspect the JSON privately. `files` is the sorted list for an overlay.
`scope` identifies the checkout, commit, approved paths and indexed
membership. Its `changes` entries give each working file's identity,
byte count, SHA-256, original blob ID and committed mode. Overlapping
paths include each file once. `scopeSha256` identifies this selection.

Pass only the reviewed names to [workspace](workspace.md) or the
[build runner](runner.md) using one `--file` per file. Review the build
proposal and approve its own digest separately. A [publication
build](publication.md) requires committed source without overlays.
Stop other writers during review and build planning. If anything changes,
repeat selection and check the new proposal. No checkout lock spans these
commands.

In Python, call `selection.select(root, head, paths)` with a `Path` or
string root and a list or tuple of paths. It returns a sorted list of
changed tracked filenames. `selection.review(root, head, paths)` returns
the complete CLI result. Both raise `workspace.ReviewError` on an
ineligible or uncertain selection. The CLI exits with status 2 and a
short error code. A clean selection reports `no_changes`. Never replace
a failed selection with an implicit build of the base commit.

## What qualifies

* Each approved name must match HEAD. Membership must agree with the
  index. Conflicts, skipped or assumed-unchanged entries, an index lock,
  additions, deletions and untracked files within the scope reject the
  whole selection. This includes ignored files and untracked directories
  under a requested prefix, even when empty. Git reports a new directory
  as one entry. Narrow the scope to reviewed exact names when necessary.
* The selector compares raw Git blobs with working files. Staged content
  is never substituted for working bytes. A staged edit restored to HEAD
  on disk contributes no overlay. Checkout filters, external diffs and
  filesystem monitor helpers are excluded.
* Regular files with the committed executable status are eligible.
  Executable status changes, special mode bits, working symlinks, hard
  links, nested repositories and unsupported committed entries fail
  closed. The runner uses the committed file mode.
* The scope is limited to 32 paths and 512 matched tracked files, with
  64 MiB of matched content per side. Every inspected working file must
  fit 4 MiB. The result must contain 1–16 changes, at most 16 MiB total.
  The selector never truncates an oversized result.
* The [workspace limits](workspace.md#limits) apply to the pinned source,
  including a maximum of 16,384 files and 256 MiB. The selector checks
  the bounded tree manifest and reads working bytes only for matching
  names. Git lists index and untracked names under the requested paths.
  Membership, HEAD, checkout identity and working file stamps are checked
  again before returning.

Run the disposable repository tests with
`python3 -B -m unittest discover -s examples/whitewh -p test_selection.py`.
