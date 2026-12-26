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
fixture. Other programs under that account can replace local files. The
checkpoint checksum detects corruption, not deliberate local modification.
The desktop reads the descriptor only on explicit checks, with no Python
runtime or persistent source enrollment.

Open [the test repository](../../../docs/extensions.md#try-the-local-test-repository)
when the server reports `ready`. Commands are single lines.

| Command | Effect |
| --- | --- |
| `update` | Issue the next catalog, rotating the root on the first update. |
| `revoke` | Remove the delegation. Existing installations are untouched. |
| `cut` or `tamper` | Interrupt the target body or change its bytes. |
| `restore` | Republish the current edition with its delegation and intact bytes. |
| `quit` | Stop the server and clean up its descriptor and idle state. |

Each run creates a new key and cache directory. A writer holds a nonblocking
lock through verification and, on confirmation, through the local package
commit. Cleanup leaves busy directories and unknown files alone. If a
crash leaves a descriptor behind, inspect it and verify that the previous
server has exited before moving it aside. A second server cannot overwrite it.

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
