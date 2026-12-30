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
