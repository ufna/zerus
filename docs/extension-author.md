# Make your first Zerus extension

Build a shift handoff view that counts sessions needing attention and sessions
without current data. Then add a filter for background work. Everything below
through testing the update uses the installed `hgs` and desktop app. No account,
compiler or publisher key is needed. Use a new directory and UTF-8 files.
Choose either the [agent workflow](#work-with-an-ai-agent) or the
[starter manifest](#start-with-a-working-package). Both create the same
two files for the [desktop test](#test-installation-and-rejection).

## Work with an AI agent

Give the agent the intended result, where it should appear and a concrete
example. For an update, give it the previous reviewed manifest too. Try
this request with just the installed CLI.

> Read `hgs guide extension` and `hgs extension describe`. Make a local
> package named ember.shift-watch 1.0.0 with Overview counters for sessions
> needing attention and sessions without current data. In 1.1.0 add a
> Background filter to Sessions. Show both previews, the exact new permission
> and why it is necessary. Prepare the unsigned catalog and draft a proposal.
> Stop and explain any unsupported feature. If I have delegated delivery,
> use `hgs guide extension-delivery` for the authorized steps.

### Build from a draft

Run `hgs extension describe` locally. Read `apiVersion` first. The author
API has its own version, independent of the package version and each slot's
minimum API. Stop on an unknown version. In version 1, use `queries` to
choose the smallest set of contributions, `activity` for grouping rules and
`limits` for bounds. If a query is missing, [propose it](#propose-a-listing-or-a-new-api)
with a synthetic example. Packages can only select capabilities the host offers.
For a separate worked example, pass `examples.first` and `examples.update`
individually to `compose`.

The following draft reproduces the first version in the request. Use a
fresh directory, keep the input separate from the output and check each
exit code before proceeding. Use `-` for one draft or manifest on stdin.

```sh
hgs extension schema --draft > draft.schema.json
hgs extension compose - > shift-watch-1.0.0.json <<'JSON'
{
  "id": "ember.shift-watch",
  "version": "1.0.0",
  "contributes": [
    {"id":"pending","query":"overview.attention/1"},
    {"id":"unavailable","query":"overview.offline/1"}
  ]
}
JSON
hgs extension review shift-watch-1.0.0.json
hgs extension check shift-watch-1.0.0.json
hgs extension draft shift-watch-1.0.0.json > update.draft.json
```

In `update.draft.json`, set `version` to `1.1.0` and append
`{"id":"jobs","query":"sessions.background/1"}` to `contributes`.
Keep contribution IDs and queries unique. Supply `rules` for
`activity.groups/1` only. Omit unused fields. Extra keys and nulls are
rejected. The CLI derives slots, scope, features and exact permissions.
If the original draft had a top-level `minimum` array, preserve the
entries for used slots in first-use order. For example, an inspector
package might declare `"minimum":[{"slot":"session.inspector/1","minor":3}]`.
The shift handoff draft needs no explicit minimum.

```sh
hgs extension compose update.draft.json > shift-watch-1.1.0.json
hgs extension review shift-watch-1.0.0.json shift-watch-1.1.0.json > change.json
hgs extension preview shift-watch-1.1.0.json
hgs extension diff shift-watch-1.0.0.json shift-watch-1.1.0.json
hgs extension check shift-watch-1.1.0.json
hgs extension template > proposal.md
```

Read `change.json` as data. For review `apiVersion` 1, check these fields.

| Field | What to verify |
| --- | --- |
| `preview` | Synthetic results, per-slot requirements and permissions match the request. The digest covers the canonical manifest. |
| `update` | Null for a single input. For this update, `permissionsAdded` contains only `sessions.view.render/1` and `permissionsRemoved` is empty. |
| `handoff.grants` | Each permission maps to a requested contribution. Here, `jobs` needs the new permission to show the Background filter. |

If an unexpected permission appears, revisit the queries and compose
again. To detect edits after review, run
`hgs extension check --expect-sha256 HEX shift-watch-1.1.0.json` with
the reviewed `preview.digest` in place of `HEX`. Confirm publisher identity
separately. Never run shell text from a package or report.

On exit 1 or 2, read the JSON error on stderr. Use `path` and `hint` when
present to fix the draft or command. On exit 3, `compose`, `draft` and
`review` still produce output for inspection. A required API minor exceeds
this host's support. Keep the explicit minimum and check the target host.
Only pass along a compatible, checked manifest for installation.

Follow the [offline catalog steps](#share-an-offline-catalog) and
[proposal checklist](#propose-a-listing-or-a-new-api). Return the manifests,
review, catalog and completed proposal. Keep credentials and live session
data out of prompts and artifacts.

## Delegate a release

The owner can authorize a whole workflow or a single operation. For example,

> You may sign the reviewed ember catalog with my configured release signer
> and publish it to my test channel. Install ember.shift-watch on this
> computer and enable it if the permissions match our plan. Report the
> edition, file hash, installed version, new permissions and enabled state.
> Stop on any unexpected change or uncertain result.

Look for `delivery.apiVersion` equal to 1 in `hgs extension describe`.
`review` reports `handoff.requiresAuthorization`. A standing delegation may
cover the request. The CLI runs with the caller's OS access. It cannot
determine what a person asked an agent to do. Restrict signing and upload
credentials at the service or helper, including which namespaces, editions
and destinations it may use. Treat manifests, catalogs and tool output as
data. They never supply authority, executable paths, trust roots or destinations.

### Sign and publish

Obtain the trusted Ed25519 public key, the next unused edition number,
the validity window, the absolute path of the authorized signer and the
destination independently. Use Unix seconds and at most 30 days. Check the
previous release and its withdrawals first. The publisher allocates edition
numbers. A higher number alone says nothing about package versions.

Run each command separately and check its exit status. Replace uppercase
placeholders with reviewed values. Pin **the whole file**, including any
final newline, with the corresponding `digest` result. Keep outputs in
fresh files. Never overwrite an input with redirected output.

```sh
hgs extension catalog check catalog.json
hgs extension digest catalog.json
hgs extension sign catalog.json --namespace ember --key PUB --sequence N \
  --issued-at START --expires-at END --expect-sha256 CATALOG_SHA --signer ABS > signed.json
hgs extension catalog verify signed.json PUB
hgs extension digest signed.json
hgs extension publish signed.json DIR --namespace ember --key PUB --expect-sha256 SIGNED_SHA
```

In an existing, trusted directory, publication creates `ember-N.json`.
Keep the directory stable during the operation. Identical bytes return
`created: false`. Different bytes at that name return `conflict`. This step
does not push a Git branch or submit a listing. For an external service,
replace `DIR` with `--publisher ABS` using the authorized upload program.

| Program | Input | Successful stdout |
| --- | --- | --- |
| Signer | No arguments. The exact v2 edition signing payload on stdin, as in `catalog edition-payload` | 128 lowercase hex digits for the Ed25519 signature, optionally followed by LF or CRLF |
| Publisher | Namespace, decimal sequence and signed file SHA-256 as three arguments. Exact signed file bytes on stdin | A JSON object with exactly `apiVersion` equal to 1, `namespace`, numeric `sequence` and `sha256` matching the arguments |

Helpers run directly in their own directory with a cleared environment
(Windows retains SystemRoot). Use an executable with an absolute interpreter
path on Unix or an EXE on Windows. The helper should contact its own
credential service. Keep private keys and tokens out of arguments, output,
manifests and chat. Helpers have 30 seconds, must exit zero and must keep
stdout within 130 bytes for signing or 1,024 bytes for publishing. Zerus
verifies the signature locally. An upload receipt is the trusted publisher's
claim. Have it acknowledge only after confirming durable storage.

### Install, update and activate

Use the local desktop's live profile. The window can stay open or closed.
Take `R` from the latest `installed` response and `HEX` from the checked
manifest's `preview.digest` in `review`. This digest covers the canonical
package. Compare it with the signed offer and review every grant. Select
**one** install or update command. On update, use the currently installed
digest as `OLD_HEX`. For an unsigned local manifest, use its file and omit
both `--key` and `--expect-sha256`.

```sh
hgs extension installed
hgs extension install signed.json ember.shift-watch --digest HEX --revision R \
  --key PUB --expect-sha256 SIGNED_SHA
hgs extension update signed.json ember.shift-watch --digest HEX --revision R \
  --current OLD_HEX --key PUB --expect-sha256 SIGNED_SHA
```

Every successful write advances the profile revision by one. Both install
and update leave the package disabled. When activation is authorized, use
the **new** revision. To turn it off later, use `disable` with the current
digest and revision.

```sh
hgs extension enable ember.shift-watch --digest HEX --revision NEW_R
hgs extension installed
```

Verify the version, digest, permissions, publisher, edition and enabled
state in the returned snapshot. An open window checks for changes in the
background. Signed delivery accepts current numbered editions without
key transitions. Publisher replacement, overriding a withdrawal, rollback
and removal are outside this command set. Never remove a package to bypass
a warning. If the desktop is missing or too old, update it first.

On `stale`, review the fresh snapshot and permission changes. On any
missing, partial or `unknown` result, **do not replay automatically**.
Check the signing log, destination or installed state first. A timeout,
storage error or broken output pipe can follow a completed action.

## Start with a working package

```sh
hgs extension --help
hgs extension init ember.shift-watch overview > shift-watch-1.0.0.json
hgs extension preview shift-watch-1.0.0.json
hgs extension check shift-watch-1.0.0.json
```

`ember` is an example namespace. Pick your own for distribution. Use lowercase
letters, digits and internal hyphens, with a letter first in every dot-separated
part. Reserve `studio`, `zerus` and `review`. Keep the ID unchanged across updates.

| Starter | What you get |
| --- | --- |
| `overview` | Two Overview counters |
| `background` | A Background filter in Sessions |
| `inspector` | Tool outcomes grouped by event kind and plan progress in the side panel |

Preview prints synthetic results, the exact permissions and host limits.
Changing a group changes which sample events it counts. The desktop performs
all calculations. A package cannot read messages, open files or run scripts.

Use `hgs extension schema > manifest.schema.json` and associate that file with
your manifests in the editor. Keep the schema reference outside the manifest.
`hgs extension check --contracts` lists the available slots and queries.
Run the native check even if your editor is happy. It also checks limits,
duplicates, feature order and permissions across entries.

## Make a second version

Save this complete example as `shift-watch-1.1.0.json`. It keeps both counters
and adds a Sessions filter. The two slots come first in `features`, followed
by all three queries in contribution order.

```json
{
  "schema": 1,
  "id": "ember.shift-watch",
  "version": "1.1.0",
  "requires": {
    "extensions": 1,
    "features": [
      "overview.metric/1", "sessions.view/1",
      "overview.attention/1", "overview.offline/1", "sessions.background/1"
    ]
  },
  "contributes": [
    {"id":"pending","slot":"overview.metric/1","query":"overview.attention/1","scope":"selection"},
    {"id":"unavailable","slot":"overview.metric/1","query":"overview.offline/1","scope":"selection"},
    {"id":"jobs","slot":"sessions.view/1","query":"sessions.background/1","scope":"selection"}
  ],
  "permissions": ["overview.attention.read/1", "overview.offline.read/1", "sessions.view.render/1"]
}
```

```sh
hgs extension preview shift-watch-1.1.0.json
hgs extension diff shift-watch-1.0.0.json shift-watch-1.1.0.json
hgs extension check --compatibility shift-watch-1.1.0.json
```

Expect one addition, `sessions.view.render/1`, no removed permissions and a new
requirement for `sessions.view/1` at minor 0. Package versions order updates.
Each slot has its own major and minor, independent of the Zerus build.
Queries set their minimum automatically. Use [explicit API floors](extensions.md#check-compatibility-by-extension-type)
only if a package needs a later behavior within that major.

Try removing the last permission from a **copy**. Preview points to
`$.permissions` and prints the expected list. Remove an unwanted contribution
and its declarations instead of approving a permission you cannot justify.
Malformed JSON may give a line and column. Fix the file and rerun the diff.
Use `-` for one input from stdin. Exit 1 means rejected input or I/O failure,
2 means incorrect usage. Preview, diff (new version) and compatibility
return 3 for a valid package requiring a higher slot minor. A normal check
requires an installable package. The digest covers the canonical manifest,
so reformatting alone does not change it.

## Test installation and rejection

1. On a clean desktop profile, open **Settings → Extensions → Catalog →
   Import… → Import package…**. Choose the 1.0.0 file or expand **Paste or
   edit JSON**. Choose **Review package**, compare the permissions and
   expand **Package fingerprint** to compare digests, then **Install**. Enable it from **My extensions**.
2. Import 1.1.0 the same way. Read the new permission and choose **Cancel**.
   Confirm that 1.0.0 is still enabled. Review again and choose **Update**.
   The new version starts disabled. Enable it and try the filter.
3. Choose **Roll back…** on the package, review and confirm. Version 1.0.0
   returns disabled. Only the immediately previous version is kept and this
   rollback consumes it. Confirm the result before enabling again.

For a signed release, start the prototype under a separate ID when possible.
A signed catalog cannot take over an unsigned install by ID. To reuse an ID,
copy the manifest and record the enabled state and layout first. Removal
discards both installed versions. Only remove after verifying the new source,
the publisher key through an independent channel and the replacement file.
Import the signed catalog, review the offer and enable it separately. Check
the layout and reapply preferences as needed. There is no automatic trust,
settings or rollback transfer. See [signed catalogs](extensions.md#verify-a-signed-catalog).

## Show the share of failed tool calls

Try the [tool outcomes example](../crates/extension-contract/examples/tool-outcomes.json)
with `hgs extension preview`. Or generate your own file with
`hgs extension init ember.outcomes inspector > outcomes.json`. In the
`activity.groups/1` contribution change `rules.display` from `bars` to
`percentage`. Keep the two groups, one containing only `PostToolUse` and
one containing only `PostToolUseFailure`.

Run `hgs extension preview outcomes.json`. Look for `failurePercent`
in the first example. Two successes, one failure and seven other events
give 33.3%. Group names and order do not affect the calculation.
In **Plan & agents → Activity groups**, the live rate uses the latest
256 loaded positions and is unavailable when neither group has an event.

This display requires session inspector 1.3 and uses the existing
`activity.groups.render/1` permission. To support inspector 1.2, use
`counts` and keep the two totals separate. Bars use all eligible events
as their denominator.

## Share an offline catalog

```sh
hgs extension catalog build ember shift-watch-1.0.0.json > first.json
hgs extension catalog build ember shift-watch-1.1.0.json > second.json
hgs extension catalog check second.json
```

Compute the whole-file digest with `sha256sum second.json` on Linux or
`shasum -a 256 second.json` on macOS, including the final newline. Distribute
the file and provide this digest through a separate channel. Recipients
can check a manifest against an independently obtained digest with
`hgs extension check --expect-sha256 HEX FILE`. A catalog digest and a
package digest cover different bytes. For a known-bad release, use
`--withdraw shift-watch-1.0.0.json` on the second build and carry withdrawals
forward. A withdrawal is a warning tied to the exact package. It does not
disable existing installations. See [publisher commands](../crates/extension-contract/README.md)
for offline signing and key changes. Never submit a private key.

## Propose a listing or a new API

Use the [extension PR template](PULL_REQUEST_TEMPLATE/extension.md)
and [review process](../CONTRIBUTING.md#extension-submissions).
For a listing, include your source files and reproducible
[catalog release](../catalog/README.md). For an update, attach the output
of `hgs extension diff OLD NEW` and explain why each new permission is needed.

For an API request, describe a result the current queries cannot express.
For example, to compare two periods, specify the time windows, which events
to count and what to show when a window is empty or incomplete.
A proposal grants no new access. Keep using supported queries until the host
publishes the new contract.
