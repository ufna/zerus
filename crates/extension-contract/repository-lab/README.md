# Extension repository rehearsal

This is a developer fixture for one synthetic publisher and one delegated
namespace, `orbit`. It starts a disposable HTTP mirror on IPv4 loopback,
runs a real [python-tuf Updater](https://theupdateframework.readthedocs.io/en/latest/api/tuf.ngclient.updater.html)
against it, then passes the verified bytes to the Rust catalog validator.
The default mode never enrolls a source in Zerus, reads an account, installs a package
or changes the desktop. The live application has no dependency on Python.

## Run on Linux or macOS

Use the repository Rust toolchain, Bash, Python 3.11 or later and `uv`.
From the checkout root, run

```sh
bash crates/extension-contract/repository-lab/run.sh
```

Set `PYTHON` to an installed interpreter if necessary. Reuse an existing
`CARGO_TARGET_DIR` if available. The script builds the locked catalog
example, creates a temporary environment and installs hash-pinned wheels.
Preparation can use package registries. With warmed caches, set
`CARGO_NET_OFFLINE=true UV_OFFLINE=1` for an offline run. The rehearsal
itself only uses the mirror it created. It accepts no remote URL, trust
material, real publisher input or destination path.

The tests run first. A successful command then writes one JSON array to
standard output. Each row gives the case, the last accepted edition,
HTTP request count and whether a target request reached the mirror. A
`verified` result means the bytes were returned for review. Other results
name the expected refusal stage. An unexpected result, a changed checkpoint
after failure or an unexpected target request fails the command.

## Compare the two clients

```sh
bash crates/extension-contract/repository-lab/run.sh compare
```

This runs the same cases through the Python updater and the
[native Rust client](../../extension-repository/src/lib.rs). Each has
its own private state. Each row adds a `native` result. The refusal stage,
last accepted edition and target request decision must agree. Request
counts can differ because Rust fetches all current roles on each check.
The desktop and the comparison driver use the same Rust client.
Compare mode also builds the `repository-session` example and tests
remembering and forgetting a source across separate native processes.

The client uses the prerelease
[rust-tuf Database](https://docs.rs/tuf/0.3.0-beta14/tuf/database/struct.Database.html)
with the fixture's `1.0.0` metadata and consistent snapshots. It accepts
only one terminating delegation for `orbit/catalog.json`, with no top-level
override. Metadata is capped at 32 KiB per file. Rust records version and
digest checks for verified roles, keeps snapshot version floors and replays
up to eight consecutive root updates from the initial anchor. Its private
checkpoint is limited to 768 KiB. A failed target can still advance verified
metadata. The publisher edition advances only on a complete check.

## Connect a local desktop

```sh
bash crates/extension-contract/repository-lab/run.sh serve
```

The interactive fixture writes a private `~/.zerus-extension-lab/connection.json`
with the bootstrap root, publisher public key and local port. Run the server
and desktop under the same account. The test trusts that account and the
fixture. Other programs under that account can replace local files.
Checksums detect accidental corruption. The desktop reads the descriptor
only on explicit checks. Running the server never enrolls a source.

Open [the test repository](../../../docs/extensions.md#try-the-local-test-repository)
when the server reports `ready`. Compare its full `source` value with the
desktop before remembering a source. This fingerprint is the lowercase
hex SHA-256 digest of the original bootstrap bytes followed by the
publisher's 64 ASCII hex characters. It stays constant through a root
rotation and a change of port. Each command is a single line. Both server
modes report JSON lines with `status`, `source`, `edition` and `revoked`.

| Command | Effect |
| --- | --- |
| `update` | Issue the next catalog, rotating the root on the first update. |
| `revoke` | Remove the delegation. Existing installations are untouched. |
| `cut` or `tamper` | Interrupt the target body or change its bytes. |
| `restore` | Republish the current edition with its delegation and intact bytes. |
| `quit` | Stop the server and clean up its descriptor and idle state. |

Each `serve` run creates a new key and cache directory. A writer holds a nonblocking
lock through verification and, on confirmation, through the local package
commit. Cleanup leaves busy directories and unknown files alone. If a
crash leaves a descriptor behind, inspect it and verify that the previous
server has exited before moving it aside. A second server cannot overwrite it.

## Restart with the same publisher

```sh
bash crates/extension-contract/repository-lab/run.sh serve-saved
```

Use this mode to check a remembered source after quitting and reopening
the fixture. It uses the same connection file as `serve`, so stop any
running fixture first. The first run signs four releases in memory.
Only the signed public data, publisher public key and a checksum are saved.
The single bundle is capped at 128 KiB, has mode 0600 and lives under
`~/.zerus-extension-fixture/` with mode 0700. The private signing keys
are discarded after generation. Each durable command renames the bundle
under an exclusive lock. Its contents stay identical.

1. Start at edition 40. Check the source fingerprint and choose whether
   to remember it in the desktop.
2. Enter `update`. Check edition 41 and the rotated root. Enter `quit`
   and run the same command again. The new port serves edition 41 with
   the original source fingerprint.
3. Enter `replay` to offer the original release temporarily. A client
   that already verified edition 41 should reject the older metadata.
   Enter `restore` to return to the saved stage.
4. Enter `revoke`. Check the missing delegation. Even after a restart,
   the delegation stays revoked until you enter `restore`. This last
   durable step reauthorizes edition 41 with newer metadata.

The durable sequence runs once, in order. An out-of-order command reports
`error` and leaves the saved stage unchanged. The temporary faults
`cut`, `tamper` and `replay` never change the saved stage. The first
`restore` after a fault clears the fault, preserving any saved revocation.
Restarting during a fault also returns to the saved stage.

### Expiry and recovery

The saved fixture expires **12 hours after edition 40's signed issue
time**. This time includes a one-minute allowance for clock skew.
Expiry stops a running fixture or refuses startup with
`{"status":"error","reason":"expired"}`. A corrupt, incomplete, linked
or unsafe bundle also blocks startup. The server never renews keys or
resets the saved stage automatically.

To start over, quit the fixture and verify that no other fixture is
running. Inspect `~/.zerus-extension-fixture/` and move that directory
aside under an unused name. If a crash also left a descriptor in
`~/.zerus-extension-lab/`, inspect it and its matching
`session-<SHA-256 of bootstrap bytes>` directory. Only after confirming
no check or installation still holds the writer lock, move these stale
fixture entries aside. Keep the desktop's saved history separate.
If you previously remembered the old source, use the desktop's forget
action for that exact fingerprint. Run `serve-saved` again, compare
the new fingerprint and explicitly choose whether to remember it.
Existing installations retain their own publisher pins.

## Rehearse loss of the original keys

Remember the first server and stop it. Run the following command and
copy the full `source` from its terminal for this controlled exercise.

```sh
bash crates/extension-contract/repository-lab/run.sh serve-recovery
```

The replacement has separate keys and editions 42 and 43. It uses
`~/.zerus-extension-recovery/` and the same expiry and restart rules
as the original fixture. It never replaces the original bundle.
[Review the replacement in Zerus](../../../docs/extensions.md#replace-lost-test-keys).
Compare mode exercises wrong fingerprints, an equal edition, a changed
offer, a restart and an obsolete Forget request after revocation.

## What the rehearsal checks

| Scenario | Expected behavior |
| --- | --- |
| First fetch or exact repeat | Verify both layers every time. Keep edition 40 for identical bytes. |
| Missing or expired timestamp, wrong snapshot | Stop before requesting the target. |
| Broken connection or changed bytes | Keep edition 40. An explicit complete retry can accept 41. |
| Older metadata or older publisher edition | Enforce both histories independently, including after recreating the client. |
| Same number with changed file bytes | Reject the conflict even when the canonical signed contents still verify. |
| Expired, wrong-author or wrong-namespace target | Reject the edition despite current repository metadata. |
| Dual-signed publisher transition | Leave the publisher unchanged. The manual desktop path requires separate approval. |
| Oversized signed target length | Stop before downloading the body. |
| Revoked delegation | Ignore still-available delegated files. Reject a replay of the previously valid index. |
| Two root changes | Require the missing intermediate root. Accept 42 once both updates verify in order. |
| Restart and unendorsed root | Replay valid local root history from the original bootstrap. Reject an unendorsed change and verify again when the mirror is restored. |

Separate tests exercise refusal of redirects, interrupted and stalled
responses, invalid paths, wrong initial trust, concurrent writers, lost or
malformed history and a failed checkpoint replacement. A newly verified
metadata version can remain in the TUF cache even if a later check fails.
The publisher checkpoint advances only after both layers succeed. A failed
refresh returns no review bytes. A file in the metadata cache never grants
installation authority.

## Boundaries

* The fixture generates independent in-memory keys for the repository
  roles, the delegated namespace and the catalog publisher. The client
  receives the initial root and publisher key directly from the test.
  The mirror never selects either anchor.
* The transport uses the exact numeric loopback address, ephemeral port
  and allowlisted paths, with no redirects or environment proxy discovery.
  Each refresh permits 32 requests and 2 MiB of response bodies in total.
  The target cap is 256 KiB. Socket deadlines are one second per request
  and ten seconds per refresh. Rust subprocesses have a separate timeout.
* In the Python rehearsal one writer owns a private temporary directory. TUF manages its metadata
  there. The fixture atomically replaces a single checkpoint binding the
  initial root and publisher to the last sequence and file digest. The
  temporary directory, including its history, is discarded after the run.
  A restart here recreates the updater within that directory.
* This checks the update protocol under controlled conditions. It does
  not qualify a production mirror, persistent power-loss recovery,
  cross-machine behavior, global revocation or clock accuracy. Before any
  public source is enabled, see the [desktop requirements](../../../docs/extensions.md#requirements-for-a-future-repository).
  Root rotation and publisher handover have different approval rules.

To refresh the development-only lock after reviewing the dependencies, run
the following command from this directory and recheck both platforms.

```sh
uv pip compile --no-header --python-version 3.11 --generate-hashes --only-binary=:all: \
  --default-index https://pypi.org/simple requirements.in -o requirements.txt
```
