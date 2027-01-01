# Exchange a working file between two computers

Use [sync.py](sync.py) with a [Linux source operator](control.md) to
send a reviewed file to a remote teammate or bring one back. Each
transfer creates **one new file** in an existing folder. Use a separate
name for every revision. Compare and integrate it yourself. Existing
edits, tracked deletions, commits, branches and the index stay intact.
No mirror runs in the background.

## Pin both checkouts

Use the same reviewed kit on both computers. The peer can run Linux or
macOS with Git at `/usr/bin/git` and Python 3.9+ at `/usr/bin/python3`.
Use the kit from a trusted location outside any working folder. The
operator and peer run with your own account access. Verify the SSH
configuration, alias, host key, machine ID, kit and accounts privately.
The operator uses the approved alias with batch mode and strict host
key checking. It disables port forwarding, SSH agent forwarding, X11
and connection sharing.

Use two complete Git checkouts on the same HEAD. Normal checkouts and
[linked worktrees](workspace.md#limits) are supported. Keep Git metadata
and the selected directories under your control. Choose absolute canonical
paths. On macOS use the resolved path, including `/private` where applicable.

Before [installing the operator](control.md#prepare-a-review), run this
command in the peer's kit with `REMOTE_REPO` set to its checkout root.

```bash
peer=examples/whitewh/sync_peer.py
python3 -IB "$peer" inspect --repo "$REMOTE_REPO"
```

Check the returned `head` and `repo`. Put the returned `expected_directory`
pair inside the remote slot beside `folder`. Add the trusted SSH `alias`
beside `machine` on its target. The operator pins the local slot's
directory during installation. A missing pin requires a fresh installation
approval. Number the slots from 1, starting with the Lead.

## Send a file from Linux

This example sends the local file `Content/Maps/hangar.umap` in slot 2
to a **new** file `Inbox/hangar-v1.umap` in remote slot 3. Create
`Inbox` on the peer beforehand. On Linux, inspect the source and choose a
new request ID. Keep the ID and subsequent review in private storage.

```bash
python3 -IB examples/whitewh/sync_peer.py inspect --repo "$REPO" \
  --read Content/Maps/hangar.umap
REQUEST=$(python3 -IB -c 'import secrets; print(secrets.token_hex(16))')
```

Check the complete working file, including edits by other people. Set
`BYTES` and `SHA` to its length and SHA-256. Set `HEAD_ID` to the full
commit, `MACHINE` to the remote owner's verified UUID, `GENERATION` to
the current operator generation and `EXPIRES` to a Unix timestamp within
24 hours and the installation deadline. On the peer, choose a **new**
`STORE` path under a private directory you own, mode 0700, outside Git.
Prepare this single-use offer with those values and the original `REQUEST`.

```bash
umask 077
python3 -IB "$peer" prepare --store "$STORE" --repo "$REMOTE_REPO" \
  --machine "$MACHINE" --generation "$GENERATION" --request "$REQUEST" \
  --head "$HEAD_ID" --expires "$EXPIRES" --create Inbox/hangar-v1.umap \
  --bytes "$BYTES" --sha256 "$SHA"
```

On Linux set `PEER` to the trusted **absolute remote path** of
`examples/whitewh/sync_peer.py` and `STORE` to that exact remote
directory. Planning contacts the peer to check the offer and the
destination. The SSH command runs the selected peer script, so verify
its location before planning. File bytes move only after approval.

```bash
tool=examples/whitewh/sync.py
job=(--operator "$OPERATOR" --request "$REQUEST" --peer "$PEER" --store "$STORE"
     --head "$HEAD_ID" --from-slot 2 --to-slot 3
     --source Content/Maps/hangar.umap --destination Inbox/hangar-v1.umap)
python3 -IB "$tool" plan "${job[@]}"
```

Verify the generation, machines, slots, SSH route, repository and
checkout identities, paths, source digest, byte count and expiry.
Compare `scope.offer` with the peer's original response. Set `REVIEWED`
to this plan's `scopeSha256`. Submit once.

```bash
python3 -IB "$tool" send "${job[@]}" --scope "$REVIEWED"
```

A `created` receipt binds the request, scope, offer, SHA-256 and length.
It confirms a verified publication at that time. A later editor can
change the result. Inspect the received file before using it.

## Bring a file back

Choose a new request ID, expiry and store. On the peer, use the same
`prepare` command with `--read Inbox/hangar-v1.umap` in place of
`--create`, `--bytes` and `--sha256`. Review the returned source digest.
On Linux, use the new store and request with `--from-slot 3 --to-slot 2
--source Inbox/hangar-v1.umap --destination Inbox/reviewed.umap`.
Run `plan` and `send` with the new approval. The Linux operator drives
both directions.

## Interrupted transfer

Use the original installation and request. Never resend an uncertain
request or use a new ID to resolve one.

```bash
python3 -IB "$tool" status --operator "$OPERATOR" --request "$REQUEST"
python3 -IB "$tool" recover --operator "$OPERATOR" --request "$REQUEST"
```

`status` reads only the local journal. For an unresolved upload,
`recover` can read an existing publication receipt on the approved
peer while the operator is active. It cannot transfer or publish
anything. The local recipient of a download keeps its own receipt.
Exit 0 confirms a result, 1 means `missing` or `unknown`, and 2 means
the check or operation failed. A matching file alone cannot prove
who created it. Inspect the original files, any remaining
`.whitewh-*` staging names and the two journals privately. Preserve
unconfirmed data for manual review.

## Limits

* One owned regular file up to 512 MiB, streamed in blocks up to 1 MiB.
  Allow room for one private frozen copy in the sender's `/tmp` and one
  staged file beside the destination. The receiver checks the stream,
  reads the staged content back, publishes with an exclusive hard link
  and verifies the final bytes. Use local filesystems with reliable
  directory sync and hard links. The channel timeout is ten minutes.
* Both paths are relative to the checkout root, up to 512 characters
  and 16 components. Start each component with an ASCII letter or digit.
  Use at most 120 characters per component, with spaces, dots,
  underscores and hyphens allowed after the first character. Avoid
  consecutive dots and trailing spaces or dots. Files on either side
  may be tracked or untracked sources. A destination must be absent
  from disk, HEAD and the index. The new file is private, mode 0600.
* Keep the chosen paths stable through confirmation. Use individually
  owned folders and files without group or public write permissions.
  Symlinks, nested checkouts and hard-linked sources are refused.
  The operator rechecks its installation before transfer and publication.
  Revocation cannot recall bytes already admitted. No session action,
  build verdict, checkout switch or Git publication occurs.

## Disposable checks

Run `python3 -B -m unittest discover -s examples/whitewh -p test_sync.py -v`
in the kit. To include a real round trip, set `WHITEWH_TEST_SSH_ALIAS`
to a trusted Linux or macOS test computer with verified noninteractive
access. The test sends reviewed Python modules and a synthetic Git
bundle to a temporary directory, scripts both session owners, exercises
the real transfer commands and removes the fixture on exit.
