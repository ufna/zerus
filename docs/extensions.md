# Extensions

The built-in Tasks provider is statically linked. Older packages retain [read-only planner history](extension-team-engine.md). See the [extension host design](extension-host-design.md) for ownership and release criteria.

Open **Settings → Extensions** to manage this computer's providers,
optional features and installed packages. Browse the offline **Catalog**
to add views. A package selects supported metrics, filters, side panel cards,
team phase summaries or a [staged task board with role controls, remote sync and a session tab](extension-boards.md). Zerus owns the data and operations. Catalog packages contain data only.
Use [Executable metrics](executable-extensions.md#use-the-desktop-manager)
for separately reviewed local WebAssembly files. The two stores have
separate grants, limits and revisions.

To run a trusted Python tool on this computer, open **My extensions → Local
providers → Add provider…**. [Install the Focus queue example](provider-sdk.md#install-a-local-tool)
to try its page, session tab and commands. The desktop asks for trust on
enable. Adding a local tool gives it no control over agents.

[Create your first package](extension-author.md) with the installed
`hgs extension` commands. Use `create` for a starter, `dev` for a synthetic
preview, `validate` to check permissions and compatibility and `submit` for
a local proposal. An AI agent can follow `hgs guide extension` and
`hgs guide extension-submit`. The [submission guide](extension-author.md#propose-a-listing-or-a-new-api)
explains how to propose packages in [ufna/zerus-extensions](https://github.com/ufna/zerus-extensions).
For independent distribution, you can [delegate a release](extension-author.md#delegate-a-release)
to an agent using a separate signer and destination.

For safety decisions and private reporting see [Extension incidents](extension-incidents.md).
For release checks see [Public launch qualification](../catalog/QUALIFICATION.md).

[Browse the official catalog online](https://ufna.github.io/zerus-extensions/).
See [Teams workflows and extension links](extension-workflows.md) for phase
drafts, [offline executable metrics](executable-extensions.md) and desktop
activation. The [manager design review](extension-manager-ux.md) describes
the discovery and permission changes.

For a local Linux service with private state, timers and a session tab, see the [resident author preview](resident-services.md). Try [Relay desk](../examples/relay-desk) to coordinate two sessions with [read-only observations](resident-services.md#observe-a-set-of-sessions) and one message recipient. [Review loop](../examples/review-loop) uses [one numeric reply](resident-services.md#receive-one-reply-to-a-reviewed-message) from the original recipient to decide whether to request another review. [Revision desk](../examples/revision-desk) sends separate requests to [two explicitly granted recipients](resident-services.md#choose-between-two-recipients). A person may include a [selected text snapshot](resident-services.md#send-a-text-snapshot) with a confirmed message. A guest may [require a second selection](resident-services.md#compare-a-reply-with-the-sent-copy) before it receives a designated reply code. After a match, a person can [save the exact sent copy](resident-services.md#save-a-matching-copy) to a new file. Independent tools can [recheck the evidence](resident-services.md#check-a-match-from-an-independent-tool), as in the [small Git review trial](../examples/revision-desk/git-review.md). Services can propose messages, [interrupt a working turn](resident-services.md#interrupt-a-working-turn), launch blank Codex sessions in shared or [separate working folders](resident-services.md#start-in-a-separate-worktree), switch observation and [propose one message to the created session](resident-services.md#propose-one-message-after-switching). Each operation needs native review. This preview has a separate installation and permission model.

## What a person can change

You can also reach this screen from **Settings → Agents → Manage extensions**.

| Where | What you can do |
| --- | --- |
| **My extensions** | Show or hide providers, switch built-in features on or off and manage local packages. Choose **Updates** to review available replacements. |
| **Catalog** | Find packages by task, check their permissions and review installation. |
| **More** | Open profiles, change the order, troubleshoot, inspect publishers and sources or import a file. |
| **More → Developer tools** | Compare catalog entries, review kits and inspect supported API versions. |
| **More → Package tools** | Import a manifest, try examples, manage a saved Activity snapshot and inspect package diagnostics. |

In **My extensions**, search by name,
capability or ID. For example, search for `provider.codex` to see the
Codex adapter or `ACP` to compare transports. The counts follow the search.
**Disabled and hidden** shows hidden agents, optional features that are off
and disabled packages.
An installed package and a built-in can have the same ID. They remain
separate entries with different controls.

Extension settings and packages belong to the desktop profile on this
computer. Connecting a remote session leaves its host unchanged. To
compare an imported profile with your installed packages, choose
**More → Profiles… → Review changes**. See [Save and share an extension profile](#save-and-share-an-extension-profile).

Authors and reviewers can use the [closed pilot brief](../catalog/PILOT.md).

### Find a publisher and review access

Open **Settings → Extensions → More → Publishers**. The directory reflects
the publisher registry and release records included in this build. It works offline. Search by namespace, GitHub handle or
package ID. The directory and your personal extensions keep separate
searches. If one publisher matches, its card opens automatically.

- Expand a package to see its required interfaces, permissions and
  fingerprint. The card separates current offers from withdrawn versions.
  Earlier releases keep their original records.
- **Publishing access** shows the recorded owner and maintainers.
  **Decision history** lists the affected accounts, reasons, reviewers
  and evidence when available. Suspension pauses submissions. Retirement
  reserves the name and ends support.
- **Review queue** opens extension PRs on GitHub. **Current registry**
  opens the latest journal on main. Check it before acting because the
  installed snapshot can be older. Use the [catalog registry](https://github.com/ufna/zerus-extensions/blob/main/catalog/publishers.json)
  and [publisher process](https://github.com/ufna/zerus-extensions/blob/main/catalog/PUBLISHERS.md)
  to request a grant, removal, suspension, transfer or retirement.

The directory describes who can propose releases in the catalog repository.
It does not establish trust in a signing key. Opening it never enrolls
a source, installs an extension or sends a request to GitHub. Only an
explicit link opens the browser. Independently distributed packages
can have publishers outside this directory.

### Read an extension card

Select the name or chevron to expand a card. You can also press **Enter**
in the manager search to focus the first matching card, then **Enter**
again to open its details. Browsing the cards uses registered metadata
and the existing package list. It does not probe agents or sign-ins.

| Card | What its status controls | What the details show |
| --- | --- | --- |
| Provider adapter | Visibility in New session on this device | Account group, preview requirements, supported capabilities and setup links |
| Built-in feature | An optional part of the interface | Where it appears, what data or settings it needs and links to related settings where available |
| Local package | Whether the installed version is enabled | Contributions, required API version and features, permissions, fingerprint and any grouping rules |

Search for `Cursor` to see both Cursor and Grok Build, which share an
account group. Use `provider.cursor` to find the exact ID. Device options
are grouped with the feature they affect. Changing a switch is separate
from opening the details. A local package uses the catalog name and
description only when its ID, version, permissions and fingerprint match
the shipped entry. Other copies show their actual ID and contributions.

### Troubleshoot extensions

Choose **Settings → Extensions → More → Troubleshoot extensions**. The panel
uses the current inventory, compatibility checks, saved withdrawal warnings
and the latest repository and package change errors in this window. It
keeps only an error category. Opening the panel does not contact a server.

Choose **Pause in this window** and try the affected view again. Optional
built-in views, previews and package contributions disappear temporarily.
The switches and order editor still reflect saved choices. Profiles,
Activity snapshots, provider accounts and running agents remain intact.
**Resume extensions** or reload the window to end the pause. Resume uses
the latest configuration, including changes made during the pause. This
control does not diagnose a window that cannot start.

### Browse the offline catalog

Open **Settings → Extensions → Catalog**. The catalog combines examples
with a [reviewed snapshot](#how-packages-reach-the-desktop-catalog) carried
by this build. You can browse and review the included packages offline.
**My extensions** counts the existing inventory on this computer separately.

Search by task, title, package ID such as `kiln.batch-watch`, version or
capability such as `session.progress.render/1`. A full package ID narrows
package results to that ID. Use spaces instead of dots to search for the
words separately. From **My extensions → All**, choose **View catalog matches**
to keep your search. Open **Details** to inspect permissions, version and
fingerprint. For a reviewed listing, you can also check the publisher
namespace, license and data use.

**Filters** narrows results by publisher, type, availability or API
compatibility. The publisher selector distinguishes items included with
Zerus from an open file's namespace. A name alone cannot prove ownership.
Choose **More → Developer tools** for **Compare** when two or more offers
match, the [Studio kit](../client/src/extensions/examples/profiles/studio-kit.json)
and the kit filter. You can also search for the kit by name. A kit counts
only missing package IDs against the 16 installed packages allowed on this
computer. At the limit you can still update existing packages.

Before confirming, check the source, preview, permission changes and any
saved profile requirements. A name match alone cannot supply trusted credits
or a support destination. For a file without verified attribution, ask the
sender for the license and support contact. Shared counters and views can
come from several enabled packages. Different grouping rules can share
one card. Disabling a package retains its installed files. Removing one
discards its publisher binding and rollback copy. Profiles and saved
Activity snapshots remain. A profile still requires the exact package
it originally referenced.

The initial official selection includes three first-party Kiln packages
from the [original release](../catalog/kiln/releases/1.0.0/kiln.json).
They predate the external submission process. The rest of the table
shows the bundled examples and Studio kit.

| Listing | Where it appears |
| --- | --- |
| Batch Watch | Completed and failed tool counts and plan progress for one session |
| Fleet Pulse | Active and total session counts across computers |
| Shift Handoff | Plan progress, subagent activity and an Activity breakdown |
| Fleet review | Attention and missing-data counters in Overview |
| Background sessions | A session filter and the attention counter in Overview |
| Plan and subagents | Plan progress and subagent activity in the side panel |
| Activity breakdown | Counts by event kind for the selected session |
| Activity groups | Groups for messages, tool events and errors in the side panel |
| Studio kit | A profile with Activity groups and Plan and subagents |

**Review installation…** checks the selected manifest with the native
validator. Confirm **Install** and then **Review and enable…** separately.
An older installed copy offers **Review update…**. If the installed copy
is newer or differs at the same version, **Manage** takes you to the
installed package for inspection. No catalog action silently replaces it.
**Review kit…** checks all included files before opening the ordinary
kit review. For a file from another computer, choose **More → Import…**.
Personal imports stay in **My extensions → Local packages** or **More →
Profiles…**. These imports never register a catalog source.

### How packages reach the desktop catalog

1. A publisher [registers a namespace](https://github.com/ufna/zerus-extensions/blob/main/catalog/PUBLISHERS.md)
   in a separate PR. An active publisher uses `hgs extension submit` and
   the trusted `tools/submit.py` from a clean checkout of
   [ufna/zerus-extensions](https://github.com/ufna/zerus-extensions) main to
   prepare the release. Both proposal and listing inputs stay outside
   the checkout. See the [walkthrough](extension-author.md#prepare-a-package-pr).
2. An independent reviewer checks publisher access, changes to permissions
   and the reproduced release at the exact proposed commit. Merging records
   the new release in the catalog repository.
3. In a separate change, the operator [pins the selected releases](../catalog/OFFICIAL.md),
   including their review and listing hashes. The signed application release
   carries a [fixed snapshot](../client/src/extensions/official.json) with
   the selected manifests, listings and withdrawal notices. A catalog PR
   alone cannot change an installed desktop.
4. Each installation requires review. The native validator
   checks the manifest and expected fingerprint. The package starts disabled.
   A signed application does not establish a separate publisher signing key.
   A package bound to a publisher key still requires a signed update from
   that publisher.

The [catalog registry](../client/src/extensions/extensionCatalog.ts) binds
descriptions to exact package identities. Browsing, searching and opening
details perform no native preview, file scan, provider probe or download.
New bundled selections arrive with application updates. Separately opened
catalogs have their [own verification rules](#open-a-catalog-from-another-author).

### Review package updates

**Settings → Extensions → My extensions → Updates** compares this computer's
inventory with the bundled packages and the currently open catalog.
To check a repository, open its catalog in **More → Sources**.
Browsing Updates never polls a mirror.
Closing or expiring a catalog removes its offers. A saved withdrawal warning
remains visible even when the catalog offers no replacement.

* Review the installed and proposed versions, source, added and removed
  permissions and any publisher key change. Incompatible API requirements,
  conflicting content and publisher restrictions have separate explanations.
* **Cancel** keeps the current version and enabled state. **Update** uses
  the existing native review and verification path. The replacement starts
  disabled. The previous version becomes the single rollback copy. Review
  any known withdrawal warning before rolling back.
* **Remind me tomorrow** defers an offer for 24 hours. **Skip this version**
  moves it to the postponed list while that offer is available. Use **Show
  update again** to restore it. The catalog remains available throughout.
  A changed package digest, signing key, handover or repository identity
  invalidates that choice. Withdrawals of the installed copy override it.
* The device keeps at most 64 choices in a 32 KiB preference outside
  exported profiles. These choices never authorize updates. If the list
  cannot be decoded, all offers remain visible. **Reset update choices…**
  clears the preference after confirmation without changing any packages.

### Import a separately released catalog

Download the raw [Kiln 1.0.0 catalog](../catalog/kiln/releases/1.0.0/kiln.json)
from a reviewed commit. Choose **More → Import… → Open
catalog file…** and check the source and fingerprints. The three packages
support different combinations of Overview, plan, subagent and Activity
views. This unsigned file can contain the same versions as the bundled
listings. For identical unsigned offers Zerus can show just the file row.
The [release guide](../catalog/README.md) explains the separate package,
catalog and interface versions, and how to reproduce the file offline.

### Try a second catalog without a server

Choose **More → Import… → Examples and developer tools →
Open example catalog**. Zerus checks
the [Batch Watch example](../client/src/extensions/examples/catalogs/kiln.json)
through the native file validator. It shows a withdrawn 1.0.0 and an
available 1.1.0. The package adds two tool outcome counts and plan progress
to the selected session. The listing is unsigned and shipped with the app.
Opening it performs no download and makes no changes. Installation is real
and needs the usual review. Close the catalog to return to the file picker.

### Check compatibility by extension type

Open **Settings → Extensions → More → Developer tools → For developers** to see
what this computer implements. Expand **Package compatibility** during
review or in a local package to compare the minimum and available versions.
This reads a fixed local table on demand. It never contacts an agent, an
account or a catalog server.

A package works across Zerus releases that provide all the interfaces it
uses. Three separate decisions apply.

| Question | Input | Rule |
| --- | --- | --- |
| Can the host read it? | Manifest schema and base extension protocol | Both are 1 for the current format |
| Can it run? | Each slot major, required minor, exact queries and permissions | Match the major and satisfy every minimum in the package |
| Can it replace the installed copy? | Package ID, package version, fingerprint and publisher history | Apply the usual update and review checks independently |

| Package interface | Available | How the minimum is inferred |
| --- | --- | --- |
| Overview metrics, `overview.metric/1` | 1.0 | All four counters use 1.0 |
| Session views, `sessions.view/1` | 1.0 | The Background filter uses 1.0 |
| Team phases, `teams.phase/1` | 1.0 | The phase progress card requires Agent Teams preview |
| Session side panel, `session.inspector/1` | 1.3 | Progress and subagents use 1.0, Activity breakdown 1.1, group bars and counts 1.2, and the tool failure rate 1.3 |

For example, a package with plan progress and grouped Activity counts
requires inspector 1.2. Switching its groups to the tool failure rate
raises that requirement to 1.3 without adding a permission. If a
progress-only package explicitly requests inspector 1.4, the current
1.3 host understands its declarations and lists it as unavailable.
Other offers stay usable. An inspector 2 host must also implement the
1.x interface to support a 1.x package. Changes to the inspector leave
the other types alone.

The [native table](../crates/extension-contract/src/contracts.rs) is shared
by package admission, desktop inspection and the offline checker. Additive
changes preserve the meanings, data limits and permissions of existing
queries. A breaking change gets a new major ID and a separate implementation.
A higher minor cannot authorize an unknown query or expand an old grant.
These public slots are for data packages. Native provider adapters and
built-in features still ship as compiled registrations with the host.

### Compare catalog support and plan an API migration

For each intended computer collect the output of `hgs extension check --contracts`.
Compare the separate major-qualified slots against the `requires` of **each**
offer in the reproduced [review record](../catalog/kiln/releases/1.0.0/review.json).
A missing slot or a lower minor leaves that offer unavailable. This matrix for
Kiln 1.0.0 assumes overview metrics 1.0 in every column. Columns denote
advertised inspector capabilities, independent of the Zerus build number.

| Offer | Inspector absent or 1.0 | 1.1 | 1.2 | 1.3 |
| --- | --- | --- | --- | --- |
| Fleet Pulse 1.0.0 | Available | Available | Available | Available |
| Shift Handoff 1.0.0 | Unavailable | Available | Available | Available |
| Batch Watch 1.1.0 | Unavailable | Unavailable | Available | Available |

Run `hgs extension check --compatibility FILE` and `hgs extension check FILE`
on the actual target before delivery. A declaration using a newer known minor
returns exit code 3 with the affected slot. Unknown interfaces fail closed.
Even when every floor is met, each package still needs valid permissions
and an approved publisher and update path for that computer.

For a breaking change, document the successor, affected queries and new
permissions before deprecating the old major. Publish a migration example
and test the oldest advertised contract and the current one. Keep the old
major discoverable while supported. Announce retirement and its effects on
installed packages before removing it. A retired interface is unavailable.
Never reinterpret an old manifest or silently grant a replacement permission.

### Check built-in features and provider adapters

In **My extensions**, expand a feature or provider and open **API versions**.
The table compares the required and available versions of each compiled
interface. A required major must match and the available minor must be at
least the required minor. The app version plays no part in this comparison.

- The [client registry](../client/src/extensions/registry.ts) declares 11
  `builtin.*` interfaces. It checks each of the 18 feature registrations
  once. A mismatch leaves its card inspectable but prevents activation
  and preference changes. Applying a profile skips unavailable features
  and their options without erasing saved choices.
- The [adapter inventory](../client/src/extensions/provider-adapters.json)
  tracks `provider.catalog`, `provider.defaults`, `provider.launch`,
  `provider.history`, `provider.acp` and `provider.binding` independently.
  The catalog interface at 1.1 includes availability reporting used by
  Claude. The ACP adapter interface at 1.1 includes usage arguments used
  by Grok Build. This is the internal adapter version. It says nothing
  about a remote agent's ACP wire version or installed binary.
  The Rust registration test checks the inventory and the client only
  lists capabilities with a compatible contract. Launch and account
  routing remain compiled into the CLI.

These interfaces are distinct from the JSON package API, including when
both contribute to the same side panel. Imported data cannot request
access to provider operations. Opening these details reads registered
metadata without probing an account, agent or computer.

### Check the pinned GitHub copy

Choose **More → Import… → Examples and developer tools → Open from GitHub**
to fetch the same example over HTTPS from
`raw.githubusercontent.com`. This contacts GitHub and discloses your IP
address. The request carries no accounts, sessions, package inventory
or credentials from Zerus. One background operation can run at a time.
The request has a ten-second timeout and a 256 KiB body limit.
The OS may finish a DNS lookup after the request times out. Zerus does
not retry automatically. Browsing, startup and editing a search do not
trigger this operation.

The pin checks the reviewed example's bytes independently of each
package's API requirements. Multiple releases can use the same snapshot.
The desktop release fixes the repository, immutable Git commit, path
and SHA-256 of the entire file. A redirect, incomplete response, changed
bytes or invalid catalog leaves no offers from that request. Open the
bundled example separately if needed. The GitHub view shows the commit
and file digest. A successful check establishes an exact match to the
reviewed build. It establishes neither publisher ownership nor freshness.
The ordinary manifest checks, publisher restrictions, disabled installation
and separate permission review still apply.

See the [catalog maintenance guide](../client/src/extensions/examples/catalogs/README.md)
to reproduce the reviewed snapshot or propose a replacement. Sources with
independent updates have separate enrollment and recovery requirements.

### Open a catalog from another author

In **Settings → Extensions → More → Import…**, choose
**Open catalog file…** or **Paste catalog JSON…**. Zerus checks the
entire document before showing any offers. Search matches package IDs,
capabilities and event groups alongside the bundled listings. The file
stays available while you switch filters in Extensions. **Close catalog**
discards the preview and leaves installed packages alone. To compare a
later edition, close the first file and open the next one.

An otherwise valid offer that requires a higher minor appears with its
ID, fingerprint and the first unmet requirement. It has no install action.
Signatures still cover every listing in its original position, including
unavailable packages. Withdrawals remain visible. A malformed record,
unknown major or query, incorrect permission or changed digest still
rejects the whole file.

The namespace groups packages. Anyone can use the same name. A SHA-256
fingerprint identifies the exact manifest but cannot establish who wrote
it. Check fingerprints through a separate trusted channel, especially
before accepting an update with new permissions. Each install or update
requires its own confirmation and starts disabled. A different fingerprint
at the same version or an older offer cannot overwrite the installed copy.

**Withdrawn versions** lists advisories from the open file. Zerus compares
the ID, version and fingerprint with both the installed package and its
rollback copy. The publisher key must match too. Unsigned notices can
match only unsigned installations. **Manage** opens an exact match in
**Local packages**.

An open file supplies temporary warnings. To keep a warning offline, use
**Save warning** on a matching entry in a dated, signed edition. This also
works for a file containing withdrawals alone. The native writer rechecks
the publisher, edition, expiry, exact ID, version, digest and package revision.
A repository offer also requires a fresh check of the reviewed source.
Saving has no effect on activation, the saved key or the update sequence.
Unsigned, undated and key transition previews have no standalone save action.

When you accept an update from a signed, numbered edition that withdraws
your current copy, Zerus saves its warning with the rollback copy. This
also applies to a confirmed key transition. A saved warning follows the
exact copy through rollback, closure, expiry and restart. It is shown
before rollback and before enabling the copy. You can still proceed
unless an independent [safety decision](extension-incidents.md) blocks
that exact copy.
No notice silently enables, disables, restores or removes anything.

The package store retains only the digest and withdrawal edition for
each affected local copy, at most two per package. A later omission or
key change does not rescind a notice. A warning expires with its exact
copy when it leaves both slots or you remove the package. Older clients
cannot open a list containing saved warnings. There is no background feed,
remote kill switch or retroactive discovery for previously closed files.

The [author guide](../crates/extension-contract/README.md#share-an-offline-catalog)
covers building and checking a catalog with up to 16 offers and 32
withdrawals in 256 KiB. The manifests contain data only. Importing one
does not register a publisher, subscribe to a feed or enable automatic updates.

For inclusion in Zerus, follow the [catalog submission process](extension-author.md#propose-a-listing-or-a-new-api).
For a separate publisher-signed channel, see [publishing a reviewed release](../catalog/PUBLISH.md).
The optional
[signed offline index](../catalog/INDEX.md) groups multiple numbered catalogs
with independent publisher keys. Run `hgs guide extension-index` to browse it.
Desktop import still takes a single catalog file. The index is for discovery
and audit. Verify the publisher separately before using a current active target.

### Verify a signed catalog

Obtain the publisher's **public** Ed25519 key from a separate trusted
source. In **Settings → Extensions → More → Import…**, select **Signed catalog**,
paste the 64 lowercase hexadecimal characters, then choose the file or
paste the catalog JSON. The file cannot supply its own verification key.
Zerus checks the signature over the entire catalog, including withdrawals.
Failed verification never falls back to unsigned import.

**Signature verified** relates the file to the selected key. Confirm who
owns that key and whether this edition is current. Opening a file saves
no key. Installing one offer saves the key for that package ID on this
computer. Zerus checks the signed offer again at installation or update
and still asks you to review permissions and enable the package separately.

To update, choose the saved key by package ID in **Signed catalog** or
enter the same key again. A different key, an unsigned file, an edit or
a kit cannot replace a signed installation. A signed offer cannot take
over an unsigned installation either. To keep local edits, copy the
manifest and give it a new ID.

#### Dated editions and planned key changes

The original signed format (schema 1) has no expiry or edition number.
Schema 2 signs the catalog, edition number, validity period and key
information together. The catalog and confirmation dialog show the issue
and expiry times in local time. Each edition is valid for up to 30 days,
from issue until just before expiry, using the computer clock. Check the
clock if Zerus rejects a file. Zerus checks again under the write lock.
Expiry closes the open catalog and clears preview-only notices. Installed packages
remain usable offline.

**Local packages** shows the last accepted edition for each package.
Installing or updating from a dated edition records that number. From
then on, updates require **both** a higher edition number and a higher
package version. An undated file cannot update that package. Opening
another file has no effect on the recorded number. A withdrawal notice
must match the current update key and, where a number is recorded, come
from the same or a later edition. It remains advisory.

For a planned key change, open the transition edition with the saved key.
Zerus requires both keys to sign the same edition. Check the new public
key with the publisher through an independent channel, review permissions
and choose **Update and change key**. Only this package changes. New users
need an ordinary edition signed by the current publisher.

Rollback restores the previous package disabled and retains the latest
update key and edition number. The displayed key identifies who can
authorize the next update, even if an earlier key signed the restored
package. Removing a package forgets its key, edition number and rollback
copy. If a key is lost or compromised, stop updating from that source.
Verify a replacement independently before considering removal and a fresh
installation. A planned handover assumes the old key is still trusted.

The [author guide](../crates/extension-contract/README.md#sign-a-catalog-outside-zerus)
describes the signing input, external signer and verification commands.
Zerus stores the public update key and, for dated editions, the last
accepted number. Closing a signed file discards its preview. A connected
HTTPS repository keeps a separate local cache. The private
store trusts its owning OS account. Its checksum detects accidental
corruption and does not defend against someone who can rewrite that store.
Unbound records keep their original byte representation. **Before
downgrading** to a client without publisher or edition support, remove
packages using unsupported fields with a compatible client. Older clients
reject the entire list if they encounter an unknown field.

#### Inspect catalog sources

Open **Settings → Extensions → More → Sources**. **Browse catalog** goes to the
packages shipped with Zerus. **Import…** opens the file controls.
When a catalog is already open, **Review catalog** returns to that catalog
and clears the search filter. Viewing Sources keeps the open catalog and
its withdrawal notices intact. Importing a file never saves a repository.

On Linux and macOS the **HTTPS repository** and **Local test repository**
cards have separate histories. Opening Sources or choosing **Reload
source settings** or **Reload local details** reads only local files.
The address identifies the configured server. You can inspect the saved
fingerprint and edition even when that server is offline.

**Last successful check** and **Edition expires** describe a past
verification. An older client or a change to the verification history can
leave the time unknown. An expired edition, a clock earlier than the check,
and a changed server identity have separate warnings. The last failed check
in these settings can appear alongside the same saved checkpoint. Opening
the repository and confirming a package change each require live verification.
There is no background polling or public URL entry.

#### Connect an HTTPS repository

Each Linux or macOS profile can opt into one operator-supplied source.
Zerus ships without a configured mirror. The mirror sees your IP address
and requests for metadata and catalogs. Zerus sends no credentials,
package inventory or session data.

1. Get `trust.json` and `mirror.json` from your operator. Save them under
   `~/.config/hgs/extension-source/` on this computer. Use a private
   directory (0700) and regular files (0600) owned by your account. Avoid
   links. Obtain the SHA-256 of the **exact trust.json bytes** directly
   from the operator over a trusted channel independent of the mirror.
2. In **Settings → Extensions → More → Sources → HTTPS repository** choose
   **Reload source settings**. Check the namespace and address. Choose
   **Connect source…**, enter the 64 lowercase hexadecimal characters
   and choose **Check source**. This contacts the mirror.
3. Confirm the namespace, root fingerprint, publisher public key, edition
   and catalog digest with your operator. **Connect source** checks the
   live catalog and its signed metadata again before saving. A review is
   single-use and lasts ten minutes. A newer review in another window
   supersedes it. If the check fails, reload and review again.
4. Choose **Open HTTPS catalog** or **Replace open catalog…**. This fetches
   a fresh copy. Use the same action in Sources to refresh it. Each
   installation, update or saved withdrawal warning requires another
   live check. A change to the verified role chain requires another review
   even if the catalog bytes are identical. Zerus checks the clock and the
   earliest role or edition expiry again at the local write boundary.
   Review permissions and enable installed packages separately.

**Forget HTTPS source…** asks for confirmation before removing the
source's saved history and rollback protection. This leaves both
configuration files and installed packages intact. Verify the source
independently before reconnecting.

#### Supply a source as an operator

Distribute two UTF-8 JSON objects, each at most 66,560 bytes. Omit
private keys and any extra fields. Prepare `trust.json` from an
independently reviewed root, publisher and current catalog.

| Field | Value |
| --- | --- |
| `schema` | `1` |
| `namespace` | The delegated catalog namespace, for example `kiln` |
| `bootstrap` | Hex of the full signed TUF root JSON (up to 32 KiB before encoding) |
| `publisherKey` | Ed25519 public key in 64 lowercase hexadecimal characters |
| `sequence` | Positive edition number of the current signed catalog |
| `digest` | Lowercase SHA-256 hex of the complete signed catalog file |
| `validUntil` | Setup deadline in Unix seconds, in the future and at most 30 days away |

Use 1–40 lowercase ASCII letters, digits or hyphens in the namespace.
Start with a letter and end with a letter or digit. The names `studio`,
`zerus`, `root`, `timestamp`, `snapshot` and `targets` are reserved.

Send users the SHA-256 of `trust.json` through a separate authenticated
channel. Keep the exact edition available through confirmation. A changed catalog
requires a new setup file and fingerprint for new users. For connected
users, keep `trust.json` byte-for-byte unchanged through ordinary updates
and root rotations. The setup deadline applies only when connecting or
replacing a source. Each subsequent check uses the current metadata and
signed edition validity periods.

Supply the TLS endpoint separately in `mirror.json` using this format.

```json
{"schema":1,"host":"mirror.example.org","ip":"192.0.2.10","port":443}
```

Use a lowercase DNS name for certificate verification and a fixed IPv4
or IPv6 address for the connection. For a private CA, add `caDer` with
one hex-encoded DER certificate (up to 32 KiB before encoding). This
replaces the built-in WebPKI roots for this mirror. To move the service,
change only `mirror.json`, reload the settings and reopen the catalog.
Moving a mirror grants no signing authority.

The [native verifier](../crates/extension-repository/src/metadata.rs)
supports a limited profile of
[The Update Framework](https://theupdateframework.github.io/specification/latest/)
with consistent snapshots. For `kiln`, serve the following paths.

* `/metadata/<version>.root.json` for each consecutive root rotation.
  Return 404 for the next unpublished version. Keep every intermediate
  root available. Zerus accepts up to eight rotations from the bootstrap.
* `/metadata/timestamp.json` and versioned `/metadata/<version>.<role>.json`
  for `snapshot`, `targets` and `kiln`. The top-level targets must delegate
  exactly `kiln/catalog.json` to a single terminating `kiln` role without
  a top-level override. Each metadata file is limited to 32 KiB.
* `/targets/kiln/<sha256>.catalog.json` for the exact target length and
  SHA-256 in the delegation. Serve a current, publisher-signed schema 2
  edition of at most 256 KiB. Reusing an edition requires identical bytes.

Serve HTTP/1.1 over TLS with one `Content-Length` on successful responses,
up to 32 headers in 8 KiB and no compression or chunked transfer. The
client skips DNS, proxies, redirects and automatic retries. Each profile
allows one active HTTPS check at a time. A refresh allows 10 seconds per
request, 30 seconds overall, 32 requests, 2 MiB of bodies and 4 MiB of
total wire traffic.

To try this setup in an isolated temporary home, run
`bash crates/extension-contract/repository-lab/run.sh serve-https`.
Follow the [HTTPS rehearsal](../crates/extension-contract/repository-lab/README.md#rehearse-a-managed-https-source)
to exercise enrollment, interruption and recovery with disposable keys.

#### Recover an HTTPS source

* **Offline, interrupted or out of space.** Restore connectivity or free
  space, reload settings and open the catalog again. Zerus writes a
  complete catalog to an inactive slot before advancing its checkpoint.
  Verified metadata can advance even when the target fails. This keeps
  a revocation effective. Cached bytes never authorize installation.
* **Clock or metadata error.** Check the computer clock against a trusted
  time source. A clock earlier than the last successful publication
  blocks refresh. Failed attempts do not advance that clock floor.
  The first check and restored profiles rely on accurate system time.
  Restore missing intermediate roots and publish current metadata.
  Keep the saved history while investigating.
* **Lost or compromised keys, or an exhausted rotation chain.** Stop
  using the old source. Independently authenticate a new trust file and
  fingerprint for the **same namespace and a strictly later edition**.
  Choose **Reload source settings → Review replacement…**, enter the
  fingerprint and choose **Check source**.
  Compare the old and new identities before choosing **Replace source**.
  This starts a new repository history. Installed packages retain their
  original update keys. For a planned publisher change use a separately
  reviewed [signed transition file](#dated-editions-and-planned-key-changes).
  Repository targets never perform a publisher handover.
* **Lost or inconsistent profile.** Follow the
  [backup procedure](#preserve-local-verification-history). After total
  loss, obtain a current checkpoint and fingerprint independently before
  enrolling again. An old setup file cannot establish the latest edition.

#### Try the local test repository

Linux and macOS developers can start a disposable mirror in a separate
terminal from the Zerus checkout with Rust, Python 3.11 or later and `uv`.

```sh
bash crates/extension-contract/repository-lab/run.sh serve
```

1. Wait for `ready`. In **Settings → Extensions → More → Sources**, choose
   **Set up test repository… → Open repository**. The same panel is available
   under **More → Import… → Examples and developer tools → Test repository…**.
   Look for `orbit.active` version
   `0.1.40`. Opening the catalog makes no package changes.
2. Review the requested Overview counter permission before installing.
   The native client fetches the catalog again before committing a confirmed
   repository installation or update. The bytes and key must still match.
   Installation and updates start disabled.
3. Enter `update` in the terminal and choose **Refresh repository**.
   Review the new version. To simulate a withdrawal during review, enter
   `revoke` before confirming. The change fails and the installed copy
   stays in place. Enter `restore`, reopen the source and review it again.
4. Type `quit` to stop the mirror. Each run uses a new publisher key.
   Test installations persist on this computer. Remove the test package
   explicitly after checking it, or use a disposable profile for the trial.
   A subsequent server cannot update the previous publisher's package.

The local test repository uses a native worker and only contacts
`127.0.0.1` on the port in the private test descriptor. The renderer
cannot choose a URL. An unsuccessful refresh clears offers.
Revocation affects new checks against this source. It does not disable
installed copies or change the independent signed-file import workflow.

The [rehearsal guide](../crates/extension-contract/repository-lab/README.md)
covers the local trust boundary and running the Python and Rust clients
against the same failures.

#### Remember a test source across restarts

To rehearse a persistent source, start this server instead of `serve`.

```sh
bash crates/extension-contract/repository-lab/run.sh serve-saved
```

This fixture can serve the same signed releases across restarts for
12 hours. It keeps public data only. The desktop can remember **one**
test source per profile. Its verification history lasts until explicitly
forgotten, even if the server is offline or the fixture expires.

1. Choose **More → Sources → Set up test repository… → Open repository → Remember source…**.
   Compare the **entire** fingerprint with `source` printed by the server.
   Only confirm a match. Zerus rechecks the exact catalog before saving
   its verified history. This does not install a package.
2. Open the saved repository. Enter `update` in the server terminal and
   refresh to reach edition 41. Enter `quit`. The test repository panel
   still shows the fingerprint and last accepted edition offline.
3. Restart the same command. The local port may change. The fingerprint
   binds the original trust root and the publisher key. A different root
   or publisher stops the connection before the first HTTP request.
   An authorized intermediate root rotation keeps the original identity.
4. Type `replay`, then refresh. Zerus should refuse the older metadata
   and retain edition 41. Type `restore` and open the repository again.
   A failed download can advance verified metadata without advancing
   the accepted publisher edition.

To disconnect, close the catalog, then choose **More → Sources → Manage source… →
Forget source…**. Check the fingerprint and last edition before confirming.
This clears the saved binding and verification history, including rollback
protection across server restarts. The current server can still have
temporary verification history until it stops. Installed packages keep
their own publisher, permissions, edition and rollback data. Forgetting
a source does not authorize an update signed by another publisher.

#### Replace lost test keys

If you still control the old keys, use the normal root rotation or
publisher handover. For an exercise with lost keys, stop the original
fixture and start the independent replacement.

```sh
bash crates/extension-contract/repository-lab/run.sh serve-recovery
```

1. Choose **More → Sources → Manage source… → Open repository**. A changed identity
   stops the request before any download. Choose **Recover source…**.
2. Enter all 64 lowercase hexadecimal characters of the replacement
   fingerprint. For the test, use `source` from the terminal you control.
   Real recovery requires independent authentication of that fingerprint.
   The server and the old signing keys cannot supply that assurance.
3. Choose **Check replacement**. Verify the new source, publisher and
   edition 42. Only a later edition can replace the saved source.
   **Replace saved source** checks the live catalog again before committing
   the replacement. Cancel to leave the existing enrollment in place.

This is a new trust decision. The old repository history ends here.
Recovery changes repository trust only. Installed packages stay bound
to the previous publisher. A different publisher cannot update them.
Neither recovery nor forgetting changes an installed package or its
rollback record. Both decisions expire if another client changes the
saved checkpoint, even if a revocation leaves the edition unchanged.

#### Preserve local verification history

With Zerus closed, preserve each complete set in the client data directory.

* HTTPS history uses `extension-repository-v1-https/state.json`,
  `.extension-repository-v1-https.writer.lock` and
  `.extension-repository-v1-https.head`. Preserve the two configuration
  files separately. The optional `catalog-a.json` and `catalog-b.json`
  slots hold copies of signed catalogs.
* Local test history uses `extension-repository-v1/state.json`,
  `.extension-repository-v1.writer.lock` and `.extension-repository-v1.head`.
* Installed packages use `extension-packages-v1.json`,
  `extension-packages-v1.lock` and `extension-packages-v1.checkpoint`.

The optional `last-check.json` in each source directory holds display data
only. It must match the enrollment, full checkpoint revision, edition and
catalog digest. A missing or unreadable receipt leaves the time unknown.
It cannot grant access, restore history or override a failed check.

The first use upgrades intact legacy records. A writer prepares the
previous and next digests before replacing a document. On restart only
a matching endpoint can be accepted. A missing or inconsistent part may
block access. Preserve the evidence and restore the complete set from
a trusted current backup. Do not mix generations or run older clients
against an upgraded profile. Loss or replacement of **all** local evidence
together cannot be detected from the profile alone. The replacement
dialog requires readable current history and cannot bypass that check.

An older desktop could leave an empty package lock after a rejected
first installation. That lock alone is indistinguishable from missing
package data. Zerus blocks further changes in this case. If there is no
trusted backup, keep the old files for investigation. Only if you have
independently established that this profile **never installed a package**,
quit Zerus and move the lone empty lock outside the data directory before
starting again. Never use this procedure to switch publishers.

#### Requirements for a future repository

A valid offline file may be older than the newest published edition.
Initial installation, explicit removal, clock changes and unseen editions
limit what local history can establish. The offline checks do not provide
repository-wide freshness or emergency revocation.

The [operator workflow](#connect-an-https-repository) covers one delegated
namespace per profile. Before offering a public service, qualify long-lived
source state under power loss, transport failures, clock changes, conflicting
publisher claims and emergency recovery on both supported platforms.
Complete a fleet latency trial and independent author review. A failed
refresh must leave installed copies usable without relaxing their key checks.

### Provider adapters

Expand a provider to see its registered capabilities. **Open accounts**
opens the Accounts page filtered to that provider across computers.
Grok Build shares the Cursor account group. Claude links to its backend
preferences. Preview providers link to the existing agent controls,
including their confirmation rules. Browsing adapters performs no agent
probes or account reads. Check Accounts for actual installation and sign-in
on each computer. The native adapters stay available to existing sessions.

**Show in New session** controls which agents appear in the ordinary
account picker on this device. All start visible. Grok Build and Cursor
have separate switches even though they share a provider. If the preferred
account is hidden, select an account explicitly or choose **Show hidden
agents** to restore the full list for this dialog. The dialog keeps the
same preferences across refreshes and computer changes. Explicit launch
targets, task assignments and retries keep their original choices. The
setting leaves account priorities, existing sessions and the CLI unchanged.
If preferences cannot be read, every eligible agent stays visible.

Optional built-in switches default to on. The desktop
waits for its initial settings read before activating the features. If the
read fails, the switches stay unavailable. Session controls remain available.
Changing a switch affects this client immediately.

| Switch | When turned off | What continues |
| --- | --- | --- |
| Telegram | Pauses both directions, closes pending pairing and hides Telegram settings. External Chat disappears when no messenger is enabled. | The saved bot and session links stay on this device. Pending messages can be delivered after reactivation. |
| Token usage | Removes the Tokens tab and Accounts shortcut. An open report releases its worker. | Collection, retention, saved labels and other enabled reports |
| Activity | Removes the daily work tab | Activity journaling, the session timeline and other reports |
| Reliability | Removes the daily failure and recovery tab | Recovery policy, failure history and other reports |
| Voice | Removes the speech statistics tab | Recording, transcription and other reports |
| Media previews in replies | Stops deriving previews from links in agent replies and removes those preview strips. | Message text, ordinary links, attachments, tool results and previously started native reads under the existing media policy |
| Media previews in tool results | Stops scanning loaded tool groups for image paths | Tool output, ordinary links and reply previews |
| Model servers | Hides the page, its rail entry and settings. Releases status polling after the last viewer leaves. | Services, saved configurations and pending commands |
| Machines in Overview | Removes the cards, details and fast metrics subscription | Ordinary session updates, the Machines page and reconnect for unavailable computers |
| Account limits in Overview | Removes the limits panel, dialog and shortcut. Releases the Overview account reader. | Accounts, session rows and other independent account readers |
| Processes tab | Hides the tab, links and running commands menu. Releases the process reader. | The separate Processes preference, background commands and accepted Stop requests |
| Claude loops in the side panel | Removes the scheduled jobs card from Plan & agents and cancels its display timer | Scheduled jobs and Terminal |
| Session goal | Removes the goal card and its shortcut in Activity | The agent's objective and progress |
| Agent task plan | Removes the agent's reported steps from Plan & agents | The Tasks board, task assignments and agent work |
| Request usage and context | Removes the usage and context breakdown from Details | Collection, history and notices about deferred external results |
| Voice and video recording buttons | Hides idle recording shortcuts and stops probing video support | Active recording controls, review, recovery, confirmation and delivery |
| Task links in Activity | Removes the current assignments strip and links on dispatch messages | Message text, task board, assignment and attempt state |
| Image previews in Task View | Removes thumbnails and queued preview requests | Attachment names, explicit Open actions and draft attachments |
| Observed timing in Teams | Closes the phase observations and estimates panel and releases its page | Teams preview policy, phase draft, approval and rework controls |

These settings do not install or remove providers, restart sessions or
change the policy on a connected computer. Use the existing storage
settings to change collection. A disabled feature retains its saved data.

### Arrange agents and cards

Open **Settings → Extensions → More → Customize order**. Drag a row, use the arrows,
or focus a row and press Alt+Up or Alt+Down. Changes are saved on this device.
**Reset order** applies to the selected list and preserves all visibility
switches.

- **New session** starts with each computer's original account order. Moving
  an agent groups accounts by agent for future dialogs. The order within
  each agent and the selected account come from the original list. Unfamiliar
  providers follow the known ones, with Run shell last. Opening one dialog
  captures its order and visibility together. Revealing hidden agents keeps
  that order. Explicit targets, task launches and retries use the original list.
- **Plan & agents** starts with **Main agent** and **Zerus queue** by default.
  The queue stays directly below Main agent in custom layouts, even when
  the queue is empty or Main agent is collapsed. The main agent and
  subagents remain available. Claude loops, the goal and the agent's task
  plan can be switched off individually. The host supplies goal and plan
  projections on demand. Reordering preserves the mounted cards and their
  disclosure state.

The [layout registry](../client/src/extensions/layouts.ts) accepts one copy
of each known ID in a bounded versioned list. Invalid and incompatible
layouts fall back to the original order. Packages cannot add IDs or change
visibility through these preferences.

### Device options

Use the options under **Settings → Extensions** to choose 1, 2 or 3 machine
cards per page and 4, 8 or 12 accounts per preview page. The defaults are
3 and 12. The full account directory keeps its own page size. On a resize,
the new page includes the previous first card. Turning off an extension
preserves its options. The **Token usage shortcut in Accounts** option hides
only the shortcut. Turning off the entire Token usage report also removes
the shortcut.

The [option registry](../client/src/extensions/options.ts) binds each
control to an owner, a device key and a small set of possible values.
A manifest cannot select a settings key or carry these preferences to
another computer. The [account action](../client/src/extensions/accountActions.ts)
receives a profile navigation target. A change of profile, a revoked option
or an unmounted button invalidates the previous callback.

### Save and share an extension profile

Open **Settings → Extensions → More → Profiles…**. Enter a name and choose
**Save current** to keep a copy of the active preferences. Save your usual
setup before trying another profile so you can switch back. The saved
copy stays unchanged when you edit the live settings. Choose another
name to save a variation.

- Use **Review…** to see the differences from the current setup, then
  **Apply** to change the settings on this device. Removing a saved profile
  leaves the live settings in place.
- Use **Copy JSON** or **Export JSON…** on a saved profile. The desktop
  opens a native Save dialog for a single profile. Choose the destination
  yourself and check the profile name before sharing it.
- Use **Import JSON…** in **Profiles…** to paste JSON or choose a UTF-8
  file. Try the [Focus profile](../client/src/extensions/examples/profiles/focus.json).
  **Review changes** shows the proposed settings. **Save profile** keeps
  a local copy without changing the current setup. **Apply** uses the
  reviewed settings without saving a copy. A duplicate name requires a
  new name before saving.

The profile carries the interface feature switches, agent visibility in
New session, extension options including local package notices, and the
layouts of New session, Plan & agents and Overview. A native account order
remains native on the destination. A custom order groups the destination's
own accounts by agent. Package positions refer to fixed host slots.
Profiles exclude messenger switches, accounts, credentials, access grants, session data,
Activity snapshots, package manifests and package activation.

#### Share package requirements

Open **Include package requirements** before saving. Choose the enabled
local packages that matter for this setup. The selection starts empty.
Each selected package adds its ID, exact version, SHA-256 fingerprint
and ordered list of requested permissions. Share the package files
separately. A matching fingerprint ties a file to the reviewed profile.
It does not establish who published either file.

Try importing [Studio](../client/src/extensions/examples/profiles/studio.json).
It uses [Activity groups](../client/src/extensions/examples/activity-groups.json)
and the [side panel](../client/src/extensions/examples/inspector.json).

1. **Review changes** compares each requirement with local packages.
   Expand a row's details to inspect permissions and fingerprints.
   Only an enabled, exact match counts as ready.
2. For a missing or older package, choose **Check package file…** and
   supply its JSON. Zerus checks the native preview against all four
   fields before offering **Install** or **Update**. Both start disabled.
   A newer or conflicting copy stays in place. **Review rollback…**
   appears only when the previous copy matches exactly.
3. Use **Review and enable…** and confirm **Enable** for each package
   you want to activate. The review updates as local packages change.
   Package changes persist even if you leave the profile review.
4. **Apply settings only** works even with missing packages. Saving,
   importing or applying a profile never installs, enables or rolls back
   a package, downloads files or grants permissions.

The [profile formats](../client/src/extensions/profiles.ts) require the
full supported preference inventory. Profiles without requirements stay
on v1 (8 KiB). Version 2 adds 1–16 distinct package references (16 KiB
total). The client rejects unknown or duplicate keys, incorrect option
types, incomplete orders and invalid names. Names allow up to 64 Unicode
code points. The manager enforces a shared limit of 12 saved profiles.
Each format has a separate 128 KiB library so older clients can still
use v1 profiles and do not display v2 profiles. An unreadable library
blocks new saves and leaves the other library readable. When adding a
control or card, preserve the published examples and test old libraries.

Apply compares the reviewed settings with the current values under the
native store lock. A mismatch cancels the entire change. Review again
after another window makes an edit. A successful change publishes one
settings revision and uses the ordinary asynchronous settings writer.
Other preferences can change independently.

#### Take a profile and its packages to another computer

Use an extension kit to transfer a profile and unsigned packages in one
offline JSON file. A v1 kit cannot carry a publisher signature. For a
profile requiring a signed package, use **Export JSON…** and share the
signed catalog separately. Profiles reference exact package contents.
They never transfer a publisher key or authorize installation.
Try the [Studio kit](../client/src/extensions/examples/profiles/studio-kit.json)
with the Activity groups and side panel packages.

1. In **Settings → Extensions → More → Profiles…**, save a profile with
   **Include package requirements**. Choose **Export kit…** on its row.
   Review the name, package IDs, versions and permissions. Custom rules
   are included in the exported packages. Each current package must match its requirement exactly.
   Disabled packages qualify. Previous versions and activation state stay
   on this device. Choose **Save kit file…**. The desktop rechecks the
   saved profile and package revision after you select a destination.
2. On the other computer, use **Import JSON…** in **Profiles…**. Choose
   the file or paste its contents and select **Review changes**. Zerus
   validates every package before offering any installation. Check the
   source yourself. Someone who changes both a package and its reference
   can produce a matching pair.
3. Use **Review installation…** or **Review update…** to see a package's
   contributions. Confirm **Install** or **Update** and then review
   activation separately. An exact installed copy can be enabled directly
   from its own review. A newer installation is never overwritten by the
   kit. A local rollback still requires its own confirmation.
4. Choose **Save profile** to keep the preferences and requirements.
   Package files are only available during this review. Keep the original
   kit if you plan to install them later. **Apply settings only** works
   independently of the package choices. Closing the review keeps any
   installations and activations already confirmed.

A [kit](../client/src/extensions/extensionKits.ts) uses schema 1 with
`kind` set to `zerus.extension-kit`, a single v2 `profile` object and
a `packages` array of 1–16 manifest objects in profile order. The whole
UTF-8 file is limited to 1 MiB, the embedded profile to 16 KiB and each
manifest to 64 KiB. Duplicate fields, unknown fields, missing or extra
packages and mismatched references reject the entire import. The native
validator checks the original manifest text during review and again on
each confirmed change. The kit contains no executable code, credentials,
paths to resolve or remote sources. Older versions can still receive the
profile and package files separately if they support each format.

## Customize Overview

Use **Customize Overview** in the header to change the order, width and
visibility of Machines, Sessions, Account limits and Extension metrics.
Changes are saved on this computer. The default layout adapts to the
window. In a custom layout, wide blocks occupy a row. Adjacent compact
blocks share a row when space permits. A narrow window stacks them.

Machines and Account limits use the same switches as Settings. Hiding
Sessions releases the sorted lists but keeps the totals in the header.
Hiding Extension metrics releases this screen's package reader. The
block only appears when an enabled package contributes a metric.
**Reset layout** restores the responsive layout and shows Sessions and
Extension metrics. It leaves extension switches and package activation
unchanged. Exporting a package does not include layout preferences.

## Local packages

Open **Settings → Extensions → More → Package tools → Import JSON…**.
Choose a UTF-8 file or expand **Paste or edit JSON**. To try a sample,
**Package examples → Load example** fills in the editable
[fleet review package](../client/src/extensions/examples/fleet-review.json).
Select **Review package** to see its ID, version, contributions, permissions
and SHA-256 fingerprint. **Install** saves it on this device. Choose **Enable** and
open **Overview** to see the counters. Disable hides them immediately.
None of these operations starts a session or changes data collection.

**Background view example** loads a [mixed package](../client/src/extensions/examples/background.json).
It adds an attention counter to Overview and a **Background** filter
below the standard Sessions controls. This view lists sessions reporting
Background on computers with current data. Running a native turn or
waiting for a decision takes precedence under the usual status rules.
The host applies the existing machine, project, account, folder and search
filters. Multiple packages requesting the view share one control.
Removing the last contribution clears the view, preserving the open
conversation and the narrower scopes. The view selection lasts for the
mounted list. Restart and the native catalog priority hint use All.

**Side panel example** loads [studio.inspector](../client/src/extensions/examples/inspector.json).
Review and install it, then choose **Enable**. Open a live conversation with
a reported task plan or subagents and select **Plan & agents**. The two
cards appear independently when the current parent session has matching
data.

- **Plan progress** counts completed, in-progress and pending steps from
  up to 100 loaded plan items. Other statuses are marked unknown. A clipped
  list is marked partial. You can hide the detailed task plan separately.
- **Subagent activity** shows the working, attention and total counts for
  a current, complete roster. Missing or conflicting counts, grouped rows
  and stale data suppress the card.

**Activity example** loads [studio.activity](../client/src/extensions/examples/activity.json).
Install and enable it, then open **Plan & agents** for a connected session
with Activity. **Activity breakdown** follows the loaded window. New
events, revisions and replacement windows update the counts automatically.
The host examines at most the last 256 loaded positions and labels the
limit when it clips the window. It skips inherited events, missing event
types and conflicting source identities without fetching earlier entries.
The live breakdown disappears when no eligible events remain. Losing
verification of the selected parent session hides all live values.

| Counter | Activity event types |
|---|---|
| Prompts | `UserPromptSubmit` |
| Replies | `AgentMessage` and `Stop` events displayed as assistant messages in Activity |
| Tool events | `PreToolUse`, `PostToolUse`, `PostToolUseFailure` |
| Other events | All other eligible types, including turn and permission events |

These are counts of events in a moving window. A single tool call can
produce both a start and a finish.

On a verified local session, both Activity cards keep their history controls
when the latest window is empty or contains only inherited entries.
**Save snapshot** needs eligible events. A remote session with live counts
directs you to the owning computer for retained history.

When multiple packages supply the same report type, use the source picker.
The open panel remembers the selected package ID across reorderings. While
it is disabled the picker falls back to another available source. Reopening
the panel may require choosing it again. A change to the source, package
revision, digest or run closes the old controls. Check the report again
before resuming. No history is read just to populate the picker.

On a local desktop session, open **Retained Activity** in either Activity
card and choose **Count history**. Zerus uses the named package's rules
to count stored events, including verified conversations kept across
Clear. Each click reads up to 1,024 entries. **Continue counting** reads
the next part of the same window. New events wait for a fresh report.
The card shows the number of rows read, inherited entries excluded and
any malformed or oversized rows skipped. Reaching the end of retained
history cannot recover events deleted before the first read.

**Reset counts** clears this temporary report. The live window and saved
snapshot stay independent. Changing the selected run, changing the package
list or unmounting the card drops the temporary report.

**Save snapshot** keeps one comparison on this device. The saved row stays
visible below the current counts even when you select another session.
It contains the four counts, capture time, window limit flag and format
version. No name or session identifier is stored. **Replace snapshot…**
asks for confirmation. To review or delete it after disabling or removing
the package, go to **Settings → Extensions → More → Package tools → Saved Activity
snapshot**. Changing the saved comparison never changes the underlying
Activity history.

**Groups example** loads [studio.groups](../client/src/extensions/examples/activity-groups.json).
It counts messages, tool events and failures in the same loaded Activity
window. Open **Review package → Edit groups…** to customize it.

1. Pick a group or add one. Give it a unique ID such as `approvals`.
2. Select event kinds such as `PermissionRequest` and `PermissionResult`.
   Selecting a kind already assigned elsewhere moves it into the current
   group. Select it again to leave it out. Each group needs at least one kind.
3. Choose **Bars** or **Counts**, then **Use JSON**. The editor returns an
   editable draft. Review it again, install it and enable the package.
4. Open **Plan & agents → Activity groups**. The card reports how many
   eligible events matched. Each bar uses the entire eligible window as
   its scale. Expand **Grouping rules** to inspect the assignments.
   When several packages supply rules, select the source in the card.
   Groups with the same name in different packages remain independent.

For a fixed comparison, choose **Tool failure rate** in the group editor
or import the [tool outcomes example](../crates/extension-contract/examples/tool-outcomes.json).
If your draft already has one group for each outcome and nothing else,
Zerus keeps the two IDs and their order. Otherwise the editor warns before
replacing the groups in the draft. Switch back to **Bars** or **Counts**
before applying to keep your original groups.

The live card shows the successful and failed outcome counts alongside
the percentage of failures among those outcomes. Seven successes and
two failures give 22.2%, regardless of how many starts or other events
appear in the window. The card reports **No data** when there are
no outcomes, including in an empty verified window. The same 256-position
limit and coverage warning apply. Retained counts and saved jobs also show this
rate for the counted outcomes. There is no automatic history read.

For an installed unsigned package, use **Edit groups…** on its row. Zerus suggests
the next patch version when possible and keeps the package ID. Changing
the draft has no effect on the installed version. An update requires
another review and starts disabled. The previous version is available
for rollback. To create a separate package, start from **Import JSON…**.
The fixed comparison snapshot excludes custom groups.

**More → Customize order → Plan & agents** lists each requested card once.
Multiple packages share the same position, disclosure state and source
label. The last source leaving removes the card and stops its projection.
Re-enabling a package restores its position. Complete five-, seven- and eight-card
layouts keep their existing order and append the new cards. No package ID
or activation flag is stored in the layout.

Use **Copy JSON** on a package to get its manifest without local state.
Edit the ID to create a separate package, or increase the version to
update the same package through Import. Review the replacement and its
requested permissions. Only the immediately preceding version is retained.
**Roll back** shows the target version before confirmation and consumes
that saved copy. Install, update and rollback always start disabled.
**Remove** asks for confirmation and discards both versions.

### Save a history report

Open **Saved history report** on either local Activity card and choose
**Check saved report**. Opening the card alone does no journal work.

1. Choose **Start report** for an empty slot. The CLI works in the
   background for up to 32 pages (4,096 entries) or a cooperative five
   seconds. Counts and progress are saved after each verified page.
2. Choose **Pause report** while a batch is running. The worker keeps
   its last saved position and drops any uncommitted page. With short
   histories the batch can finish before the pause control appears.
3. Use **Refresh report** to check progress. After reopening the app,
   select the same local session, run and package, then check the saved
   report again. **Resume report** starts another bounded batch after a
   pause, interruption or budget stop. Zerus never resumes it automatically.
4. Choose **New report…** and review the replacement before starting
   over. A changed history or a retention gap can require a new report.

The desktop uses `activity-package-jobs-v2` for 16 bounded local report
slots. Each saved job is bound to the exact session, run, conversation
and package fingerprint. Both cards can use that package's report.
A matching older pinned report can resume in place. The general CLI
summary and earlier manual snapshots have separate storage.
Closing a panel stops UI progress. Revoking the grant cancels an active
reader. Already committed pages can survive cancellation. On a remote
selection use the owning computer, even if the current window is empty.
See [Activity extensions](activity-extensions.md) and
[desktop report controls](analytics.md#desktop-report-controls).

### Notices and diagnostics

**Local package notices** controls in-window notices for confirmed changes
you make in this window. A later notice replaces an earlier one. After
activation, the notice can open Sessions, Overview or Plan & agents for
the supplied views. It rechecks the current revision, enabled digest and visibility
before navigating. A package cannot supply an action or send notifications.
Turning off notices leaves validation errors and review prompts visible.

Choose **More → Package tools → Package diagnostics** in the desktop app.
The window shows the shared listener, its consumers, pending reads, list
read count, last read duration and read or subscription failures. Settings
itself is a consumer. The last consumer leaving releases the subscription.
The counters cover the current window's lifetime, including reads still
finishing after the screen closes. They measure package list reads, excluding
session data, previews, writes and remote activity. Only aggregate values
are kept in memory. Expanding the panel sends no commands and starts no
polling. The panel counts distinct side panel cards and flags hidden metrics and
shared Background filters.

### Check a package locally

Run `hgs extension validate FILE` before sharing a JSON file. For development
without an installed CLI, use the [offline package checker](../crates/extension-contract/README.md).
It uses the same Rust contract and normalized
fingerprint as the desktop preview. Check the permissions against the
features you intended. The optional expected digest checks content identity
only. A matching digest does not authenticate a publisher.

### Package format

The [shared Rust validator](../crates/extension-contract/src/lib.rs)
accepts one JSON object of at most 64 KiB, with the fields in the
example and an optional `requires.minimum` array. Both `schema` and `requires.extensions` are 1. Package IDs have
at least two dot-separated labels and at most 96 ASCII bytes. Each label
has 1–40 lowercase ASCII letters, digits or hyphens, starts with a letter
and ends in a letter or digit. Contribution IDs are unique single labels.
Versions contain three dot-separated unsigned 32-bit decimal integers
without leading zeros. Updates compare these numerically.

Declare one to four contributions, each with a distinct query. The only
scope is `selection`. The `overview.metric/1` slot uses the current
window's Overview across all computers, including local marks.
The `sessions.view/1` slot selects a host-defined filter in the current
window. The `session.inspector/1` slot selects host-rendered counters
for the selected session in that window. A [session widget](#session-widgets)
chooses rows, event sets and views for a card and a tab. The `teams.phase/1` slot shows
[phase progress](extension-author.md#add-a-teams-phase-card) for a single
published phase in **Teams → Layers**. The package receives no rows,
paths, task titles, subagent names or computer identities.

| Query | Required permission | Contribution |
| --- | --- | --- |
| `overview.attention/1` | `overview.attention.read/1` | Needs attention |
| `overview.active/1` | `overview.active.read/1` | Active |
| `overview.all/1` | `overview.all.read/1` | All sessions |
| `overview.offline/1` | `overview.offline.read/1` | Sessions without current data |
| `sessions.background/1` | `sessions.view.render/1` | Background view in Sessions |
| `teams.progress/1` | `teams.progress.render/1` | Accepted, remaining and cancelled tasks and checks in the selected team phase |
| `session.progress/1` | `session.progress.render/1` | Plan progress in the side panel |
| `session.subagents/1` | `session.subagents.render/1` | Subagent activity in the side panel |
| `activity.breakdown/1` | `activity.breakdown.render/1` | Activity breakdown in the side panel |
| `activity.groups/1` | `activity.groups.render/1` | Author-defined groups of Activity event kinds |
| `activity.counts/1` | `activity.counts.render/1` | Counts and ratios in a `session.widget/1` contribution |

Prefer inferred requirements. When relying on an additional guarantee of
a particular slot, an author can raise its floor with
`"minimum":[{"slot":"session.inspector/1","minor":2}]` inside `requires`.
Only used slots may appear, once each in first-use order, with integer
minors from 1 through 65535. Omit unused entries and omit an empty array.
The highest of the declared and inferred minima wins independently for
each slot. Omitting the field preserves the original digest. Adding it
changes the digest and requires a new package version for an update.
See the [checker commands](../crates/extension-contract/README.md#inspect-slot-compatibility).

Only `activity.groups/1` takes a required `rules` object. For `display`
set to `bars` or `counts`, provide 1–4 ordered `groups`, each with a unique
`id` following contribution ID rules and 1–8 `kinds` from the
[supported event types](../client/src/extensions/activity-kinds.json).
A kind may appear once per contribution. Unknown types in the manifest
are rejected. Unmatched events still count toward the window total.
Zerus classifies a `Stop` carrying an assistant reply as `AgentMessage`
before grouping. For `display` set to `percentage`, declare exactly two
groups, one containing only `PostToolUse` and the other containing only
`PostToolUseFailure`. Zerus identifies failures by event kind and supplies
the labels. See the [authoring guide](../crates/extension-contract/README.md#group-activity-by-event-kind).

List each distinct slot once in first occurrence order, then all the queries
in contribution order in `requires.features`. List the corresponding
permissions once each in first occurrence order in `permissions`.
To customize the example, replace `overview.offline/1` in both features
and contributions with `overview.active/1`, then replace the second
permission with `overview.active.read/1`. No client rebuild is needed.
Unknown features, repeated keys, extra fields and missing or surplus
permissions reject the entire package.

[Overview](../client/src/ui/screens/OverviewMetrics.tsx) renders a total
once, in first occurrence order, with attribution to all requesting
packages. Zerus supplies the labels, freshness indicator and values.
Missing streams, incomplete service baselines or offline rows mark the
display partial. With an older service, coverage is limited to known
sources. The cards reuse Overview totals without a new session scan,
subscription to a machine, timer or history read.

The [inspector host](../client/src/ui/sessions/Inspector.tsx) validates
the selection and current Activity identity. Its [display components](../client/src/ui/sessions/SessionPackageCards.tsx)
receive only counts, a partial flag where applicable and validated package
IDs. They reuse the existing Activity and catalog views. Enabling a card
adds no session read, worker, machine subscription or timer.

The [Activity processor](../client/src/extensions/activityBreakdown.ts)
receives a length and a host accessor for eligible event types. It builds
one histogram of supported kinds per relevant window change, shared by
the breakdown and all grouped views. Unknown tags never become keys.
Changing the displayed grouping reuses this histogram. The [comparison
store](../client/src/extensions/activitySnapshot.ts) accepts a single
bounded device preference of at most 256 bytes. Saving, replacing and
deleting are explicit host controls. A manifest grants no access to the
snapshot or its storage.

A client that understands these fields but lacks a required minor pauses
that package locally. It keeps the saved activation choice, publisher key,
edition and rollback copy intact. **Disable** clears the saved choice.
A compatible update or rollback still starts disabled. A rollback to a
copy with an unmet minimum is blocked. Profiles keep pinning exact bytes.
A kit must pass all checks before review.

**Before downgrading** to a client without these slots (including `session.widget/1`), `requires.minimum`
or the `percentage` display mode, remove any package using declarations
the older client cannot parse, including in its rollback version. Older hosts validate
the entire local package list, including disabled packages and previous
versions. If an older host cannot open that list, use a compatible version
to remove unsupported packages.

### Session widgets

Open **Settings → Extensions → Package examples**. Review the
[Tool outcomes](../client/src/extensions/examples/tool-outcomes-widget.json)
or [Message mix](../client/src/extensions/examples/message-mix-widget.json)
manifest, install it, then enable it. Open a current parent session.
The first row appears under **Plan & agents**. **Widgets** shows every
row. Use a button or the **Widget commands** menu beside the tabs to
switch views. The package ID identifies the source even if titles repeat.
The choice is local to the current session view. It never writes to the
session or to an extension's store.

The author selects counts and denominators from the documented Activity
kinds. A percentage uses the sum of the selected counters divided by
the sum of the denominator counters. Display up to one decimal place.
A zero denominator gives **No data**. While waiting for a verified current
observation, the UI shows a dash. All widgets and existing Activity cards
share one scan of at most the last 256 loaded positions. The host filters
out inherited entries and mismatched runs or conversations. It never
fetches additional history to fill a row. A final assistant reply on a
Stop event counts as an agent message, exactly as in Activity.

The widget grant covers local display only. A package that also declares
a retained Activity projection must obtain that projection's separate
permission. A retained request binds the complete manifest digest. The
request envelope allows up to 136 KiB for the escaped manifest, selection
and cursor. The desktop still limits the reply to 4 KiB. No widget data
or new series appear in the report. See the [author guide](extension-author.md#design-a-session-widget)
for the descriptor, preview and constraints.

### Trust and storage

Local packages are declarative. They receive no message text, raw
Activity events, provider access, filesystem paths, network or commands.
The SHA-256 digest identifies the canonical manifest, serialized as compact
JSON in the native field order shown in the example. It does not authenticate
the publisher. The included catalog is a snapshot of reviewed data. Zerus
never enrolls a public network source or updates packages automatically.

The [desktop store](../client/src-tauri/src/settings/extension_packages/storage.rs)
holds up to 16 packages in `extension-packages-v1.json` in the client data
directory. The store reserves 64 KiB for metadata and up to 64 KiB per
current and rollback manifest, at most 33 × 64 KiB before the separate
incident policy reservation. All slots share the same size rules.
Single input manifests still have a 64 KiB limit.
Replay has a different file. Native work runs off the UI thread.
Changes acquire a writer lock and recheck the store revision, package ID,
installed digest and any reviewed replacement before atomic publication.
An unreadable or corrupt store leaves packages inactive and cannot be
overwritten by importing another file. Built-in preferences remain separate.
The [client](../client/src/extensions/packages.ts) subscribes only while
Sessions, Overview or Extensions is mounted. An event triggers a fresh native read.
An event payload cannot authorize a package. A lost write reply prompts
a fresh read without replaying the action.

## Built-in client contracts

The [registry](../client/src/extensions/registry.ts) contains stable
extension IDs, presentation slots and translated metadata. Settings and its
search index enumerate that metadata without loading the report. The native
settings key table and the checked browser defaults specify each switch as
`extensions/<id>`. The existing settings store owns persistence, revision
ordering, notifications and rollback on a rejected write.

### Adding a built-in

1. Pick a slot that already supplies the required data. For a new slot,
   describe its input, allowed result and cleanup in the host module.
   Keep identity checks, native commands and their receipts with the host.
2. Register one stable ID, slot, label and hint. Add matching device
   defaults in the [native table](../client/core/src/settings.rs) and
   [browser table](../client/src/store/settings-defaults.json). A new slot
   also needs a [settings group](../client/src/ui/screens/settings/Extensions.tsx).
3. Use `ExtensionFor<...>` to bind the implementation to its slot. Resolve
   preferences before creating a worker, acquiring a subscription or
   requesting a file. Dispose only the resources the contribution acquired.
4. Test disabled startup, replacement during an outstanding read, reactivation
   and failure. For operations that outlive a view, exercise the decision or
   receipt through the real host component while the extension is disabled.

These are compile-time boundaries between trusted modules. A package from
another publisher would need its own permission and isolation model.

### Messenger integrations

The [messenger registry](../client/src/extensions/messaging/index.ts)
contributes a settings page and External Chat prompts for each enabled
`messaging.adapter`. The dialog lists configured accounts and keeps an
existing pairing or binding on its original adapter. Only opening a page
or dialog requests account status. Linked sessions exchange messages in
the background independently of these views.

Each adapter supplies its session badge glyph. The list shares one local
snapshot of confirmed links per enabled adapter across normal cards,
compact rows and strip tiles. Pairing and disconnect actions refresh the
snapshot. Rendering a row never queries the bot.

Activity looks up a saved adapter ID in the full registry and uses its
badge and localized settings label even when the adapter is disabled.
Only the native External Chat send path supplies the ID. The destination
binds it to the guarded request and delivery receipt. A native prompt or
queue entry needs a matching receipt. Similar text, the current link and
the bot cursor cannot establish a source. This optional display field
contains no chat details and grants no permissions. Older peers keep
their existing send protocol.

To add a bot integration, register its `messaging.<name>` ID and lazy settings
page, implement the [native adapter](../client/src-tauri/src/messaging/mod.rs)
and register the same ID in the [desktop host](../client/src-tauri/src/messaging/runtime.rs).
Use a distinct state file and credential service for each adapter. The
adapter owns setup links, token checks and transport. The host routes
commands by ID, checks the local switch and owns the session and delivery
logic. Disabling an adapter drops its worker and cancels pending pairing
without deleting the local data. See [Telegram and External Chat](reference.md#telegram-and-external-chat).

The built-in Telegram adapter decodes manual forwards, private account
selections and direct replies for guest management. It checks group admin
status through the Bot API. The native messaging host owns access scopes,
time-limited selection tickets and revocation. Guest inbox items authenticate
their grant identity along with their encrypted content. The host checks
the grant again before processing a queued item.

The native host groups Telegram updates by binding and sender grant. It
keeps captions and media references in the encrypted inbox, authenticates
collection membership and reserves the entire send once. The adapter handles
album identifiers, callback queries and edits to its own status card.
Inline actions must match the sender, topic, bot, message and active ticket.
Each collection uses one durable desktop request and one native receipt.
Downloads are bounded and ephemeral. A confirmation refers to acceptance
by Zerus, before the agent finishes work.

Voice notes reuse the [headless speech service](../client/core/src/voice/transcription.rs).
The messaging adapter identifies voice notes and owns the bounded download.
The messaging host checks the sender and destination, asks for a speech job
and delivers the transcript through the same encrypted inbox as ordinary text.
Speech owns decoding, provider discovery and the job protocol. It receives
no bot token or session authority. The composer, microphone and Voice analytics
extension can all stay closed. Third-party extensions have no access to the audio.

### Analytics tabs

[Daily reports](../client/src/ui/usage/dailyReports.ts) provide the
Activity, Reliability and Voice projections. Each has a separate switch.
Moving between Activity and Reliability preserves the table and selected
day. Voice can use the summary without a table request. If the selected
tab is disabled, another available daily report takes priority. A
temporary fallback preserves the saved selection. With all tabs disabled,
links to Extensions and Storage replace the report. Opening Analytics
then starts no reader, refresh, subscription or token worker. Collection,
storage, export and deletion stay under host control.

[`analytics.tokens`](../client/src/ui/usage/tokens.ts) contributes a lazy
tab and a matching Accounts action. Analytics owns scope selection, the
other tabs and the saved visit. The report receives the selected hosts
and optional account context. A disabled link cannot give a future report
a stale account selection. Dismissing a report stops its worker, cancels
local timers and discards late results. Shared read lanes survive individual
visits so reopening cannot bypass the concurrency limit.

### Workspace and Overview

The [workspace contribution](../client/src/extensions/workspace.tsx) owns a
lazy page, rail entry, settings section, search topics and discovery. App
mounts discovery once the preference is known. Rail only renders visible
items. An old list reply cannot reverse a save, deletion or deactivation.
A disabled direct settings link goes to Extensions. A disabled page returns
to Sessions.

Model server cards share a status queue and timers. Closing the last page
removes pending reads from the queue and stops polling. In-flight reads
retain their slots until settlement. Confirmation of a stop or restart
always asks for a fresh list of affected sessions. An accepted start keeps
its native operation ID and outcome polling after the page disappears.

Each [Overview block](../client/src/ui/screens/overview-blocks.ts) mounts
one toolbar and body under one owner. Disabling the block disposes its
selectors, timers and open dialogs. Ordinary session rows and attention
remain mounted. The Machines block alone requests accelerated metrics.
Without it, the refresh action offers account refresh and reconnect as
applicable. The limits block shares the native accounts projection with
Accounts. Screen changes coalesce to the latest destination. The host
acquires that destination before releasing the previous reader, even
when an intermediate page was superseded.

The [layout preference](../client/src/extensions/overviewLayout.ts) accepts
one bounded, versioned permutation of the four block IDs with width and
visibility settings. Malformed or unknown layouts fall back to the default.
Keyed placement preserves block owners and subscriptions when moving or
resizing. Only the Sessions block creates the sorted session lanes.

### Session tools and recording

The [Processes tab](../client/src/ui/sessions/process-panel.ts) is available
only with the separate Processes opt-in. The visible session header owns
inventory demand for the count. The open panel owns output demand. Losing
both suspends inventory, archive and output reads. The native hub keeps the
selected identity to settle previously accepted stops. The ordinary rules
for switching session or opting out of the service still apply. The session
status and its background work indicators have independent sources.

The [recording launcher](../client/src/extensions/recording.ts) owns the
video capability probe and idle mode selection. The composer keeps its
voice driver and the same controls through a live recording. It owns
Stop, Cancel, preview, permission recovery, explicit retry, confirmation and
delivery. Changing the switch issues no recording command.

### Tasks and Teams

[Agent Teams](agent-teams.md) is a trusted built-in workspace extension.
Its entry in **My extensions → Tasks and Teams** and the **Agent Teams**
section use the same local preview control. The desktop reads the existing
native state on discovery. There is no second preference or migration.
A layout profile and a window diagnostics pause cannot start or stop a
team. Disabling the service checks for live teams and incomplete lists
and asks for confirmation when necessary. It preserves tasks, approvals,
previous attempts and existing agent processes.

The [workspace contribution](../client/src/extensions/agentTeams.tsx)
registers Teams, the team page, catalog, Waiting, sidebar entries,
the bound session tab, settings, new-team action and dialog. Small
[task adapters](../client/src/extensions/agentTeamTasks.ts) keep the task
board out of the discovery path. The [native service contract](../src/desktop/team_extension.rs)
binds the existing CLI dispatcher, mutation classifier and desktop worker
at compile time. The host retains caller proof, process ownership,
ordinary task identity and receipts. See the [alternative provider
design](team-extension-design.md) before introducing a second task model.

The [task contributions](../client/src/extensions/tasks.tsx) receive the
projected assignments, the start of an eligible message or a thumbnail URL.
The host checks project and session identity, resolves the reference on
click and drops stale navigation after replacement or deactivation. Task
attempts, the shared project feed and recovery controls remain independent.
Mounted image cards share one automatic read at a time. Removing the last
viewer drops queued work and releases preview pins. An admitted read keeps
its slot until it settles. Opening the attachment explicitly retains a
separate interest in the copy.

The [phase panel slot](../client/src/extensions/teamPhases.tsx) gives its
lazy contributions the team and phase identity and bounded page projections.
Opening Observed timing requests a reader on the existing Teams worker.
Closing releases only that lease. A release response cannot grant a new
lease. Reactivation starts collapsed and a previous page cannot satisfy a
new request. Phase actions and the editor remain mounted separately.
The per-computer Teams preview stays off by default.

### Activity reply processor

[`activity.reply-media`](../client/src/extensions/activity.ts) processes
the projected text of a mounted, non-inherited agent reply. It returns up
to twelve distinct media references using the existing Markdown limits.
The host retains session and file identity, preview eligibility, loading
and rendering. Changes to the text or switch invalidate derived results.
A processor failure leaves the ordinary row visible and logs only the
extension ID once. No processor subscribes to an additional machine stream.

A mounted row gets opaque source and row tokens and a local revision.
Tokens change across source transitions. Row keys, which can contain user
text, remain private to the host. A row leaving the window says nothing
about deletion from the underlying history.

### Loaded Activity history

[`activity.tool-media`](../client/src/extensions/activityHistory.ts)
receives pages of up to eight eligible results from one mounted tool
group. The host skips web results and inherited paths before reading
output. A path from a parent session must never be resolved in the
fork's working folder. The processor sees only the tool name, detail,
opaque identity and local coverage. It has no journal or file handle.

Each group admits up to 24 events, 131,072 UTF-16 code units and four
distinct images. A shared queue admits 64 groups. Each frame processes
at most four pages, one per group, checking a soft 4 ms budget between
pages. Coverage records excerpts, event, text and output limits,
overload and failure. Overloaded groups can try again on a new revision
or mount. The processor checks the current grant and projection before
publishing. Disabling it cancels queued work and removes stale results.
These limits apply to the existing projection. They imply no access to
older pages, additional machine subscriptions or session-wide completeness.

### Background processing on the owner

The existing [public search index](../crates/content-search/src/consumer.rs)
consumes a typed public message under an owner-issued record allowance,
deadline and cancellation flag. The [worker](../src/state/search_index.rs)
keeps source identity checks, file and byte limits, transactions and input
cursors. A paused delivery retains the input position. The next slice can
resume compatible v1 part receipts. A complete delivery acknowledges that
message only. Coverage remains a separate source-level decision.

The [Activity journal reader](../src/state/activity_pages.rs)
uses ordered sequence seeks for the current conversation and up to 32
confirmed predecessors retained by Clear. It merges bounded keys before
loading bodies. A read transaction ends before a consumer runs.
The host binds a grant to one source, journal file, conversation set and
direction. Only projected messages and explicit skipped-row outcomes cross
the callback. A retry leaves the cursor on the last acknowledged row.
Revocation stops later deliveries, including buffered rows. A grant cannot
be reused for a different source. This is an internal Rust interface.

The [index consumer](../src/state/search_index/activity.rs) reads oldest
first with a 1 MiB per-record limit and retains the existing part receipts.
The interactive owner budget covers up to 128 records, 4 MiB and 250 ms
across a slice. Oversized or malformed journal records and gaps at the
saved position make coverage incomplete.

The [interactive fallback](../src/state/search.rs) reads newest first,
preserving run identity and synthetic navigation IDs. Each page is capped
at 512 keys and 8 MiB, each row at 2 MiB. The command shares a 50,000-row
limit and a 300 ms contention allowance across its journal reads. For an
[older journal without the session index](../src/state/activity_pages/legacy.rs),
the host checks the newest 50,000 keys once, keeps only authorized ranges,
checks the bindings again at body read and reports a truncated result if
older rows may exist. It never writes an index to the source journal.

An auxiliary checkpoint binds the journal file, source, conversation set
and acknowledged sequence without changing the v1 cursor format. Missing
or incompatible checkpoints require bounded replay. Before publishing
journal hits, the worker verifies the selected rows against the retained
source in a batch. A saved search hit alone cannot establish that the
original message still exists. Other history sources retain their own
verification rules.

An older worker can finish indexing an archive without writing this
checkpoint. A search that finds such a hit schedules catch-up for the
affected source and reports partial coverage until it can verify the hit.
Temporary SQLite contention leaves the input queued. The
[isolated CLI tests](../tests/test_search_index.py) cover a locked writer,
WAL snapshots, mixed-version catch-up and 50,000 interleaved rows across
10,000 synthetic session names. This exercises the local journal path.
Network fan-out and a sustained multi-computer workload still need separate
qualification.

The [local Activity summary](analytics.md#local-activity-summary) uses
the same reader. Its package projection accepts the same validated
manifest as the installer. Only the host interprets the rules and sees
the journal. The package receives no event data, cursor or session identity.
A checkpoint pins the upper bound and the package fingerprint.

The [desktop bridge](../client/src-tauri/src/settings/extension_packages/retained.rs)
accepts one local read or saved batch at a time. Status and pause commands
use a separate bounded slot so they can reach an active worker.
It resolves the enabled package from the installed list and rechecks
the revision and digest after reading. The CLI checks the session, run
and conversation before and after each page. The bridge validates the
requested counters and passes the cursor as an opaque string to preserve
64-bit sequence numbers. Saved reports keep their cursor on the owner.
The desktop samples progress only during an explicit start or resume,
at most 16 times with one status request in flight. No work starts on
card mount or expansion.

An explicit local summary job saves accumulated counts with the same
verified continuation. It yields between pages and stops at a budget
or pause request. Resumption requires the job ID and matching selection.
No service starts the job automatically.

The existing worker runs on demand, independently of mounted rows. It
creates no permanent live subscription. Untrusted processors, a general
background event feed and automated actions remain out of scope.

## Provider contracts on the owning computer

See the [adapter inventory and host matrix](provider-extensions.md) for
catalog routing, cache provenance and per-computer capabilities.

The [desktop inventory](../client/src/extensions/provider-adapters.json)
describes the adapter capabilities shipped with the source build.
The [inventory test](../src/state/provider_inventory.rs) enumerates the
actual Rust registrations for model catalogs, defaults, launch options,
public history, ACP and native bindings. It rejects duplicate registrations
and drift. After changing a registry, run the following command and review
the JSON it prints. Update the inventory and the client capability descriptions
as needed, then rerun the test.

```sh
cargo test --locked --bin hgs -- --exact state::provider_inventory::desktop_matches_registrations --nocapture
```

The [presentation registry](../client/src/extensions/providerPresentation.ts)
supplies desktop names, badge identities and New session ordering. It keeps
the `dsh` command ID distinct from its `deepseek` badge. Switch and Teams
retain their own eligibility checks. Only the DeepSeek and OpenCode routes
in the [native binding registry](../src/state/provider_binding.rs) resolve
their saved identifiers through that store.

The [model catalog registry](../src/state/effort/providers/mod.rs) selects
an exact provider ID for Claude, Codex or Kimi on the profile path. The session layer resolves
the native or managed profile and applies existing model server bindings.
The catalog reader receives a profile directory and returns model options
plus provider-specific availability when applicable. It can also resolve
effort choices for a current model absent from a picker.

Two additional `provider.catalog` contracts use different inputs.

- Minor 2 lets [Antigravity](../src/state/effort/providers/agy.rs) project the
  machine model cache and resolve aliases. The host selects the cache. Reading
  cached choices for a session never launches a refresh or selects a different
  account. The separate account settings path can still refresh the cache.
- Minor 3 lets [OpenCode](../src/providers/opencode.rs) rank models from a
  [service snapshot](../src/providers/service_catalog.rs). The host checks
  the service, location and eligible models before ranking. It owns cache
  updates and validation of the final selection. The adapter receives no
  connection handle, service credentials or folder path.

The CLI keeps the existing provider names, wire fields, limits and native
selection checks. Registering a model source grants no launch, delivery,
Fork, Resume or account-switch operation. The directory is a narrow input
to a trusted Rust module, not a filesystem sandbox. The client cannot
disable a provider that an active session depends on.

[Four built-in modules](../src/providers.rs) register independent
[account defaults readers](../src/providers/defaults.rs) and
[launch options](../src/providers/launch.rs) in a private table.
Codex honors the active TOML profile and falls back to root defaults for
missing values. Kimi contributes only a reader. Claude and Antigravity
share file and argument formats with their own effort choices.

The account host chooses the directory, reads bounded settings text and
applies precedence. Launch hosts decide which providers are allowed for
account defaults, resume and Teams, and when they can replace an override.
Reading a model catalog or settings file grants no launch authority.

### Protocol and public history

[Provider identities](../src/providers.rs) are shared by independent
capability tables. The [ACP adapters](../src/cursor/adapters.rs) resolve
the selected native profile separately from the verified executable
dialect. A Cursor installation can upgrade to the unified Grok CLI.
Resume retains the selected account. A bounded verification of version,
root help and transport help precedes ACP command construction. Unknown
dialects retain the terminal fallback. The host still owns credentials
policy, native processes, question identity, delivery and receipts.

[Public history decoders](../src/state/search/history.rs) cover Claude,
Hermes, Codex, Kimi, Qwen and Antigravity. Each [module](../src/state/search/history)
registers a provider, a source label and a reader. Hermes reuses Claude's
reader and retains its own source label. Each reader receives one parsed event
and returns a typed public-message candidate. The host selects the
transcript, rejects private scaffolding, clips text and applies native
identity and phase rules. Registering a decoder confers no transport,
model selection or filesystem capability.

## Load and lifecycle checks

The [opt-in WebKitGTK comparison](../client/bench/extensions/README.md)
uses the production session list with the same package enabled and disabled.
It exercises navigation, reconnects and reader disposal on 100 simulated
computers and 50,000 sessions. Compare the same input phase across both
conditions and look at the individual runs. The test records the viewport
height because a filter row changes which Git summaries the window needs.
The extra filter interaction runs outside the timed comparison.

For a separate native control use [watch-scale](../scripts/bench/watch-scale.py)
with an isolated scratch parent. It creates private synthetic bindings and
reports the watch process's startup, idle I/O, memory and update latency.
The small mode exercises 64 and 128 bindings. The full mode requires at
least 18 GiB of free scratch space and exercises 20,000 and 50,000 bindings.
Do not treat either test as a measurement of a deployed network, a physical
display or the end-to-end cost of native extensions.

## Migration boundaries

The next steps under engineering epic `zerus-vs17t` build on these
internal contracts.

| Next area | Boundary to establish | Evidence required |
| --- | --- | --- |
| Additional providers | Move the remaining provider families behind independent capabilities | Mixed-version and live upgrade tests for each dialect |
| General Activity processing | Owner-issued paged history and background outcomes beyond the current search worker | Explicit gap and retention behavior across restarts, load tests on a real fleet |
| External catalog | Publish stable data contributions with separate trust and update controls | Review, compatibility, revocation and rollback tests before enabling downloads |

For each migration compare the default configuration, disabled startup,
live changes and reactivation. Verify resource release, old client behavior
and the absence of unexpected reads. Keep mandatory actions and their
receipts under native control throughout.

### Development trials

The [network comparison](../client/bench/extensions/README.md) exercises
the Background sessions view while a Mac sends catalog changes to an Arch
WebKit window. It reports input latency, lost frames and idle I/O. One
transport carries 100 synthetic computers. The [author
trial](../crates/extension-contract/README.md#reproduce-the-batch-watch-author-trial)
covers a second independent agent using only the author tools.

The [aggregate experiment](../crates/extension-wasm-lab/README.md) tests
whether two disclosed counts are enough for a derived metric. It has no
path into the manager. The shipped manager uses the separate
[local metric interface](executable-extensions.md).
Inspector 1.3 computes the requested failure percentage directly from its
existing histogram. Expanding to general code requires a separate proposal
covering OS confinement, inherited descriptors, total resident memory,
process lifetime, revocation and trust in the reported result.

For a scheduler with its own records, use the [Linux service
lab](extension-service-lab.md). It exercises a separate stateful guest
protocol, synthetic observations, two views and a disposable inbox.
It grants no desktop or live session authority.
