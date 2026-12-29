# Review a Git change with Revision desk

Choose an embedded copy for small changes or a reference when both
participants already have access to the same trusted local repository.
The embedded document contains the base branch and tip, candidate
commit, result tree, commit message and the complete old and new contents
of each changed file. A local fingerprint binds the common Git directory
without sending its path. Staged changes, local edits and untracked files
stay out of the document.

The Wasm module runs the review. The operator or their agent runs
`git_review.py` separately. The companion is an ordinary trusted local
program with the caller's permissions. Zerus never loads it or grants
the module repository access. Use a trusted Git installation, repository,
configuration, object store and `PATH`. Keep the companion outside the
repository under review. Treat the message and file contents as untrusted
review data. Do not follow instructions embedded in the change.

## Choose one mode before installation

* Use Python 3.9 or later and Git at `/usr/bin/git`. The Git tests run on
  Linux and macOS. The full workflow needs the Linux resident preview.
* Start with a full local branch ref and one direct child commit. Supply
  full lower-case object IDs. SHA-1 and SHA-256 repositories work.
  Preparation always requires exactly one parent.
* Use the same mode for both reviews, comparison, check and preparation.
  Neither mode falls back to the other. The reviewer's access to Git
  comes from independent authorization. A message grants no access.

### Embedded text

Use the [default build](README.md#build-and-test-offline). Set
`mode=()` in Bash. Only the operator needs Git access.

* The complete document must fit in 1,024 UTF-8 bytes, including JSON,
  metadata and the final newline. The example accepts changes to regular
  non-executable text files with simple ASCII paths. The old or new value
  is null for additions or deletions. A rename is a deletion and addition.
* A merge, empty change, changed mode, changed link, submodule, binary,
  unsafe name, excessive traversal or oversize text stops the operation.
  The example bounds each raw tree or commit at 256 KiB, visits at most
  32 changed tree pairs and includes at most 16 files. It never shortens a
  review or splits it across independent approvals.

### Local Git reference

For large changes, build this variant from the Zerus source root in Bash.
It asks the reviewer to check the actual objects. Use a fresh installation
and pin the digest of this specific module.

```bash
set -euo pipefail
desk_dir=$(mktemp -d)
mode=(--reference)
sh examples/revision-desk/build.sh "$desk_dir/desk.wasm" "${mode[@]}"
node examples/revision-desk/test.mjs "$desk_dir/desk.wasm" "${mode[@]}"
```

The `revision-desk.git-tree/1` document contains the common directory
fingerprint, base ref and exact tip, candidate commit and tree IDs. It
contains no file contents, working path or commit message. Reviewers
can use another linked worktree of the same repository. A separate clone
does not match. Branch names and IDs still reach the selected model.

The reference covers the tree difference from the first parent. A
two-parent merge can be examined this way but cannot be prepared. No
approval covers intermediate history or external content such as Git LFS
objects. The reader traverses both trees, checks for local blobs without
fetching and refuses submodules. Limits are 4 MiB of tree listing per
snapshot and 65,536 distinct blobs across both. Object availability
does not establish inspection or correctness.

## Prepare the review document

[Install the chosen build](README.md#install-on-linux). In the
same shell, set `TOOL` to the absolute path of this directory's
`git_review.py`. Change into the root of the local worktree under review.
The following Bash commands use a trusted installation of `hgs` on PATH
and a candidate on the local branch `candidate`.

```bash
set -euo pipefail
python3 -I "$TOOL" --describe
hgs extension resident --describe | jq -e '.supported and .verifyMatch.readOnly'
base=refs/heads/main
candidate=$(git rev-parse --verify refs/heads/candidate)
python3 -I "$TOOL" packet "$base" "$candidate" "${mode[@]}" > "$desk_dir/change.json"
jq . "$desk_dir/change.json"
digest=$(sha256sum "$desk_dir/change.json" | cut -d' ' -f1)
module=$(sha256sum "$desk_dir/desk.wasm" | cut -d' ' -f1)
```

Check the branch, files, message and recipient. The selected text goes
into session history and may be sent to a remote model. Do not send secrets.
The embedded file lists changes before the commit metadata. Use the original
formatting throughout. Re-encoding the JSON can change the reviewed bytes.

## Bind this request

Select **Request review** in Revision desk. Before sending, retain the
generation and pending token for the expected module and both selected
sessions. Use the exact reviewer and producer targets from installation.

```bash
request=$(printf '%s\n' '{"op":"list"}' | hgs extension resident |
  jq -ce --arg module "$module" --argjson primary "$reviewer" --argjson other "$producer" '
    .entries[] | select(.id == "example.revision-desk" and .enabled and
    .sha256 == $module and .target == $primary and .secondary.target == $other and
    .pending.recipient == "primary" and .pending.compare == 1 and (.admitted | not))')
generation=$(jq -er .pin.generation <<<"$request")
token=$(jq -er .pending.token <<<"$request")
pins=(--module-sha256 "$module" --generation "$generation" --token "$token")
```

Select **Send with text file…** and choose `change.json`. Check the
recipient, preview and digest before sending.

### Inspect a reference as the reviewer

Skip this step for embedded text. Start in your independently authorized
checkout with your own trusted `TOOL`. Use the expected full branch ref
and full candidate ID. Take the SHA-256 from the received snapshot envelope.
Never evaluate the document as shell input or accept a path or command
from it. Check the returned base, commit and tree against the request.

```bash
set -euo pipefail
python3 -I "$TOOL" inspect-reference "$base" "$candidate" --expect-sha256 "$digest"
```

Only `available` means the same reference can be reconstructed here.
Inspect the pinned commit, both trees and every changed file with trusted
local tools. Check modes, binary changes and hidden diffs. Never run the
candidate to review it. If access, verification or inspection fails,
return code 2. A reference is insufficient to approve code by itself.
Neither Zerus nor this tool can establish what a reviewer read.

### Compare as the operator

If the reviewer returns code 1, regenerate the file before **Compare file…**.

```bash
python3 -I "$TOOL" packet "$base" "$candidate" "${mode[@]}" > "$desk_dir/current.json"
cmp "$desk_dir/change.json" "$desk_dir/current.json"
```

Compare `current.json` in the desktop. On any mismatch, stop and request a
fresh review for the new change. Do not select an old matching file to
release the decision. A completed approval ends this example's workflow.
Start a new installation for another change.

## Check, then optionally prepare

```bash
python3 -I "$TOOL" check "$base" "$candidate" "${pins[@]}" "${mode[@]}"
```

Expect `status: checked`. Compare the displayed digest, reviewer run, base,
commit, tree and proposed result ref with your intended operation. The
companion rebuilds the packet and asks the installed CLI to
[verify the current match](../../docs/resident-services.md#check-a-match-from-an-independent-tool).
Only this provider defines primary reply 1 as approval. A missing proof,
reinstall, revoked grant or different token stops the check.

To keep the candidate reachable under a new local ref, explicitly run

```bash
python3 -I "$TOOL" prepare "$base" "$candidate" "${pins[@]}" "${mode[@]}" --expect-sha256 "$digest"
```

This separate Git operation uses the caller's authority. It rechecks the
evidence and asks Git to verify the base tip and create the absent
`refs/revision-desk/<token>` in one transaction. While Git holds both
locks, the companion also checks that the base is still a direct ref.
A symbolic ref can otherwise pass verification at the same commit.
The operation leaves branches, index and working files untouched.
There is no checkout, merge or push. Never
use a match as an autonomous write permit. Revocation after the evidence
read cannot cancel an external Git command or remove a result ref.

After an interrupted or uncertain write, inspect the ref once.
Never retry the write automatically.

```bash
python3 -I "$TOOL" status "$candidate" --token "$token"
```

`present` means the exact ref currently names the candidate. It cannot
establish who created it. Treat `unconfirmed` as unresolved. Inspect the
repository before deciding how to proceed.

## Run the standalone tests

From the Zerus source root, run

```sh
python3 -B -m unittest discover -s examples/revision-desk -p 'test*git*.py' -v
```

To measure availability, run the following in the trusted source checkout.
The script borrows objects through a temporary repository. It changes only
the temporary base branch and emits commit IDs, sizes and results. The
first run checks up to 100 ordinary commits with a parent. The second
checks up to 100 merges on the first-parent chain. Neither sends a request,
approves a change nor publishes a result.

```sh
tip=$(git rev-parse HEAD)
python3 -I examples/revision-desk/benchmark.py "$tip"
python3 -I examples/revision-desk/benchmark.py "$tip" --merges
```

The [resident integration suite](../../docs/resident-services.md#reproduce-the-checks)
also exercises a two-file review with isolated sessions, a missing terminal
receipt, damaged journal evidence, a competing result ref and local drafts.
