# Build and verify a single disposable example

These are trusted local tools for the [independent provider test](../../docs/extension-provider-qualification.md#independent-provider-test).
They run separately from the isolated module and its session operator.
No new Zerus permission is involved. Run from a trusted source tree on
Linux with Python 3.9 or later, Git at `/usr/bin/git`, a C toolchain
at `/usr/bin/cc` and an executable temporary directory.

## One real build

```sh
python3 -IB examples/provider-build/provider_build.py
python3 -IB -m unittest discover -s examples/provider-build -v
```

The fixture creates a private Git project and a detached linked worktree.
Its candidate commit contains a fixed program that sums the squares from
1 through 30. Only the exact known source bytes from that commit can
reach the compiler. A successful build runs the program in a private
directory, checks its output of 9455 and links the binary to a new name
without replacing an existing file.

For integration, the trusted caller imports `provider_build` from this
directory. It supplies the existing work request ID, a string of 1–128
ASCII letters, digits or `._:-` characters.

```python
from provider_build import fixture

with fixture() as job:
    receipt = job.build(request_id)
    value = job.verify(request_id, receipt)
```

Keep the original context alive through verification. The JSON-compatible
receipt binds the lease, request digest, commit, tree, [Git reference](../revision-desk/git-review.md#local-git-reference)
digest, binary digest and output. Verification also requires the same
worktree directory, its Git administrative directory and the links in
both directions, base, candidate, detached head, clean checkout and
binary file identity. Replacing the binary with an identical copy fails.
The operator must separately match the work request and active installation
before accepting this evidence. Treat any exception as no verified result.

Within one process and lease, concurrent identical requests share a
single build. A lost success can be read again under the same checks.
An interrupted attempt cannot be replayed. A fresh context has a different
lease and refuses earlier receipts. Exiting the context invalidates the
lease and removes the entire fixture, including its binary. Do not put
user data in these directories.

This tests local identity and point-in-time evidence. It assumes a trusted
operator, compiler, Git installation and private temporary tree. It offers
no isolation from hostile processes under the same account, durable job
recovery, remote build authority, signed attestation or deployment.

## Read real changes without building them

Run the following separately from the source repository root with its
full local history. The samples share commits. Report them separately.

```sh
python3 -IB examples/provider-build/corpus.py
python3 -IB examples/provider-build/corpus.py --sample original
```

For the [WhiteWh comparison](../../docs/whitewh-qualification.md), run
the same trusted helper from a separate clone containing
`cefaef467a2131980cadfed8ef52fb7985e4953a` and its history. A clone
made with `--no-checkout` is sufficient. Set `ZERUS` to the absolute
path to this trusted checkout and `FORK` to the separate clone.

```bash
(cd "$FORK" && python3 -IB "$ZERUS/examples/provider-build/corpus.py" --sample whitewh)
```

The helper compares the ordered list of 100 non-merge commit IDs before
reading their Git objects. It never loads provider code from that clone.
Keep this result separate from the two upstream samples and from any
actual reviewer decisions.

The default sample reproduces the provider trial at `f7cf487ad`. The
second reproduces the original Revision desk study at `c1929f228`.
Each takes 100 non-merge commits with parents and checks the SHA-256 of
the ordered full commit IDs. Missing or different history fails the test.
Only a temporary repository borrows the objects and moves a base ref.
No change is checked out, fetched, executed, approved or published.

For each change the tool reconstructs the same review reference before
and after reading. It checks availability across both trees and reads
the full old and new blobs of changed paths, including deletions, mode
changes and binary files. It verifies each Git blob ID and records a
SHA-256 over the raw change listing digest and the ordered blob batch
digest. Counts deduplicate blobs within one change. The raw listing
limit is 4 MiB and the blob batch limit is 128 MiB per change.
The command succeeds at 95 verified changes or more. This measures
readable evidence. Keep actual reviewer decisions and builds separate.

## Explicit repository authority

`repository_authority.py` is a trusted provider-side example for the disposable
build above. It uses the existing `provider_lab.session_host.Host` installation,
private SQLite ledger and operator lock. It adds no core or guest wire command.
Session authority and a successful build alone do not authorize a repository
write. The trusted caller must review and explicitly approve this separate scope:

```python
import repository_authority

reviewed = repository_authority.proposal(host, job, request_id, receipt)
# The trusted caller separately approves exactly this proposal.
token = repository_authority.approve(host, job, request_id, receipt, reviewed)
result = repository_authority.publish(host, token, job, request_id, receipt)
```

The proposal binds the current activation and program digest, repository identity,
base and candidate commits, complete original review reference, request-bound
build receipt and a single generated `refs/provider-results/<lease>` destination.
The original live build context must remain open. Every publication rechecks that
context, including the original artifact's identity and bytes. Approval is stored
outside the provider's checkpoint. A changed activation, staged switch, disable or
expiry fences publication. Rollback uses a fresh activation and inherits no grant.
`revoke(host, token)` explicitly fences an unused approval. Each work lease permits
only one approval; a new approval after a switch needs a new work lease.

Publication durably reserves an unknown outcome before attempting Git. The final
checks and Git operation hold the existing operator lock and SQLite writer lease:
a concurrent disable either fences the attempt or waits for the admitted write to
settle. Git atomically verifies the base, candidate and detached HEAD and creates
the destination only if absent, using `--no-deref`. After Git prepares and locks
all four refs, the provider separately checks that HEAD is detached, base and
candidate are direct refs, and the result name is absent (including dangling
symbolic refs). It checks the activation's deadlines again immediately before
sending commit. A failed check aborts the prepared transaction. It never moves a branch,
checks out changes, fetches or pushes. Existing refs survive refusal. An interrupted
attempt stays unknown and cannot be replayed, including after reopening the
operator or when the destination appears absent. A confirmed duplicate verifies
the evidence and destination without another write.

`status(host, token)` reads the approval ledger after the work context has closed,
including after reopening the trusted Host connection or disabling the installation.
It returns `{"status": "missing"}` for an unknown token. Existing rows return their
recorded `status` (`approved`, `unknown`, `confirmed` or `revoked`), original
`activation` and reviewed `scope`. This is retained historical evidence, not a
fresh artifact/ref verification or current write authority. It does not reopen
repository paths or inspect refs, and never promotes an unknown outcome because a
ref happens to exist. `revoke(host, token)` returns the same envelope; only an unused
`approved` row becomes `revoked`. Unknown and confirmed outcomes keep their evidence.
The existing trusted Host must be open; this API never reopens a database or path
from a token.

A concurrent installation disable can exceed the existing Host connection's SQLite
busy timeout (two seconds by default) while publication holds its writer lease.
In that case `Host.revoke()` raises a SQLite busy/locked error: disable has **not**
been acknowledged, and publication may still finish. The caller must report that
failure, retain the recorded publication outcome and explicitly retry disable after
the admitted operation settles if disable is still wanted. A timeout does not mean
the installation was fenced and never authorizes replaying publication. The status
lookup remains read-only and can observe the committed `unknown` reservation during
an in-flight attempt.

Run the focused authority tests without executing a compiler, candidate program,
CLI or agent:

```sh
python3 -IB -m unittest discover -s examples/provider-build -p test_repository_authority.py -v
```

These tests use disposable synthetic Git repositories, inert work artifacts and
the actual operator's lifecycle methods with zero native budget. They cover
explicit scope, switch and rollback, disable, expiry, original evidence, competing
refs, conditional base checks, lost acknowledgements and durable replay refusal.
The existing build suite separately tests compilation and execution. This remains
a local trusted-process proof, not a production repository service: no remote
repository authorization, hostile same-account isolation, durable work-context
recovery or power-loss qualification is claimed. Repository policy stays here in
the provider; the generic operator remains unchanged.
