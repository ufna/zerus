# Check a Zerus extension offline

A schema 1 package is a single UTF-8 JSON file. It selects built-in views
or defines a widget using Activity counts. The desktop computes the values
and draws the controls.
Packages receive no session rows, messages or credentials and cannot run code.

With an installed CLI, start with the [author guide](../../docs/extension-author.md).
Use `hgs extension check` or `hgs extension catalog` in place of
`cargo run … --example check --` or `cargo run … --example catalog --` below.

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

To try it in the desktop app, open **Settings → Extensions → Catalog →
Import… → Import package…**. Select the original manifest and choose **Review package**.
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
to the package. [Phase progress](examples/phase-progress.json) counts tasks
and checks in the selected team's complete live phase snapshot. The person
must turn on Agent Teams preview separately.

| Slot | Query | Required permission |
| --- | --- | --- |
| `overview.metric/1` | `overview.attention/1` | `overview.attention.read/1` |
| `overview.metric/1` | `overview.active/1` | `overview.active.read/1` |
| `overview.metric/1` | `overview.all/1` | `overview.all.read/1` |
| `overview.metric/1` | `overview.offline/1` | `overview.offline.read/1` |
| `sessions.view/1` | `sessions.background/1` | `sessions.view.render/1` |
| `teams.phase/1` | `teams.progress/1` | `teams.progress.render/1` |
| `session.inspector/1` | `session.progress/1` | `session.progress.render/1` |
| `session.inspector/1` | `session.subagents/1` | `session.subagents.render/1` |
| `session.inspector/1` | `activity.breakdown/1` | `activity.breakdown.render/1` |
| `session.inspector/1` | `activity.groups/1` | `activity.groups.render/1` |
| `session.widget/1` | `activity.counts/1` | `activity.counts.render/1` |
| `workspace.page/1` | `board.tasks/1` | `board.tasks.render/1` |
| `session.tab/1` | `board.assigned/1` | `board.assigned.render/1` |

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

The [board starter](examples/board.json) adds two host-rendered views.
The workspace page shows this provider's local board. The session tab
shows only its tasks explicitly linked to **both** the selected machine
and conversation. The board is separate from native Tasks. Neither grant
passes task records, conversation identifiers or messages to the package.
The manifest cannot choose a target or invoke a native action.

```sh
hgs extension create ember.board board > board.json
hgs extension dev board.json
hgs extension validate board.json
```

The synthetic preview shows four local tasks with two matching the selected
conversation. Each surface can also be requested independently. Use the
`examples.board` draft from `hgs extension describe`, keep the desired
contribution and run `hgs extension compose DRAFT` to derive its grant.
The separate local command `hgs extension board FILE` can change board data.
Inspect `hgs extension board --describe` before using it. Never pass a
manifest or an author preview as a board request.

The [workflow starter](examples/workflow.json) uses the same grants. It
adds an optional `workflow` object to the `board.tasks/1` contribution for
new tasks. The example sends work from `implement` to `verify` on acceptance.
A return during the first round sends it back to `implement`.

```sh
hgs extension create ember.workflow workflow > workflow.json
hgs extension dev workflow.json
hgs extension draft workflow.json > draft.json
```

In the draft, set `api` to `board.workflow/1` and `maxRounds` to 1–8.
Give each of the 1–12 ordered stages a distinct `id` using the contribution
ID rules. Set `onReturn` to its own ID to repeat the stage or to an earlier
ID to repeat part of the workflow. Only acceptance advances work.
The preview's `example.returnAtFinalStage` simulates one return from the
last stage in round one. At the round limit, `escalated` is true and `to`
is null. The lead must reassign the task to resume work. The
[board guide](../../docs/extension-boards.md) covers review and assignment.
To compare policies, change the second `onReturn` to `verify`, increase
`version` to `1.1.0` and inspect `update.workflowChanged`.

```sh
hgs extension compose draft.json > revised.json
hgs extension review workflow.json revised.json
```

The [legacy planner fixture](examples/studio.json) preserves the canonical
digest of an existing package. You can still check, preview and compare
these manifests. Their plans, journals and receipts are read-only. Use the
workflow starter for new work. Creating a draft or proposal from a manifest
with a planner fails explicitly so the original stays intact.

The [Activity example](../../client/src/extensions/examples/activity.json)
shows counts from up to 256 currently loaded Activity entries. Zerus excludes
inherited entries. Updating the loaded window needs no journal read. You can save
one anonymous snapshot of the counts in Zerus for comparison. Zerus keeps
this snapshot outside the package. A manifest cannot request entry content,
change the limit or access the snapshot.

Older desktops reject unknown features when reading the local package list.
Before switching to an older build, remove packages that require unsupported
queries or fields such as `widget`, `workflow` or `engine` in either their current or
their rollback version.
The desktop also validates disabled packages.

### Inspect slot compatibility

The `/1` in a slot ID is its major version. Each slot has its own minor
version. Package versions order updates independently. Schema 1 has no
application version constraint. To inspect the contracts compiled into
this checker and compare a package against them, run

```sh
cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --contracts

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --compatibility - < client/src/extensions/examples/activity.json
```

`--contracts` prints a JSON array with each `slot`, its supported `minor`
and its `queries`. Each query lists the first minor that supports it
(`since`) and its exact `permission`. Overview metrics, the Background view,
phase progress, session widgets and session tabs currently support 1.0.
Workspace pages support 1.2. A plain board still requires only 1.0.
Adding a workflow raises the workspace requirement to 1.1. Legacy planner
packages retain their 1.2 requirement. The optional session tab still requires only 1.0.
The inspector supports 1.3. Progress and
subagents require 1.0, Activity breakdown 1.1 and Activity groups 1.2.
The grouped tool failure percentage requires inspector 1.3.

`--compatibility` accepts a file path or `-`. It reports each contributed
slot once, in first-use order. The Activity example prints
`[{"slot":"session.inspector/1","required":1,"supported":3}]` and exits
with status 0. If a valid declaration requires a newer minor, it prints
the entire array to stdout and exits **3** with empty stderr. Ordinary
`check` and installation reject that package as `incompatible`. Unknown
majors, invalid queries and incorrect permissions still fail inspection.

**Omit `requires.minimum` unless needed.** The checker already takes the
highest requirement among the queries, display modes, workflows and engines
on each slot.
To require a higher minor explicitly, add
`"minimum":[{"slot":"session.inspector/1","minor":2}]`
inside `requires` in the Activity example. That raises its requirement to
1.2. A lower declaration cannot weaken the query requirement. Use a
nonempty array of contributed slots, each at most once in first-use
order. You may skip slots. Each `minor` must be an integer from 1 to 65535.

Omitting the field preserves existing fingerprints. An explicit minimum
changes the fingerprint and grants no additional access. Desktops built
before this field was introduced **cannot load the installed package list**
if even one current or rollback manifest includes it, including disabled
packages. Remove affected packages before returning to such a build.

### Build a session widget from Activity counts

The [widget example](examples/widget.json) shows a tool failure rate in
one view and message counts in another. Try the synthetic data locally.

```sh
hgs extension dev crates/extension-contract/examples/widget.json
hgs extension draft crates/extension-contract/examples/widget.json > draft.json
hgs extension compose draft.json > widget.json
hgs extension review widget.json
```

The same editable draft is available as `examples.widget` in
`hgs extension describe`. The `activity.counts/1` query requires `widget`.
Omit this field for every other query. The contribution ID names the local
command that cycles through views in declaration order. The command cannot
invoke external code.

* In `placements`, list `inspector`, `tab` or both once each. The inspector
  shows the first row of the current view. The tab shows every row.
* Give the widget a `title` and 1–4 `views` with distinct `name` values.
  Each view has 1–4 `rows` with distinct `label` values. Use 1–64 Unicode
  scalar values for each text. Omit leading and trailing whitespace,
  controls, U+200B–200F, U+2028–202E, U+2060–206F and U+FEFF.
* Each row sums the loaded Activity counts for the kinds in `count`.
  To show a percentage, add `of` with every kind in `count` and any
  additional kinds for the denominator. Each list must contain 1–8 distinct
  [event kinds](../../client/src/extensions/activity-kinds.json). Different
  rows may use the same kind.
* In the synthetic preview, the first row counts one failed tool outcome
  out of three, so `percent` is 33.3. A zero denominator gives `null`.
  Omit `of` for a raw count. The widget uses the selected session's loaded
  Activity window and has no access to the retained journal.

For separate packages that can run together, try
[Tool outcomes](../../client/src/extensions/examples/tool-outcomes-widget.json)
and [Message mix](../../client/src/extensions/examples/message-mix-widget.json).

### Group Activity by event kind

The [grouped Activity example](../../client/src/extensions/examples/activity-groups.json)
counts messages, tool events and errors. Its `events` contribution has a
`rules` object. Only `activity.groups/1` accepts this field and it is
required for that query. Omit it entirely for every other query.

* Set `display` to `bars` or `counts` for general grouping. The
  `percentage` mode below accepts only the tool outcome pair.
* List 1–4 objects in `groups`. For bars and counts, Zerus follows the
  declared order and uses each group's unique `id` as its label.
  Follow the contribution ID rules. Supply a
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

The breakdown and groups queries also support a **Retained Activity** report
started by the person on the owning computer. The host applies the same
rules to bounded pages and counts ungrouped events separately. No new
manifest fields or permissions are needed. To test a manifest without
installing it, use the [local CLI](../../docs/analytics.md#count-retained-events-with-a-package).

### Show the percentage of tool outcomes that failed

The [legacy tool outcomes example](examples/tool-outcomes.json) uses the same
`activity.groups.render/1` permission. Set `rules.display` to `percentage`
and declare exactly two groups, one for `PostToolUse` and one for
`PostToolUseFailure`. Each group has a single kind. Zerus labels the
live counts by kind regardless of group IDs or order.
The checker derives inspector 1.3 even if
the manifest omits its minimum or declares a lower one.

```sh
hgs extension preview crates/extension-contract/examples/tool-outcomes.json
```

In the synthetic example, two successes and one failure give
`failurePercent` of 33.3. Seven other events, including tool starts, are
outside the denominator. The inspector uses only the verified loaded
window described above. It shows the two counts and rounds
`100 × failures / (successes + failures)` to one decimal, with ties
rounded up. No outcomes means the percentage is unavailable. Each
observation counts one outcome event. Multiple events may belong to a
single command or build.

Before returning to an older desktop that does not recognize this
display mode, remove packages containing it in the current or rollback
copy, including disabled ones. Older readers reject the unknown rules.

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

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 19ff42fe68f0b2aeae621bc9654d298748e2b53ea0d185ab99577b2ac573732d \
  crates/extension-contract/examples/tool-outcomes.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 d73450bc814edc896b3ef7bbb7bb4e02c68272961b46828c34e4172c2dda3ce3 \
  crates/extension-contract/examples/widget.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 f89bd2bedf7072005a3d4c17c26a0836611debcd2dfa7a7a0a5404a8b985a7bc \
  client/src/extensions/examples/tool-outcomes-widget.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 946638568efb016dcc8e61b1ce0265799399d12b1070b8146c46dca1d86573b3 \
  client/src/extensions/examples/message-mix-widget.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 c97a16c9ae71dca2ce9388649d3999a076a36649061d89e96c4f6aa63bed5224 \
  crates/extension-contract/examples/phase-progress.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 2b3efeb3cb486b3da0cf8ea8dcfcdce630a6acac7ebc832ea3b762de7362dd9c \
  crates/extension-contract/examples/board.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 46fd5a2f55f1963667bae6ffc4c451345aed3a1000987451df83d7463cda92a8 \
  crates/extension-contract/examples/workflow.json

cargo run --offline --locked --quiet --manifest-path crates/extension-contract/Cargo.toml \
  --example check -- --expect-sha256 3e3b8dba452bb1ba6aaef5b21003c67e022e2548341796627a24061c23466058 \
  crates/extension-contract/examples/studio.json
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

In Zerus, open **Settings → Extensions → Catalog → Import… → Open catalog file…**.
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
* Catalog commands accept valid declarations with higher minor versions
  for listing, signing and withdrawal. Use the individual package checker
  to confirm compatibility on the intended host. Unknown interfaces,
  invalid grants and bad fingerprints invalidate the whole catalog.
* Use regular local files for `build`. Each input is limited to 65,536
  bytes. The entire catalog is limited to 262,144 bytes, including
  whitespace and any signature envelope. Only `check` accepts `-` for
  standard input. The commands never fetch data or run package code.

## Sign a catalog outside Zerus

Use a dedicated Ed25519 publishing key. Keeping it separate from login
and other signing keys lets you manage access to publishing independently.
Keep the private key in your signing system. Zerus takes the raw 32-byte
public key as 64 lowercase hex characters and each 64-byte signature as
128 lowercase hex characters. Give recipients the sealed file and distribute
the current public key through a separate trusted channel.

### Publish a numbered edition

Schema 2 adds a sequence number and validity window to the signed envelope.
The inner catalog and its packages still use schema 1. Review the unsigned
catalog with `catalog check`, then use these arguments after `--example catalog --`.

```text
edition-payload CATALOG.json PUBLIC_KEY SEQUENCE ISSUED_AT EXPIRES_AT [NEXT_KEY]
edition-seal CATALOG.json PUBLIC_KEY SEQUENCE ISSUED_AT EXPIRES_AT SIGNATURE [NEXT_KEY NEXT_SIGNATURE]
verify SIGNED.json PUBLIC_KEY
```

* Start with sequence 1 and increase it for every new edition. The maximum
  is 4,294,967,295. An update also requires a higher package version.
* Use whole Unix seconds from 1 through 253,402,300,799. Expiry must follow
  issue by at most 30 days (2,592,000 seconds). Write all three numbers as
  decimal digits without signs or leading zeros.
* Omit the bracketed arguments for an ordinary edition. Save the exact
  standard output of `edition-payload` and sign it externally. The bytes
  start with `zerus-extension-catalog/v2` and one LF. The rest is compact
  JSON in the order `publicKey`, `sequence`, `issuedAt`, `expiresAt`, optional
  `nextKey`, `catalog`, with no final newline.
* Pass the same catalog, key, sequence and times to `edition-seal` along
  with the signature. It checks the signature and emits the complete
  signed file. You can prepare a future edition. `verify` accepts it on
  the local clock from `issuedAt` inclusive until `expiresAt` exclusive.

### Hand over updates to a new key

For an update to a package already pinned to the current key, include
the new public key as `NEXT_KEY` in `edition-payload`. Have both key holders
sign the **same payload bytes**. Pass the current signature, new key and
new signature to `edition-seal`, in that order. Verify the file with the
current key. Check `publisherKey` and `nextKey` before applying the update.

The handover takes effect per package when the person approves a higher
package version and a higher sequence. Future updates must use the new key.
For fresh installs, publish an ordinary edition signed by the new key.

### Support schema 1 readers

The original signed format has no sequence, time limit or handover.

1. Review the unsigned catalog with `catalog check`. Run
   `catalog payload CATALOG.json` and save its exact standard output.
   The bytes are the ASCII text `zerus-extension-catalog/v1`, one LF and
   the canonical compact JSON of the entire catalog, including withdrawals.
   There is no final newline. Have your external signer sign those bytes.
2. Run `catalog seal CATALOG.json PUBLIC_KEY_HEX SIGNATURE_HEX`. The tool
   verifies the signature before writing the signed JSON to standard output.
   A signed file contains `schema` 1, `kind`
   `zerus-signed-catalog`, the complete `catalog` object and `signature`.
   It contains no publisher key.

### Try the workflow with disposable keys

Run this Bash example from the repository root with `orbit-first.json`
and `orbit-second.json` from the previous steps, OpenSSL 3 or later and
Python 3. It verifies a first edition and a handover, then deletes both
test keys and signed files. Use protected, persistent keys for releases.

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

  zerus_demo_key() {
    openssl genpkey -algorithm ED25519 -out "$work/$1.pem" || return 1
    openssl pkey -in "$work/$1.pem" -pubout -outform DER -out "$work/$1.der" || return 1
    python3 - "$work/$1.der" <<'PY'
from pathlib import Path
import sys

der = Path(sys.argv[1]).read_bytes()
if len(der) != 44 or der[:12].hex() != "302a300506032b6570032100":
    raise SystemExit("Expected an Ed25519 public key")
print(der[12:].hex())
PY
  }
  zerus_demo_sign() {
    openssl pkeyutl -sign -rawin -inkey "$work/$1.pem" \
      -in "$work/payload.bin" -out "$work/$1.sig" || return 1
    python3 -c 'import sys; print(sys.stdin.buffer.read().hex())' < "$work/$1.sig"
  }

  current=$(zerus_demo_key current)
  next=$(zerus_demo_key next)
  issued=$(date +%s)
  expires=$((issued + 86400))

  first=(orbit-first.json "$current" 1 "$issued" "$expires")
  zerus_catalog_example edition-payload "${first[@]}" > "$work/payload.bin"
  signature=$(zerus_demo_sign current)
  zerus_catalog_example edition-seal "${first[@]}" "$signature" > "$work/first.json"
  zerus_catalog_example verify "$work/first.json" "$current"

  second=(orbit-second.json "$current" 2 "$issued" "$expires")
  zerus_catalog_example edition-payload "${second[@]}" "$next" > "$work/payload.bin"
  signature=$(zerus_demo_sign current)
  next_signature=$(zerus_demo_sign next)
  zerus_catalog_example edition-seal "${second[@]}" "$signature" "$next" "$next_signature" \
    > "$work/handover.json"
  zerus_catalog_example verify "$work/handover.json" "$current"
)
```

### Verify a publisher before installation

Run `catalog verify SIGNED.json PUBLIC_KEY_HEX` with the current public
key you received separately. It detects either schema. The summary adds
`publisherKey` to the namespace and lists of fingerprints. Schema 2 also
shows `sequence`, `issuedAt`, `expiresAt` and, for handovers, `nextKey`.
In the demo, the second report offers `orbit.active` version `0.2.0` and
withdraws `0.1.0`. The signature covers both lists. The CLI keeps no
installation history. An older edition can still verify during its window.
Confirm the current release and key status with the publisher. Zerus
performs no online freshness or revocation checks.

In **Settings → Extensions → Catalog → Import…**, select **Signed catalog** and enter
the separately obtained public key before selecting
the signed file. Review the package and permissions. Opening the file
does not grant trust or install anything. On a fresh signed install,
Zerus pins the key to that package on this device. A package pinned under
schema 1 can move to schema 2 with a signed update. After accepting schema 2,
Zerus requires a higher sequence for every update and rejects schema 1
updates. Rolling back restores the previous package contents while retaining
the latest key and highest accepted sequence, including after a handover.
To edit locally, switch keys without a handover or use an unsigned version,
first remove the installed package and review a fresh install.

## Handle a failed check

On input or validation errors the checker writes a single code to standard error, for example
`{"error":"permissions"}`. It omits paths, file contents and parser details.

| Exit | Code | Check |
| --- | --- | --- |
| 2 | `usage` | Use `--contracts` alone. Other modes take one path or `-`. Use `--compatibility` and `--expect-sha256 HEX` separately. The digest takes exactly 64 hexadecimal digits. |
| 1 | `io` | Confirm the file is readable and the output stream is open. |
| 1 | `limit` | Check the byte, contribution, group, event kind, stage and round limits. |
| 1 | `invalid` | Check UTF-8, JSON shape, field names, IDs, event kinds, grouping rules, minimum declarations and duplicate keys or queries. |
| 1 | `version` | Check all three numeric version components. |
| 1 | `incompatible` | Check the schema, extension API version, slots, queries, scope and feature order. |
| 1 | `permissions` | Match the required permissions exactly, in order. |
| 1 | `digest_mismatch` | Confirm which version and content you intend to use before changing a pinned fingerprint. |

The catalog tool uses the same error codes. Exit 3 is specific to the
[`--compatibility` report](#inspect-slot-compatibility). Run `--example catalog -- --help`
with the Cargo options above for its argument syntax. For `invalid`, also
check the namespace, unique entries and manifest digests. For signed files,
confirm the public key independently and check the exact signed payload.
For a numbered edition, also check the validity window and local clock.
For `limit`, check the file sizes, entry counts and the 4,096-byte limit
per argument.

Run both optional command-line regression suites from the repository root.
The catalog suite uses OpenSSL 3 or later for a disposable signing test.

```sh
python3 -B crates/extension-contract/tests/check.py
python3 -B crates/extension-contract/tests/catalog.py
```

### Check a repository target

Use the [local rehearsal](repository-lab/README.md) to test the
repository and publisher together. Use `run.sh compare` to exercise the
native desktop verifier alongside the reference client or `run.sh serve`
to try the local repository in Settings. For the publisher check alone, run
`catalog verify-target SIGNED.json NAMESPACE PUBLIC_KEY_HEX [LAST_SEQUENCE LAST_SHA256]`.
The command reads a local file, requires a current signed edition with
the selected namespace and key, and returns the same summary as `verify`.
It rejects unnumbered files and planned key changes. Use the manual review
path for publisher handover.

After first acceptance, always supply the previous sequence and lowercase
SHA-256 of the entire accepted file, including its final newline if present.
The sequence must increase, except when the same edition and exact file
are rechecked. This digest identifies a catalog file. Each package keeps
its own manifest digest and installation policy. A later signed catalog can
list an older package. Compare package versions against installed state
separately. The desktop refuses downgrades during an update.

Callers must separately verify repository metadata, enforce the trusted
target path, byte length and digest, and retain the checkpoint per source,
namespace and publisher. The tool has no network access or local trust
store. An accepted target still requires the ordinary permissions review.

## Reproduce the Batch Watch author trial

An independent agent used these instructions and the offline tools to
design [1.0.0](examples/batch-watch/1.0.0.json) and
[1.1.0](examples/batch-watch/1.1.0.json) for batch migrations. It counted
completed and failed tool calls separately and added plan progress in
the second version. Only `session.progress.render/1` was added. The
[example catalog](../../client/src/extensions/examples/catalogs/kiln.json) withdraws the exact
old fingerprint. Rebuild it from the project root and compare the bytes.

```sh
crate=crates/extension-contract
source="$crate/examples/batch-watch"
cargo run --offline --locked --quiet --manifest-path "$crate/Cargo.toml" --example catalog -- \
  build kiln "$source/1.1.0.json" --withdraw "$source/1.0.0.json" | cmp - client/src/extensions/examples/catalogs/kiln.json
```

This example is unsigned. The trial also exercised signature, expiry,
withdrawal, handover and replay checks with disposable keys. It supplied
no human endorsement or permanent publisher identity. The request to
compare failure rates led to the host-computed
[tool failure percentage](#show-the-percentage-of-tool-outcomes-that-failed)
in inspector 1.3. See the [separate experiment](../extension-wasm-lab/README.md)
for a limited aggregate protocol. Do not put Wasm in a package.
