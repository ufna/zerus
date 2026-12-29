# Make your first Zerus extension

Build a shift handoff view that counts sessions needing attention and sessions
without current data. Then add a filter for background work. You can build,
test and prepare a proposal locally with the installed `hgs` and desktop app.
Use a new directory and UTF-8 files. Local work needs no account, compiler
or publisher key.

1. Choose a [starter](#start-with-a-working-package) or [work with an AI agent](#work-with-an-ai-agent).
   Both paths produce the same two manifests.
2. [Test installation, rejection and rollback](#test-installation-and-rejection).
3. For inclusion in Zerus, [submit a catalog PR](#propose-a-listing-or-a-new-api)
   to [ufna/zerus-extensions](https://github.com/ufna/zerus-extensions).
   An independent reviewer checks the proposal. A separate selection step
   includes approved packages in a signed application release.

You can also [share an offline catalog](#share-an-offline-catalog) or
[delegate a separate release](#delegate-a-release) through your own channel.

## Choose what to build

Start with the command for your intended result. These discovery commands
do not install packages, grant permissions or send messages.

| Result | Discover the API | What the author controls |
| --- | --- | --- |
| Data package | `hgs extension describe` | Select built-in queries and views. Zerus computes the values. The package executes no code. |
| [Session widget](#design-a-session-widget) | `hgs extension describe` → `examples.widget` | Choose which counts or percentages to show in the inspector, a session tab or both. |
| [Task board](extension-boards.md#package-defined-review-rules) | `hgs extension board --describe` | Use `hgs extension create ember.workflow workflow` to configure stage routing on the host's board model. The board has separate records from project Tasks. |
| [Offline metric](executable-extensions.md) | `hgs extension run --describe` | Calculate a result in WebAssembly from two counts supplied for one invocation. The module has no session access. |
| [Local service preview](resident-services.md) | `hgs extension resident --describe` | Run a WebAssembly service with private state, timers, a page and a session tab. It can observe up to four selected local Codex runs. Each proposed session effect requires native desktop confirmation. |

To experiment with a scheduler in a source checkout, try the
[offline trust trial](extension-provider-lab.md). It uses synthetic sessions
and has no installation or publication step.

For code, check `supported` on the intended computer. Stop if the command
is missing or the value is not `true`. Only data packages follow the
catalog submission steps below. Metrics and services use separate local
installation paths.

For a service, start with the [synthetic lab](extension-service-lab.md).
Run `hgs extension service --describe` for the guest interface and limits.
The lab and resident preview require x86-64 or arm64 Linux. Version 1
allows 2 KiB of private state encoded as 4,096 hex characters and up to
12 rows and four actions per view. Before targeting a real session, check
the resident description for grant combinations. For example, a single
installation cannot both start a session and receive a reply.

## Work with an AI agent

Give the agent the intended result, where it should appear and a concrete
example. For an update, give it the previous reviewed manifest too. Try
this request with just the installed CLI.

> Read `hgs guide extension` and `hgs extension describe`. Make a local
> package named ember.shift-watch 1.0.0 with Overview counters for sessions
> needing attention and sessions without current data. In 1.1.0 add a
> Background filter to Sessions. Show both previews, the exact new permission
> and why it is necessary. Run `hgs guide extension-submit`. Prepare a local
> first-release proposal and a draft listing. Flag any missing license,
> support or publisher details. Wait for authorization before sending a PR.
> Stop and explain any unsupported feature. If I have delegated delivery,
> use `hgs guide extension-delivery` for the authorized steps.

### Build from a draft

Run `hgs extension describe` locally. Read `apiVersion` first. The author
API has its own version, independent of the package version and each slot's
minimum API. Stop on an unknown version. For version 1, read `sdk.commands`
for arguments, `sdk.starters` for starting points, `io` for exit codes and
`submission` for the registry, required listing fields and local helper.
Use `queries` to choose the smallest set of contributions, `activity` for
event kinds, `widget` for views and rows and `limits` for package bounds.
If a query is missing, [propose it](#request-a-new-capability)
with a synthetic example. Packages can only select capabilities the host offers.
For a separate worked example, pass `examples.first` and `examples.update`
individually to `compose`.

The manifest always says `"scope":"selection"`. Match each query to its
`coverage` and `dataUse` in `describe` when explaining the package to users.
Keep these discovery fields out of drafts and manifests.

| Coverage | What the host uses |
| --- | --- |
| `allComputers` | Overview totals across all computers in the window, independent of filters in Sessions. |
| `filteredSessions` | The current Sessions list. The Background filter respects the other filters and requires fresh status data. |
| `selectedSession` | Already loaded data for the selected session. Activity counts cover a bounded window without a guaranteed time range. |
| `selectedTeamPhase` | Complete live task and check counts in the selected phase in **Teams → Layers**. Requires the Agent Teams preview. |
| `localProviderBoard` | The package's own board on this computer. The host can schedule work on a protected board. |
| `linkedConversation` | Board tasks explicitly linked to this machine and conversation. |

The two Overview totals in this example count sessions separately.
`overview.offline/1` counts known sessions on computers without fresh status
data. If a computer loses its connection while it has three sessions,
those sessions contribute three to that counter. An idle session on a
computer with fresh data contributes zero. The window can show partial
coverage before a computer supplies its first rows.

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
hgs extension dev shift-watch-1.0.0.json
hgs extension validate shift-watch-1.0.0.json
hgs extension draft shift-watch-1.0.0.json > update.draft.json
```

In `update.draft.json`, set `version` to `1.1.0` and append
`{"id":"jobs","query":"sessions.background/1"}` to `contributes`.
Keep contribution IDs and queries unique. Supply `rules` only for
`activity.groups/1` and `widget` only for `activity.counts/1`.
Omit unused fields. Extra keys and nulls are rejected. The CLI derives
slots, scope, features and exact permissions.
If the original draft had a top-level `minimum` array, preserve the
entries for used slots in first-use order. For example, an inspector
package might declare `"minimum":[{"slot":"session.inspector/1","minor":3}]`.
The shift handoff draft needs no explicit minimum.

```sh
hgs extension compose update.draft.json > shift-watch-1.1.0.json
hgs extension review shift-watch-1.0.0.json shift-watch-1.1.0.json > change.json
hgs extension dev shift-watch-1.1.0.json
hgs extension validate shift-watch-1.1.0.json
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
present to fix the draft or command. Exit 3 means a required API minor
exceeds this host's support. Inspect stdout for diagnostics. In particular,
`submit` returns the review alone on exit 3. Discard that output as a
proposal. Keep the explicit minimum and check the target host. Proceed only
on exit 0. Keep credentials and live session data out of prompts and artifacts.

## Start with a working package

```sh
hgs extension --help
hgs extension create ember.shift-watch > shift-watch-1.0.0.json
hgs extension dev shift-watch-1.0.0.json
hgs extension validate shift-watch-1.0.0.json
```

`ember` is an example namespace. Pick your own for distribution. Use lowercase
letters, digits and internal hyphens, with a letter first in every dot-separated
part. Reserve `studio`, `zerus` and `review`. Keep the ID unchanged across updates.

Pass a starter after the ID or omit it for `overview`.

| Starter | What you get |
| --- | --- |
| `overview` | Two Overview counters |
| `background` | A Background filter in Sessions |
| `inspector` | Tool outcomes grouped by event kind and plan progress in the side panel |
| `teams` | Accepted, remaining and cancelled counts in the selected team phase |
| `board` | A [local task board and a session tab](extension-boards.md) |
| `workflow` | A board with a review route and a limit on rework rounds |

`dev` runs one preview on synthetic data. Changing a group changes which
sample events it counts. `validate` checks the manifest, prints the preview,
lists each grant and gives the canonical digest. Zerus performs all
calculations. A package cannot read messages, open files or run scripts.

The older commands remain available. `init ID overview` produces the same
manifest as `create ID`. `preview FILE` and `review FILE` produce the same
reports as `dev FILE` and `validate FILE`, respectively.

Use `hgs extension schema > manifest.schema.json` and associate that file with
your manifests in the editor. Keep the schema reference outside the manifest.
`hgs extension check --contracts` lists the available slots and queries.
Run the native check even if your editor is happy. It also checks limits,
duplicates, feature order and permissions across entries.

## Maintain an older board

Use the `workflow` starter to define stage routing. The old `studio` starter
and scheduling commands are retired. You can still validate a historical
manifest, verify its digest and read [saved plans and handoffs](extension-team-engine.md).
When updating one, remove `engine` and review the resulting manifest before
submitting it. The original installation keeps its history.

## Add a Teams phase card

Create the [phase progress example](../crates/extension-contract/examples/phase-progress.json) in an empty directory.

```sh
hgs extension create ember.phase-progress teams > phase.json
hgs extension dev phase.json
hgs extension validate phase.json
```

The example requires `teams.phase/1` at 1.0. Its `teams.progress/1` query
uses the single permission `teams.progress.render/1`. On the synthetic
preview, three items are accepted, two remain and one was cancelled.
The progress bar shows three of five. Each task or check counts once.
A review or test stage of an existing task contributes no extra item.

After installing and enabling the package, open an existing team in
**Layers** and select a published phase. [Agent Teams preview](agent-teams.md#switching-the-preview-on)
must already be on. The package cannot activate the preview or send
commands. The host shows one card for all enabled packages that request
this metric. It hides the card for a draft, a stale read or an incomplete
live snapshot. Counts cover the phase before local view filters.
They do not determine acceptance of the phase or completion of the team.

For phase templates and dependency graphs see [Propose a phase](extension-workflows.md#propose-a-phase).
A [local executable metric](executable-extensions.md) can also calculate
a percentage from counts you supply. Neither command modifies a team.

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
hgs extension dev shift-watch-1.1.0.json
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

1. On a clean desktop profile, open **Settings → Extensions → More →
   Import… → Import package…**. Choose the 1.0.0 file or expand **Paste or
   edit JSON**. Choose **Review package**, compare permissions and expand
   **Package fingerprint** to check the digest. Choose **Install**, then
   enable it from **My extensions → Local packages**.
2. Import 1.1.0 the same way. Read the new permission and choose **Cancel**.
   Confirm that 1.0.0 is still enabled. Review again and choose **Update**.
   The new version starts disabled. Enable it and try the filter.
3. Choose **Roll back…** on the package, review and confirm. Version 1.0.0
   returns disabled. Only the immediately previous version is kept and this
   rollback consumes it. Confirm the result before enabling again.

For independent distribution in a publisher-signed catalog, prototype under
a separate ID when possible.
A signed catalog cannot take over an unsigned install by ID. To reuse an ID,
copy the manifest and record the enabled state and layout first. Removal
discards both installed versions. Only remove after verifying the new source,
the publisher key through an independent channel and the replacement file.
Import the signed catalog, review the offer and enable it separately. Check
the layout and reapply preferences as needed. There is no automatic trust,
settings or rollback transfer. See [signed catalogs](extensions.md#verify-a-signed-catalog).

## Design a session widget

A data package can define its own views using the selected session's loaded
Activity counts. Start with `examples.widget` in `hgs extension describe`
or this smaller draft. It shows the share of messages that are replies,
with a second view for the number of tool outcomes.

```sh
hgs extension compose - > activity.json <<'JSON'
{
  "id": "ember.messages",
  "version": "1.0.0",
  "contributes": [{
    "id": "cycle",
    "query": "activity.counts/1",
    "widget": {
      "title": "Session activity",
      "placements": ["inspector", "tab"],
      "views": [
        {"name": "Messages", "rows": [
          {"label": "Reply share", "count": ["AgentMessage"], "of": ["UserPromptSubmit", "AgentMessage"]},
          {"label": "Prompts", "count": ["UserPromptSubmit"]}
        ]},
        {"name": "Tools", "rows": [
          {"label": "Outcomes", "count": ["PostToolUse", "PostToolUseFailure"]}
        ]}
      ]
    }
  }]
}
JSON
hgs extension dev activity.json
hgs extension validate activity.json
```

In the synthetic preview, one reply and one prompt give a 50% reply share.
The Tools view counts three outcomes. Check for the single render grant
`activity.counts.render/1` on `session.widget/1` at minor 0. Enabling the
package lets the local `cycle` command advance through these views. The
inspector shows the first row of the current view. The tab shows all rows.
Choose either placement alone by omitting the other from `placements`.

Use 1–4 views with distinct names and 1–4 rows with distinct labels per
view. Each `count` or `of` sums 1–8 distinct kinds from `activity.kinds`.
Omit `of` for a raw count. For a percentage, include every `count` kind
in `of`. If that denominator is zero, the preview reports `percent: null`.
See the [widget contract](../crates/extension-contract/README.md#build-a-session-widget-from-activity-counts)
for text limits and the [full example](../crates/extension-contract/examples/widget.json)
for a tool failure rate. The widget cannot request older events.

## Show the share of failed tool calls

For a new widget, use `"count": ["PostToolUseFailure"]` and
`"of": ["PostToolUse", "PostToolUseFailure"]`. Older packages can keep the
legacy inspector percentage.

Try the [tool outcomes example](../crates/extension-contract/examples/tool-outcomes.json)
with `hgs extension dev`. Or generate your own file with
`hgs extension create ember.outcomes inspector > outcomes.json`. In the
`activity.groups/1` contribution change `rules.display` from `bars` to
`percentage`. Keep the two groups, one containing only `PostToolUse` and
one containing only `PostToolUseFailure`.

Run `hgs extension dev outcomes.json`. Look for `failurePercent`
in the first example. Two successes, one failure and seven other events
give 33.3%. Group names and order do not affect the calculation.
In **Plan & agents → Activity groups**, the live rate uses the latest
256 loaded positions and is unavailable when neither group has an event.

This display requires session inspector 1.3 and uses the existing
`activity.groups.render/1` permission. To support inspector 1.2, use
`counts` and keep the two totals separate. Bars use all eligible events
as their denominator.

## Propose a listing or a new API

Use [ufna/zerus-extensions](https://github.com/ufna/zerus-extensions)
for packages. Run `hgs guide extension-submit` for the short agent workflow.
The same steps apply to an authorized agent and a person. Submitting a
package requires no signing key or repository administration access.

### Register the publisher

Check [publishing access](https://github.com/ufna/zerus-extensions/blob/main/catalog/publishers.json)
on trusted main. The first label of `ember.shift-watch` is the publisher's
namespace. Use your own registered name throughout the example. For a new
namespace, [request registration](https://github.com/ufna/zerus-extensions/issues/new?template=publisher.md)
and follow the [publisher process](https://github.com/ufna/zerus-extensions/blob/main/catalog/PUBLISHERS.md).
Propose the grant in a separate PR with proof of project control, a support
route and the actual GitHub login and numeric account ID. Wait for the grant
to merge. Only an authorized owner or maintainer can propose a release.

### Prepare a package PR

Fork [ufna/zerus-extensions](https://github.com/ufna/zerus-extensions).
Use a clean checkout named `zerus-extensions` and create a branch from
trusted upstream main. With a fresh clone, set `FORK_OWNER` to the GitHub
login that owns your fork. Use a separate remote so pushes go to your fork.

```sh
git clone https://github.com/ufna/zerus-extensions.git
git -C zerus-extensions remote add fork "https://github.com/${FORK_OWNER}/zerus-extensions.git"
git -C zerus-extensions switch -c submit-watch
```

Keep the working files **outside** the checkout. From its parent directory, choose one of the following commands. For a
first release, use the new manifest alone.

```sh
hgs extension submit shift-watch-1.0.0.json > proposal.json
```

For an update, include the previous published manifest from trusted main.
This example assumes 1.0.0 has shipped. Adjust the namespace and path to match.

```sh
hgs extension submit shift-watch-1.1.0.json \
  --previous zerus-extensions/catalog/ember/manifests/shift-watch-1.0.0.json > proposal.json
```

`submit` prints a local JSON proposal to stdout. It never writes to the
checkout, opens a PR or publishes a package. On exit 0 check `apiVersion`
1 and `kind` equal to `zerus-extension-proposal`. Check the package ID,
`namespace`, `manifestPath` and `review.preview.digest`. For an update,
verify `previous.version` and `previous.digest` against the last release.
For a first release `previous` is null.

Write [listing.json](https://github.com/ufna/zerus-extensions/blob/main/catalog/LISTINGS.md)
beside the proposal. This first-release example uses a sample license and
support URL. Replace them with verified details before review.

```json
{
  "schema": 1,
  "id": "ember.shift-watch",
  "version": "1.0.0",
  "defaultLocale": "en",
  "locales": {
    "en": {
      "name": "Shift Watch",
      "description": "See separate totals in Overview for sessions needing attention and sessions without fresh status data.",
      "dataUse": "Zerus counts sessions across all computers in the window. Status freshness follows the computer's status feed."
    }
  },
  "license": "MIT",
  "support": "https://example.org/support",
  "history": [{"version":"1.0.0","summary":"Add two Overview counters."}]
}
```

On updates, use the published listing. Match the new manifest version,
revise the description and data use for changed permissions and prepend the
release note. Keep up to 16 notes in descending order.

From the clean catalog root, run its trusted helper with a current installed
`hgs`. Never execute tools from a proposed change to verify that change.

```sh
python3 -B tools/submit.py ../proposal.json ../listing.json
```

A `prepared` result means the helper wrote candidate files locally. On a
`blocked` result, read `reason` on stderr and check the checkout before retrying.
Inspect the diff for just your namespace. Verify the manifest, listing, generated
catalog and review record. Preserve earlier releases and withdrawals.
Use `hgs extension template` or the [PR template](PULL_REQUEST_TEMPLATE/extension.md)
to describe the result, tests and rollback. Explain each new permission in
`review.update.permissionsAdded` using `review.handoff.grants`. When authorized,
commit only your namespace under `catalog/`. From the checkout, push the
reviewed branch with `git push -u fork HEAD` and open a PR against
`ufna/zerus-extensions` main.

### Review and inclusion in Zerus

An [independent reviewer](https://github.com/ufna/zerus-extensions/blob/main/catalog/README.md#review-a-submission)
checks ownership, permissions, history and listing at the exact candidate
commit using trusted tools. A local preflight cannot
approve a change. After a rejection, regenerate from the protected base and
request review of the revised commit.

Merging the PR records the catalog release. A separate operator change
[pins the selected release and listing hashes](../catalog/OFFICIAL.md).
A signed Zerus release carries that snapshot. Users find selected packages under
**Settings → Extensions → Catalog**, review the installation and enable
it separately. Existing installations never poll GitHub for new listings.

### Withdraw a package

Follow the [catalog withdrawal guide](https://github.com/ufna/zerus-extensions/blob/main/WITHDRAW.md).
In a clean checkout of trusted catalog main, independently verify the
canonical digest of the current offer and set `CURRENT_DIGEST` to it.
Replace the example package ID.

```sh
python3 -B tools/withdraw.py ember.shift-watch --digest "$CURRENT_DIGEST"
```

Optionally supply `--actor LOGIN --actor-id ID` to check the submitting
account and `--hgs ABS` for a trusted absolute CLI path. Check that the diff
removes the listing, withdraws every previously offered version of this ID,
preserves past releases and leaves unrelated packages available. Submit it
as a separate PR for review. Existing users keep their local copy and see
a warning when the updated catalog reaches them.

### Request a new capability

In the [Zerus project](https://github.com/ufna/zerus), describe a result
the current queries cannot express.
For example, to compare two periods, specify the time windows, which events
to count and what to show when a window is empty or incomplete.
A proposal grants no new access. Keep using supported queries until the host
publishes the new contract.

## Share an offline catalog

For a private exchange, assemble an unsigned catalog yourself.
The official submission tool handles this step for catalog PRs.
Use `hgs extension catalog build --help` for examples, including a catalog
with only withdrawals.

```sh
hgs extension catalog build ember shift-watch-1.0.0.json > first.json
hgs extension catalog build ember shift-watch-1.1.0.json > second.json
hgs extension catalog check second.json
```

Compute the whole-file digest with `hgs extension digest second.json`,
including the final newline. Distribute the file and provide this digest
through a separate channel. Recipients
can check a manifest against an independently obtained digest with
`hgs extension check --expect-sha256 HEX FILE`. A catalog digest and a
package digest cover different bytes. For a known-bad release, use
`--withdraw shift-watch-1.0.0.json` on the second build and carry withdrawals
forward. A withdrawal is a warning tied to the exact package. It does not
disable existing installations. See [publisher commands](../crates/extension-contract/README.md)
for offline signing and key changes. Never submit a private key.

## Delegate a release

For distribution through a separate channel, the owner can authorize a
whole workflow or a single operation. This path uses an independently
trusted signer and destination. For example,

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
placeholders with reviewed values. Keep the arguments in the exact order
shown in `describe` under `delivery`. In particular, put `--expect-sha256`
before `--signer` and `--current` before `--key` on signed updates.
Pin **the whole file**, including any
final newline, with the corresponding `digest` result. Keep outputs in
fresh files. Never overwrite an input with redirected output.

```sh
hgs extension catalog build ember shift-watch-1.1.0.json > catalog.json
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
(Windows retains SystemRoot). On Linux and macOS only standard input,
output and error pass through exec. If Zerus cannot establish the descriptor
boundary it refuses the launch. Use an executable with an absolute interpreter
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
