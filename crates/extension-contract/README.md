# Check a Zerus extension offline

A schema 1 package is a single UTF-8 JSON file. It selects views already
implemented in Zerus. The desktop computes the values and draws the controls.
Packages receive no session rows, messages or credentials and cannot run code.

The `check` example uses the desktop's manifest validator. It reads a regular
file or standard input, checks the declared capabilities and prints a report.
It does not install anything. Run these commands from the repository root
with Rust 1.100 or later and the locked dependencies already in Cargo's cache.

## Start with one counter

Save this example as `active.json`.

```json
{
  "schema": 1,
  "id": "studio.active",
  "version": "0.1.0",
  "requires": {
    "extensions": 1,
    "features": ["overview.metric/1", "overview.active/1"]
  },
  "contributes": [
    {
      "id": "active",
      "slot": "overview.metric/1",
      "query": "overview.active/1",
      "scope": "selection"
    }
  ],
  "permissions": ["overview.active.read/1"]
}
```

```sh
cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- active.json
```

A successful check exits with 0 and prints one JSON line. Compare
`features` with `requires.features` and `permissions` with `permissions` in
your manifest. The checker derives both lists from the contributions and
requires an exact match, including order. For the counter above, the result
is shown here with line breaks for readability.

```json
{
  "id": "studio.active",
  "version": "0.1.0",
  "digest": "ebf0e6eedaf74aa6fc845ddf72cbcd9c9c7219a33b6f3f16d251874e92a29074",
  "features": ["overview.metric/1", "overview.active/1"],
  "permissions": ["overview.active.read/1"]
}
```

To try it in the desktop app, open **Settings → Extensions → Local packages →
Import JSON…**. Select the original manifest and choose **Review package**.
Compare the ID, version, contributions and fingerprint. Choose **Install**,
then **Enable**. In Overview, make sure **Extension metrics** is visible under
**Customize Overview**.

## Choose capabilities

Use one to four contributions, each with a unique ID and a unique query.
Every scope is `selection`. Overview totals cover the window's computers.
The Background view respects the existing filters in Sessions.
Inspector cards show counts from the selected session's already loaded plan,
subagents and Activity. Each card needs its own render permission. Adding a card
does not load session details or expose plan text, agent names or messages
to the package.

| Slot | Query | Required permission |
| --- | --- | --- |
| `overview.metric/1` | `overview.attention/1` | `overview.attention.read/1` |
| `overview.metric/1` | `overview.active/1` | `overview.active.read/1` |
| `overview.metric/1` | `overview.all/1` | `overview.all.read/1` |
| `overview.metric/1` | `overview.offline/1` | `overview.offline.read/1` |
| `sessions.view/1` | `sessions.background/1` | `sessions.view.render/1` |
| `session.inspector/1` | `session.progress/1` | `session.progress.render/1` |
| `session.inspector/1` | `session.subagents/1` | `session.subagents.render/1` |
| `session.inspector/1` | `activity.breakdown/1` | `activity.breakdown.render/1` |
| `session.inspector/1` | `activity.groups/1` | `activity.groups.render/1` |

1. In `requires.features`, list distinct slots in order of first use. Append
   all queries in contribution order.
2. In `permissions`, list the corresponding permissions in order of first use.
3. Keep the whole document at or below 65,536 bytes, including whitespace.
   Duplicate keys and unknown fields are rejected.
4. Use a package ID with two or more dot-separated labels, up to 96 bytes
   total. Each label and each contribution ID is 1–40 characters long,
   starts with a lowercase ASCII letter and contains only lowercase ASCII
   letters, digits and internal hyphens.
5. For an update, keep the same ID and increase the version. Use three
   decimal components from 0 through 4294967295, with no leading zeros.

For a mixed package, see the [Background example](../../client/src/extensions/examples/background.json).
Its features start with both slots, `overview.metric/1` and `sessions.view/1`,
followed by both queries. To add an offline counter after the attention
counter, insert `overview.offline/1` after `overview.attention/1` and add
the corresponding permission in the same position. Keep the two slots
at the start of the list.

The [inspector example](../../client/src/extensions/examples/inspector.json)
shows progress and subagent counts. To show progress alone, remove the
`subagents` contribution, `session.subagents/1` from the features and
`session.subagents.render/1` from the permissions. Keep `session.inspector/1`
first in the feature list. All slots share the same four-contribution limit.

The [Activity example](../../client/src/extensions/examples/activity.json)
shows counts from up to 256 currently loaded Activity entries. Zerus excludes
inherited entries. Updating the loaded window needs no journal read. You can save
one anonymous snapshot of the counts in Zerus for comparison. Zerus keeps
this snapshot outside the package. A manifest cannot request entry content,
change the limit or access the snapshot.

Older desktops reject unknown features when reading the local package list.
Before switching to an older build, remove packages that require unsupported
queries in either their current or their rollback version.
The desktop also validates disabled packages.

### Group Activity by event kind

The [grouped Activity example](../../client/src/extensions/examples/activity-groups.json)
counts messages, tool events and errors. Its `events` contribution has a
`rules` object. Only `activity.groups/1` accepts this field and it is
required for that query. Omit it entirely for every other query.

* Set `display` to `bars` or `counts`.
* List 1–4 objects in `groups`, in display order. Zerus uses each group's
  unique `id` as its label. Follow the contribution ID rules. Supply a
  `kinds` array with 1–8 entries and use each kind at most once across
  the contribution.
* Use the exact names from the [event kind list](../../client/src/extensions/activity-kinds.json).
  An unknown name in a manifest fails validation. Events with unlisted or
  unknown kinds do not count toward any group. Zerus counts a `Stop` that
  represents an assistant reply as `AgentMessage`.

To try a change, switch `display` to `counts` and add a group with ID
`interrupts` and kinds `["Interrupt"]`. Run the checker again to obtain
the new fingerprint. This card shares the fixed breakdown's pass over the
most recent 256 loaded Activity entries, excluding inherited rows. Rules
cannot read content, open the journal or change the comparison snapshot.

Both Activity queries also support a separate **Retained Activity** report
started by the person on the owning computer. The host applies the same
rules to bounded pages and counts ungrouped events separately. No new
manifest fields or permissions are needed. To test a manifest without
installing it, use the [local CLI](../../docs/analytics.md#count-retained-events-with-a-package).

## Compare fingerprints

The digest is SHA-256 over compact JSON in schema field order. Changing
indentation or object key order preserves it. Changing an array's order
can change the digest or invalidate the package. A matching digest confirms
the manifest content. Publisher identity needs separate verification.

These commands check the shipped examples against known fingerprints.
The second command uses `-` to read standard input.

```sh
cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 8a856e94853c3d63e0ef4d4dc8b82ed756ef5d2e035c1a7b9652a14caadc915d \
  client/src/extensions/examples/fleet-review.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 aac578756b6af8d72e9d99bc7a5bdfd8aa2ae826bedb2b6a2eebdb10087a93fe \
  - < client/src/extensions/examples/background.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 d26549ade179d586292e41af2eb9ab2f62ba7d6e5b6c405e5809de2e85ab7a47 \
  client/src/extensions/examples/inspector.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 99c037eff0e482b4fd30b7a2530629c0c63417e713fa14ba079b9eefc63afd0c \
  client/src/extensions/examples/activity.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 ec4d78f6d39bcdbc9fbbd20be7d3e89bb75ced6e4bb61e90b5c0bb4e5f02fef6 \
  client/src/extensions/examples/activity-groups.json
```

## Share an offline catalog

A catalog lets someone review several packages from one local file. It
includes the full manifests for the versions you offer. The author tool
and desktop both validate them offline. Anyone can choose a namespace or
recompute a digest. Verify the source and expected fingerprints through a
trusted channel before installing.

### Build a first edition

Copy the [counter manifest](#start-with-one-counter) to
`orbit-active-0.1.0.json` and change the package ID from `studio.active` to
`orbit.active`. Leave its version at `0.1.0`. Use a new output filename for
each edition so a failed shell redirection cannot truncate your last copy.

```sh
cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example catalog -- build orbit orbit-active-0.1.0.json > orbit-first.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example catalog -- check orbit-first.json
```

`build` writes one compact UTF-8 JSON catalog to standard output. Add more
manifest paths after the first to include other packages. `check` validates
the file and prints only `namespace`, `packages` and `withdrawn`. Its two
lists give the ID, version and lowercase SHA-256 digest of each entry.
Share the catalog file itself. The summary omits the manifests.

In Zerus, open **Settings → Extensions → Catalog → Open catalog file…**.
Choose the file and review the package, its permissions and its fingerprint.
Opening the catalog leaves installed packages unchanged. Installation,
updates and enabling each require a separate choice.

### Replace a version and withdraw the old one

Keep the original manifest. Make a copy named `orbit-active-0.2.0.json`
and change its version to `0.2.0`. Pass the original file after
`--withdraw` so the tool can calculate the exact fingerprint to withdraw.

```sh
cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example catalog -- build orbit orbit-active-0.2.0.json \
  --withdraw orbit-active-0.1.0.json > orbit-second.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example catalog -- check - < orbit-second.json
```

Check that `orbit.active` appears at `0.2.0` under `packages` and at `0.1.0`
under `withdrawn`. Compare the withdrawn digest with the first edition.
The checker can verify the format of a withdrawn digest. Only the original
manifest or a trusted record can confirm which version it identified.
Repeat `--withdraw` for each additional old manifest. A withdrawal is an
advisory about that exact package version and digest. It cannot remove,
disable or update an installed package.

### Catalog file rules

* Use one [package ID label](#choose-capabilities) for the namespace.
  `studio` and `zerus` are reserved. Each package ID, including any
  withdrawn ID, must start with the namespace followed by a period.
* The catalog has `schema` 1, `kind` `zerus-extension-catalog`, `namespace`
  and two required arrays. Each entry in `packages` contains `manifest` and
  `digest`. Each entry in `withdrawn` contains `id`, `version` and `digest`.
  The format accepts no URLs, scripts, commands or descriptions.
* Include at least one entry. A catalog can contain up to 16 offered
  packages and 32 withdrawals, including multiple older versions of one ID.
  A withdrawal-only catalog is valid. Offer at most one version of each
  package. Each ID and version pair and each digest must be unique across
  both arrays.
* Use regular local files for `build`. Each input is limited to 65,536
  bytes. The entire catalog is limited to 262,144 bytes, including
  whitespace and any signature envelope. Only `check` accepts `-` for
  standard input. The commands never fetch data or run package code.

## Sign a catalog outside Zerus

Use a dedicated Ed25519 publishing key. People who install your signed
package will need that same key to verify later updates. Keeping it
separate from login and other signing keys lets you manage access to
publishing independently. Keep the private key in your signing system.
Zerus needs only the public key and signature.

1. Review the unsigned catalog with `catalog check`. Run
   `catalog payload CATALOG.json` and save its exact standard output.
   The bytes are the ASCII text `zerus-extension-catalog/v1`, one LF and
   the canonical compact JSON of the entire catalog, including withdrawals.
   There is no final newline. Have your external signer sign those bytes.
2. Run `catalog seal CATALOG.json PUBLIC_KEY_HEX SIGNATURE_HEX`. Supply the
   raw 32-byte public key as 64 lowercase hex characters and the 64-byte
   signature as 128 lowercase hex characters. The tool verifies the
   signature before writing the signed JSON to standard output.
3. Give recipients the sealed file. Distribute the public key through
   a separate trusted channel. A signed file contains `schema` 1, `kind`
   `zerus-signed-catalog`, the complete `catalog` object and `signature`.
   It contains no publisher key.

### Try the workflow with a disposable key

Run this Bash example from the repository root with `orbit-second.json`
from the previous steps, OpenSSL 3 or later and Python 3. It deletes the
test key and signed file on exit. Use your protected, persistent publishing
key for actual releases.

```sh
(
  set -eu
  umask 077
  work=$(mktemp -d)
  trap 'rm -rf -- "$work"' EXIT

  zerus_catalog_example() {
    cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
      --example catalog -- "$@"
  }

  zerus_catalog_example payload orbit-second.json > "$work/payload.bin"
  openssl genpkey -algorithm ED25519 -out "$work/test.pem"
  openssl pkey -in "$work/test.pem" -pubout -outform DER -out "$work/public.der"
  public_key=$(python3 - "$work/public.der" <<'PY'
from pathlib import Path
import sys

der = Path(sys.argv[1]).read_bytes()
if len(der) != 44 or der[:12].hex() != "302a300506032b6570032100":
    raise SystemExit("Expected an Ed25519 public key")
print(der[12:].hex())
PY
  )
  openssl pkeyutl -sign -rawin -inkey "$work/test.pem" \
    -in "$work/payload.bin" -out "$work/signature.bin"
  signature=$(python3 -c 'import sys; print(sys.stdin.buffer.read().hex())' < "$work/signature.bin")
  zerus_catalog_example seal orbit-second.json "$public_key" "$signature" > "$work/signed.json"
  zerus_catalog_example verify "$work/signed.json" "$public_key"
)
```

### Verify a publisher before installation

Run `catalog verify SIGNED.json PUBLIC_KEY_HEX` with the public key you
received separately. The verified summary adds `publisherKey` to the
namespace and the two lists of package fingerprints. For the demo above,
check that `orbit.active` version `0.2.0` is offered and `0.1.0` is withdrawn.
The signature covers both lists. A previously signed edition can still
verify, so confirm the current release and key status with the publisher.
Zerus performs no online freshness or revocation checks.

In **Settings → Extensions → Catalog**, select **Signed catalog** and enter
the separately obtained public key before selecting
the signed file. Review the package and permissions. Opening the file
does not grant trust or install anything. On a fresh signed install,
Zerus pins the key to that package on this device. Updates must use the
same key. To switch keys, edit the package locally or use an unsigned
edition, first remove the installed package and review a fresh install.

## Handle a failed check

The checker writes a single error code to standard error, for example
`{"error":"permissions"}`. It omits paths, file contents and parser details.

| Exit | Code | Check |
| --- | --- | --- |
| 2 | `usage` | Supply one path or `-`. An optional `--expect-sha256` takes exactly 64 hexadecimal digits before the path. |
| 1 | `io` | Confirm the file is readable and the output stream is open. |
| 1 | `limit` | Check the byte, contribution, group and event kind limits. |
| 1 | `invalid` | Check UTF-8, JSON shape, field names, IDs, event kinds, grouping rules and duplicate keys or queries. |
| 1 | `version` | Check all three numeric version components. |
| 1 | `incompatible` | Check the schema, extension API version, slots, queries, scope and feature order. |
| 1 | `permissions` | Match the required permissions exactly, in order. |
| 1 | `digest_mismatch` | Confirm which version and content you intend to use before changing a pinned fingerprint. |

The catalog tool uses the same exit codes. Run `--example catalog -- --help`
with the Cargo options above for its argument syntax. For `invalid`, also
check the namespace, unique entries and manifest digests. For signed files,
confirm the public key independently and check the exact signed payload.
For `limit`, check the file sizes, entry counts and the 4,096-byte limit
per argument.

Run both optional command-line regression suites from the repository root.
The catalog suite uses OpenSSL 3 or later for a disposable signing test.

```sh
python3 -B crates/extension-contract/tests/check.py
python3 -B crates/extension-contract/tests/catalog.py
```
