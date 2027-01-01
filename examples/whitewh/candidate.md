# Test a feature after the target branch advances

Use the candidate tool when a reviewed feature commit and the local
integration branch have diverged. The candidate tool combines
whole files and prepares a detached Git worktree. The original checkout,
its index and every branch stay in place. The [release workflow](publication.md)
requires a separate decision to move the target after a full passing run.

## Check eligibility

* Use a trusted local Git repository and a full lowercase SHA-1 or SHA-256
  feature commit ID. There must be a single merge base. The feature must
  be a direct, single-parent child of that base. For a direct child of the
  current target use the ordinary [landing queue](operator.md#queue-a-reviewed-local-fast-forward).
* The two sides can change different paths or make identical changes
  to the same path. Each comparison includes the executable bit and blob
  identity. At least one feature change must still contribute to the
  result. Divergent edits to one file, including deletion against an edit,
  require resolution on top of the target and review of a new direct child.
* The tool rejects combinations with both added and deleted paths, even
  across sides. Those changes could represent a rename. Case, Unicode
  and file-versus-directory collisions across all three versions also
  stop preparation. Only regular files are supported. Each tree must fit
  the [source limits](workspace.md), the bounded Git listing and 4,096
  directories including the root.

## Prepare one candidate

Keep exclusive control of the repository, its configuration and the
candidate directory during creation. Set `REPO` to an absolute checkout
root, `FEATURE` to the reviewed commit ID and `ROOT` to an existing private
directory you own (mode 700) outside all checkouts and operator data.
Choose an unused key. Run in Bash from the kit root.

```bash
tool=examples/whitewh/candidate.py
branch=refs/heads/integration
key=task-21
candidate=(--repo "$REPO" --branch "$branch" --feature "$FEATURE"
           --root "$ROOT" --key "$key")
python3 -IB "$tool" plan "${candidate[@]}"
```

Planning is read-only. Check `scope.old` against the intended integration
tip, `scope.feature`, `scope.merge.base`, the file and byte counts and
`scope.path`. Review both changes from that base. The `applied` count
covers feature changes to incorporate. The `identical` count covers
changes already made on both sides. Record the predicted Git tree
`scope.merge.tree` and commit `scope.head`. Set `CANDIDATE_SCOPE` to
the reviewed `scopeSha256`.

```bash
python3 -IB "$tool" create "${candidate[@]}" --scope "$CANDIDATE_SCOPE"
```

Creation reserves `$ROOT/.whitewh-$key` before writing any Git objects.
It writes the predicted trees and an unsigned commit with parents
`[old, feature]` in that order. Both Git identities use the synthetic
WhiteWh Candidate name and a reserved example address. The timestamp
is one second after the later parent. The tool registers a detached
worktree, populates only its index and writes verified raw blobs.
It never invokes checkout filters, project merge drivers or build commands.

On an interrupted create or `inspect_candidate_no_retry`, retain the
marker and inspect the repository and worktree. Objects or a partial
worktree may exist. Never replay that creation. Keep the marker and
checkout through testing and the landing decision.

## Test and review the exact result

Require `status=created` and confirm the predicted commit. Make the
candidate available for review. On an installed team, use the candidate
checkout for [Build and the local update](console.md#update-a-local-branch-after-a-merge)
in Zerus. Verify the commit, both parents and the measured tree. No
separate scheduler or second team is needed.

For the Linux source operator, at the Build gate set `HEAD_ID` to
`scope.head`, `TICKET` to the original Build ticket and use the approved
operator and [recipe](runner.md). A new source candidate requires a
fresh review and build.

```bash
build=(--operator "$OPERATOR" --ticket "$TICKET" --repo "$ROOT/$key"
       --head "$HEAD_ID" --recipe "$RECIPE" --full)
python3 -IB examples/whitewh/runner.py plan "${build[@]}"
# Set BUILD_SCOPE to this build's reviewed scopeSha256.
python3 -IB examples/whitewh/runner.py run "${build[@]}" --scope "$BUILD_SCOPE"
```

After an applied pass, continue the workflow through Lead. At Land,
reserve exclusive checkout use. The target branch must be checked
out nowhere. Name the original feature commit explicitly.

```bash
queue=examples/whitewh/integration.py
land=(--operator "$OPERATOR" --ticket "$TICKET" --repo "$REPO"
      --branch "$branch" --merge-from "$FEATURE")
python3 -IB "$queue" plan "${land[@]}"
# Check both parents and the measured tree. Set LAND_SCOPE to this new approval digest.
python3 -IB "$queue" queue "${land[@]}" --scope "$LAND_SCOPE"
```

Use [advance and delivery](publication.md) to complete the local update.
The branch must still point at the reviewed first parent. If the target
changes, follow the return procedure and test a new candidate. An
unknown Git outcome always requires inspection. Nothing pushes to a remote.
