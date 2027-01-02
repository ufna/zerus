# Process provider author kit

## Install a local tool

Choose `provider.view/1` for display and edits. To run a team of ordinary
agents see [Install a session provider](#install-a-session-provider).
The two types share four installation slots and the same runtime checks.

1. Review [Focus queue](../examples/extensions/focus-queue.py). Save the
   plain Python file. It keeps its own queue across the workspace page
   and session tab.
2. Open **Settings → Extensions → My extensions → Local providers**.
   Choose **Add provider…** and select the file. Zerus checks the header
   and syntax, stores a copy and shows it disabled. It never imports
   the selected code during installation or while listing tools.
3. Check the ID and SHA-256 against the source you reviewed. Select
   **Enable…** and confirm in the native dialog. Zerus runs a test page
   on disposable data before enabling the tool. A failed check leaves it
   disabled. Only enable code from someone you trust. Local files carry
   no verified publisher identity.
4. Choose **Open**, add two entries and move the first one to the end.
   Reopen **Local providers** from the sidebar after restarting Zerus.
   The order should persist. A session's **Local providers** tab can
   open the same tool. It gets an opaque display selection. Conversation
   contents, machine names and session commands stay outside this API.
5. **Disable** hides the tool and keeps its data. Enabling again needs a
   new confirmation. **Remove…** asks before deleting the installed copy
   and its private data. The original source file stays in place. Editing
   it never changes the approved copy. There is no in-place update yet.

The desktop supports up to four local tools. It requires Python 3.9 or
later at `/usr/bin/python3`. On Linux it uses Bubblewrap at
`/usr/bin/bwrap` with user namespaces. On macOS it uses the standard
Xcode or Command Line Tools Python framework and `/usr/bin/sandbox-exec`.
If the isolated test worker cannot start, the manager reports an unavailable
runtime. There is no unrestricted fallback. On Linux you can also
[connect a local console](provider-sessions.md#display-and-trusted-input)
from Settings to open a running operator's pages alongside installed
tools. The console uses its existing approvals. Setting
`ZERUS_PROVIDER_V1_SOCKET` explicitly selects the separate development
operator for that run. Restart without it to use the installed tools.

### Write a tool

Use the following first line in a UTF-8 `.py` file of at most 65,536 bytes.
Choose your own ID (two lowercase ASCII letter, digit or hyphen components
separated by one dot, up to 64 characters total) and a printable name of
1 to 64 characters. The API version names the display contract and is
independent of the Zerus build.

```python
# zerus-provider: {"id":"example.hello","name":"Hello","api":"provider.view/1"}
API = {"view": 1}

def view(path, event):
    return {"title": "Hello", "revision": 1,
            "rows": [{"label": "Location", "value": event["surface"]}],
            "actions": []}
```

For forms and buttons declare `command` and `outcome` alongside `view`
and follow the display methods below. A fresh worker receives a private
copy of the last checkpoint. The host can keep changes after each valid
reply, including a view, except during the disposable enable check. Write
an edit and its receipt together. After a lost reply check the outcome of
that same request. Never resend the edit. Disabling retires unused offers
and preserves unresolved commands. The example uses a single atomic file
replacement and remembers its 256 most recent command receipts.

Only these three callbacks are available to `provider.view/1`. The tool has no session operator
port, background schedule, remote control or catalog distribution.
Filesystem and network restrictions, short deadlines and file limits
reduce accidental damage. They are intended for trusted code. The
checkpoint limit is 16 MiB across 128 files and directories. Use ordinary
files and close SQLite connections before returning.

## Install a session provider

The optional `"resultTextBytes":"384"` header lets agents include short
notes with selected answers. The manager identifies these providers in
the installed list. Native approval includes a warning that a provider
can save and forward notes to other agents. Decline if this sharing is
unsuitable. Installing the file leaves access off. Enabling requires
the exact reviewed file, a compatible owner and explicit acknowledgement
in the native request. Use a new installation to change this choice.
See [result notes](provider-results.md#optional-result-text).

Start with [Workroom](../examples/workroom/README.md). A session provider
is one UTF-8 Python file up to 524,288 bytes (512 KiB), including the header.
The runtime and name limits match those for a display tool. Use these
four keys on the first line.

```python
# zerus-provider: {"api":"provider.session/1","id":"example.workroom","name":"Workroom","targets":"3"}
```

The desktop defaults to 128 session acquisitions and messages combined.
Set `"operationLimit":"300"` in the same header to request a different
total at installation. Use a decimal string from `"1"` to `"10000"`
without leading zeros, signs or spaces. For example, four starts and
four messages for each of 64 items require 260 operations before corrections.
The native confirmation shows the requested total. Only approval enables
the program. The limit covers all computers together. A restart or
deadline extension never replenishes it. To change it, review a new
installation. Omit the field for compatibility with older desktops.

By default a single instruction fits 256 UTF-8 bytes. For a longer
brief, add the optional field `"maxTextBytes":"1024"` to the same
object. Use that exact string. The larger limit applies to this reviewed
program only. Older desktop managers reject the additional field. End
access on a compatible desktop before downgrading. See the [operator
contract](provider-sessions.md#what-an-author-implements) for receipt handling.

For [assignment and reply documents](provider-sessions.md#assignment-and-reply-documents)
request `"documentBytes":"65536"` in the same header. The
[stock check](../examples/extensions/stock_check.py) sends a document,
and the [agenda](../examples/extensions/workshop_agenda.py) reads one.
For [session events](provider-sessions.md#session-events-and-recovery)
declare `API["session.events"] = 1`. Record the cursor with your state.
Use receipts for completion even after observing an end of turn.
For [one interruption of your own Codex job](provider-sessions.md#interrupt-a-submitted-job)
request `"interrupt":"1"` in the session header and declare
`API["session.interrupt"] = 1`. Use the original send ID and handle.
Confirmation means Escape was submitted. Keep the result ticket open.

The target count is a **decimal string** from `"1"` to `"16"` without
leading zeros, spaces or signs. Each target is one session. You can use
up to four distinct computers, including the local computer if selected.
The owner chooses a fresh launch or one exact live conversation.
The same `start` call acquires the corresponding handle in either case.
Document what the order means to your module. The operator
returns the handles in that order. Both ID labels
must start with a lowercase ASCII letter, contain at most 40 characters
and end with a letter or digit. The combined limit stays at 64. The
prefixes `studio`, `zerus` and `review` are reserved.

1. Implement a page and the [session step](provider-sessions.md#what-an-author-implements).
   The page must work on an empty database. It runs once in isolation
   during approval. Supply `command` and `outcome` for edits and optionally
   [groups](provider-sessions.md#session-groups) for the Sessions list.
   The step decides what to do. It alone can call the operator.
2. Install the file as above. Check the digest. For local Codex choose
   **Enable…** and select an empty disposable folder. To customize the
   launches, expand the card and choose **Choose agents and computers**.
   For each new session choose Codex or Claude, a computer and an account.
   **Automatic at launch** follows the computer's current account settings
   and project priorities. Selecting a profile pins its ID. For a new
   session you can then keep **Account defaults** or choose a model
   offered by that profile on the selected computer. If the chosen
   model offers [reasoning levels](provider-sessions.md#choosing-reasoning-effort),
   choose one or keep **Default effort**. Review the exact model ID and
   any explicit effort in the native dialog. A missing or changed choice needs a
   fresh selection. Existing sessions keep their own model settings.
   The [owner's model check](provider-sessions.md#choosing-a-model)
   can refuse a launch or a later message.

   For a new local session, you can also select a
   [configured model server](provider-sessions.md#choosing-a-model-server)
   and enter its exact model ID. This requires the model server preview.
   The native review shows which endpoint can receive your project data.

   By default new sessions share one folder per computer. Turn on **Separate folder**
   for each new session that needs a different working directory. For
   remote sessions enter the absolute paths of existing folders.
   To keep a running session, select its agent and computer, then
   **Use an existing session**. Choosing **Kimi** opens this picker
   directly. It supports [existing Kimi Code sessions](provider-sessions.md#use-an-existing-session)
   with an established conversation. Search by name and select the session.
   The native dialog shows its current folder, account and session ID.
   Check these carefully. Instructions enter the existing conversation.
   A resumed or replaced process requires a fresh approval. A failed
   attachment cannot fall back to launching a replacement.
   Choose **Review and enable…**. Locally, select the shared folder
   if needed, then select each individual folder in session order.
   Cancel any picker to abandon setup. The desktop keeps every selected
   directory open through authorization. The owner checks each directory
   again at launch. Separate selections can point at the same folder.
   Zerus does not create Git worktrees or synchronize files here.
   Review the ordered slots and folders in the native dialog. For custom
   plans, **Next** shows up to four more slots. Only **Trust and enable**
   on the last page grants access.
   Confirm only if you trust the module to issue
   instructions to agents running with your account and OS permissions.
   The folder sets the working directory. Agents can access other files.
3. Keep Zerus running. One approval covers the reviewed total of starts
   and messages. Initial access lasts 24 hours. Use [Extend access…](provider-sessions.md#extend-a-running-session-provider)
   before expiry to keep working with the remaining budget. The program,
   existing sessions and result tickets stay in place. An enabled module
   can start work immediately.
   Native agent prompts still require attention. Reopening the desktop
   discovers active installations and resumes polling their journals.
   A visible session page or member tab requests a fresh view every
   five seconds. Updates wait while a control has focus, a field has
   text, a read is running or an action needs attention. Keep `view`
   cheap and safe to call again. Close the page to stop these reads.
   Pausing the display for diagnostics leaves session authority in effect.
4. Choose **Disable** to end access. If setup or shutdown lost contact
   with an owner, reconnect and choose **Finish disabling**. Check that
   the card reports **Access ended**. Existing agents and already
   admitted work may continue.
   Inspect those sessions separately. If the manager is unavailable,
   [suspend the owner approval](provider-sessions.md#stop-a-module-on-this-computer).
   Remove the ended installation and add the file again for a new
   approval. Removal retains private operator records and receipts.

The desktop upgrades its existing registry automatically, preserving
approved program bytes, slot order, receipts and remaining budgets.
The desktop runs its own operator on Linux and macOS. A remote computer
must be live in Zerus, reachable using the same SSH alias with a verified
host key, and support [owner admission](provider-sessions.md). Each owner
binds its directory when it accepts the grant. Zerus does not synchronize
working files. Arrange shared storage yourself if multiple sessions need
the same outputs. Use the source SDK below for program migration.

## Companion tools

A session provider can offer local actions to an operator on Linux and
macOS. These run outside the isolated provider, as the signed-in OS user.
Keep command policies, Git decisions and task rules in the kit. The
desktop owns file selection, consent, version checks and the record of
the last approved action. Read [the installation and recovery
instructions](provider-sessions.md#attach-a-reviewed-local-tool) first.

### Package

Provide `SHA256SUMS`, `tool.json` and `tool.py` at the root of an unpacked
directory. List every input except the checksum file itself, one per line,
as 64 lowercase SHA-256 digits, two spaces, a relative name and LF. Include
the final LF. Publish the exact manifest digest through a trusted channel.
A checksum on its own does not identify a publisher.

The manifest fits 128 KiB and 512 entries. Each path has at most eight
components and 240 ASCII bytes. Use letters, digits, hyphens, underscores
and interior periods. Avoid case collisions and links. The descriptor fits
64 KiB, individual files 2 MiB and the complete listed content 16 MiB.
Only the listed Python files and descriptor enter a private staging
directory. The desktop verifies the whole kit again after consent.
Unlisted source files, generated files from preview and a user's Python
environment never supply modules to apply.

### Describe the form

```json
{
  "version": 1,
  "label": "Local checks",
  "actions": [{
    "id": "inspect",
    "label": "Inspect file",
    "description": "Read the size of one file.",
    "fields": [
      {"id":"source","kind":"file","label":"Input file","optional":false}
    ]
  }]
}
```

Offer 1–12 actions and up to 10 fields per action. IDs match
`[a-z][a-z0-9_-]{0,31}` and are unique within each list. Labels fit 80
characters and descriptions 240. Use short single lines without surrounding
whitespace, control characters or directional overrides. Supply all fields
including the boolean `optional`. A `choice` also needs 1–12 distinct
`choices` of up to 80 characters. Choices and toggles always have a
value. Optional text can be empty, up to 240 characters otherwise.
`file` and `folder` fields ask for a native selection. A skipped optional
path becomes JSON null. The webview can request a picker but cannot
supply paths. Verify all resolved paths and text again in the tool.

### Handle one request

The desktop runs the staged entry point with the system Python 3 in
isolated mode, no site packages or bytecode cache, a private temporary
directory and a minimal environment. Use the script's own directory to
load verified siblings. Read one JSON object from standard input.

| Key | Value |
| --- | --- |
| `version` | 1 |
| `registry` | Absolute local desktop registry directory |
| `provider`, `generation`, `digest` | Installed ID, 32-hex public active generation and 64-hex program SHA-256 |
| `operation`, `values` | Action ID and all field values. Text and choices are strings, toggles are booleans |
| `expect` | null on review, exact 64-hex proposal digest on apply |

Write a single UTF-8 JSON object to stdout, up to 32 KiB. Exit zero
without stderr. For a read-only result or a terminal decision return
`{"status":"done","message":"File contains 42 bytes."}`, substituting
`refused` for a known refusal or `unknown` when the action may have taken
effect. Messages must be nonempty single lines of up to 480 characters.
The last reviewed action's response is visible in settings. Keep secrets
and private paths out of it.

To request a change, preview without effects. Compute a SHA-256 over
a canonical proposal binding the installation, operation, inputs, current
authority and exact effect. Describe every consequential choice in the
review. Return `status` equal to `review`, the digest as `scopeSha256`
and a `review` array of 1–24 objects with only `label` and `value`.
Use up to 80 and 2,048 characters respectively, up to 6,000 UTF-8 bytes
for the formatted rows including two spaces per pair. A review may also set
`"unapplied":true` only after a locked journal lookup proves that no
effect was admitted for this exact proposal. Missing or partial evidence
must omit the field. The same kit can then request a new confirmation
after an interrupted launch. A dedicated recovery action can instead
set `"lookupOnly":true` when it can only retrieve and settle an existing
request. Pin the original request, payload and guest identifier and call
`notify(request, value, lookup_guest=guest)`. This requires an existing
matching journal entry and cannot create one. The two flags are mutually
exclusive. Either path requires the same trusted kit and a new review.
Otherwise an identical proposal with an unknown outcome is refused.
No action is automatically retried.

Only a native confirmation supplies the digest in a fresh invocation. Rebuild and
compare the proposal under the appropriate lease before acting. Record
your own reservation before any effect and provide a way to inspect it
without replay. Recheck authority between steps and before delivery.
Allow up to 35 seconds to acquire a review lease and 100 seconds for
settlement. The outer process deadlines are 180 seconds for preview
and 8,100 seconds for apply. Enforce independent deadlines on children.
During apply the native runner calls the staged script as `__main__`
with `runpy`. Use Python's standard streams. The child records its own
terminal result so that a desktop exit need not lose it. Uninstall
refuses a running tool. A missing terminal result after entry stays
unknown. The kit's journal remains the authority for actual work.

See the [Foundry example](../examples/foundry/README.md) for a manual
attestation and the [WhiteWh example](../examples/whitewh/console.md#use-tools-with-an-installed-team)
for a measured action and recovery. The desktop treats both as data-driven
forms. Neither receives a new session grant.

## Source SDK experiments

Use one UTF-8 Python file with the Python 3.9 standard library only.
The simulator and display tools accept up to 65,536 bytes. The
[session operator](provider-sessions.md) accepts up to 524,288 bytes.
No imports from Zerus. The process gets a private working
directory. It is read-only for `groups` and writable for ordinary steps. Use the supplied pathlib.Path as a SQLite database
or other checkpoint. Keep the directory below 16 MiB and 128 entries.
No network, shell, credentials, subprocesses, symlinks or external files.
Workers can be replaced at every call. Return a JSON object in five seconds.
Activation, migrations and calls are serialized. Code must be trusted.
This is a developer experiment. The simulator below uses fixture identities.
For Codex, Claude and existing Kimi Code sessions use the separate
[session/1 operator](provider-sessions.md) and implement `native_step`.
That contract has four base operations, two optional event reads, unsigned
32-bit results and a single operator approval per installation. Keep owner
keys and worker identity outside the guest.

For a real session, a provider with an approved `"resultTextBytes":"384"`
header can request [optional notes](provider-results.md#optional-result-text)
on individual messages. For example, send
`{"op":"send","id":"read","session":"<handle>","text":"Check the total","resultTextBytes":384}`.
Read the exact request's receipt for `result` and an optional `resultText`.
Include the integer even if there is a note. Communicate the retention and
sharing policy to the user. Escape the text for display and never treat it as
an instruction or proof of permission.

## Simulator scheduling

Implement `step(path, call)`. Keep state and scheduling rules in your package.
Return a small report of your choice. Up to four calls including at most
one effect, 4 KiB per JSON frame. Each request is an exact dictionary.

* `{"op":"targets"}` returns `{"targets":[...]}` in enrollment order.
  Targets and sessions are opaque strings of 32 lowercase hex digits.
* `{"op":"start","id":"a","target":"..."}` returns a new `session`
  with `status:"confirmed"`. Choose unique request IDs matching
  `[a-z0-9.-]{1,64}` for the whole installation.
* `{"op":"send","id":"b","session":"...","text":"..."}` delivers
  1 to 256 UTF-8 bytes to an idle session. Confirmation means delivery.
* `{"op":"interrupt","id":"c","session":"...","expected":"b"}`
  targets one exact active send.
* Persist the full request before acting. Recover with
  `{"op":"receipt","request":{...}}` containing the identical object.
  Only `status:"absent"` allows submitting it. Wait on `unknown`.
  Never resend to resolve uncertainty. A refusal has `status:"refused"`
  and a reason. A confirmed send receipt can later contain `result`
  (an integer from 1 through 255 whose meaning you choose) or
  `cancelled:true` on interrupt or session exit. No result means wait.
  A replacement session needs a new request ID. An idle exit can instead
  appear as a session refusal. Handle that refusal explicitly. An absent
  result key means no result yet.
* `{"op":"events","after":0}` returns up to five events with
  `seq,kind,session,id`, a cursor and `gap:false`. On `gap:true` use
  `{"op":"snapshot"}` for `cursor` and `sessions` with `handle,active`
  (nullable request ID). Recover outstanding receipts separately.

## Optional methods

Set module attribute `API = {"view":1, "command":1, "outcome":1, "migrate":1, "notify":1, "groups":1}`
for the methods provided. Each receives `(path, event)` without a call port.

* `groups` is optional in the [session operator](provider-sessions.md#session-groups).
  Advertise `"groups":1` and implement `groups(path, event)`. The event
  defaults to `{}`. The module is imported under a read-only mount. Open existing
  databases for reading only and return `{"groups":[]}` before the first
  checkpoint. Use only handles from confirmed starts in this installation.

  ```json
  {"groups":[{"id":"main","label":"Measurements","members":[
    {"handle":"0123456789abcdef0123456789abcdef","label":"West","primary":false},
    {"handle":"fedcba9876543210fedcba9876543210","label":"East","primary":false}
  ]}]}
  ```

  Substitute your actual handles. Return up to 16 nonempty groups with
  unique IDs matching `[a-z0-9.-]{1,64}`. Use each 32-character lowercase
  hexadecimal handle at most once across at most 64 total members. Labels
  are trimmed printable text of 1–64 Unicode code points. All fields shown
  are required. The member order is yours. One
  optional primary per group can collect peers. Set every `primary` to
  `false` for peers without hierarchy. Never send a machine name, session
  name, path or route. An invalid report drops the entire projection.
  Include the optional `"memberTabs":1` alongside `"groups"` to open a
  member's view from their session card.
  The display simulator has no confirmed session launches and returns
  `unsupported`. See [Foundry](../examples/foundry/foundry.py) and
  [Tide](../scripts/extensions/provider_lab/tide.py) for working examples.
* To report items needing attention on the **Local providers** page,
  add `"notices":1` to `API` alongside `"groups":1`. Only include a
  `notices` array in your groups report if the event explicitly offers
  `notices/1`. This also works before the first session starts.

  ```python
  def groups(path, event):
      report = {"groups": []}
      if "notices/1" in event.get("features", []):
          report["notices"] = ["Review the pending change in Settings."] if needs_review(path) else []
      return report
  ```

  Implement your own read-only `needs_review` check. Put the most important
  item first. Use up to eight distinct printable strings, each 1–96 Unicode
  code points with no surrounding whitespace. An empty array means no current
  notices. Omit the field for unsupported reads, including member lookups.
  Return only information suitable for display alongside other providers.
  Text is displayed as written. The host checks its shape and cannot identify
  private content. Keep task bodies, findings, paths and credentials private.
  **Open** selects the provider. Notices carry no action or grant.
* `view` receives `{"surface":"page","selection":null}` or
  `{"surface":"tab","selection":"..."}`. A tab selection is an opaque
  32-hex display identifier. Never use it to identify a session.
  When the person opens an opted-in member from its card, both `view`
  and `command` also receive `"member"` with your own confirmed start
  handle. Look it up in your current roster. A generic tab can still open
  without that field. Keep member edits unavailable there. Older operators
  reject a report with `memberTabs`, so omit it when targeting those builds.
  Return a stable object under 64 KiB with only these fields.

```json
{"revision":1,"title":"Delivery","rows":[{"label":"Batch","value":"1"}],
 "actions":[{"id":"next","label":"Next"},{"id":"edit","label":"Apply","input":"Name"}],
 "graph":[{"id":"a","label":"Prepare","after":[]},{"id":"b","label":"Send","after":["a"]}]}
```

  Revision is a positive safe integer. Increment it on each change.
  Up to 12 rows, eight actions and optionally 1 to 12 graph nodes.
  All IDs use request ID syntax, unique in each collection. Each dependency
  names a distinct visible node. No cycles. For paging, offer next and
  previous actions and keep the cursor yourself. Use plain text, no controls,
  invisible direction marks or formatting. Labels, title, input prompts
  and ordinary form submissions have 1 to 96 Unicode characters without edge spaces.
  Row values may have 0 to 256 characters.
* To prefill a text input, declare `"input.edit":1` in `API`. Include
  `edit` only when the event's `features` contains `"input.edit/1"`.
  The feature is advertised on both `view` and `command`. For example,
  [Tide](../scripts/extensions/provider_lab/tide.py) offers a panel title.

```json
{"id":"title","label":"Rename panel","input":"Panel title",
 "edit":{"initial":"Machine health","max":48}}
```

  Supply exactly `initial` and `max`. The limit is an integer from 1 to
  480 Unicode code points. The initial text may be empty. Every other
  value, including any submission, must be one nonempty printable line
  within that limit, without leading or trailing spaces. Above 96 the
  editor wraps long text across several visible lines.

  Several of the eight actions can each offer their own edit. Keep choices
  and graph dependency editing on separate actions. Submitting one field
  sends only that action's `id` and `value` with the usual command context.
  A successful edit refreshes the whole view, replacing all drafts.
  A changed prefill or limit invalidates the previous offer. Check your
  current revision and field limits again when saving the value.
* To request a text file on a page, declare `"input.document":1` in
  `API`. Offer this action only when `"input.document/1"` occurs in
  `features` on the view. For example, a provider can import draft data.

```json
{"id":"import","label":"Import drafts","input":"Draft file",
 "document":{"maxBytes":65536}}
```

  Set `maxBytes` to an integer from 1 to 65,536. Document actions are
  page-only and separate from edits, choices and graph changes. A person
  chooses a file, previews the text and submits it. The command carries
  `document` instead of `value`. It contains the exact UTF-8 text including
  whitespace. The provider receives no filename, path or file handle.
  Empty documents, BOM, invalid UTF-8, directional formatting and control
  characters other than tab, CR and LF are refused. Only a document command
  has room for the larger input. Existing view and reply bounds still apply.

  Recheck the revision and the document format before committing. Keep
  an outcome for the original request, including a refusal. Treat imported
  text as data. Avoid logging it or passing it on to sessions without
  approval. [Tide](../scripts/extensions/provider_lab/tide.py) accepts
  a short panel note and [WhiteWh](../examples/whitewh/new-team.md)
  creates unapproved drafts from a plan.
* To offer a finite set of values, declare `"input.choices":1` in
  `API`. Only include `choices` on an input action if the event's
  `features` contains `"input.choices/1"`. Use an ordinary text input
  with a format hint on an older host. For example, an action can offer
  `"input":"Priority","choices":[{"label":"Normal","value":"1"},{"label":"Urgent","value":"2"}]`.
  Supply 1 to 64 options, each with a unique plain label and a unique
  plain value following the input limits. The person picks explicitly.
  The operator checks membership on the current offer and passes only
  the value to `command`. Recheck eligibility in your state transaction.
  Use a separate action for editing graph dependencies.
* For an interactive dependency map add `"graph.edit":1` to the module's
  `API`. Only send `graphEdit` when `"graph.edit/1"` occurs in the
  `features` array of the view or command event. An older host omits the
  field. Keep a paged view or an ordinary form for that host. The extra
  field works on either surface. No new effect or grant is involved.

```json
{"revision":7,"title":"Editions","rows":[],
 "graph":[{"id":"art","label":"Layout","after":[]},{"id":"proof","label":"Proof","after":["art"]}],
 "actions":[{"id":"save","label":"Save dependencies","input":"Prerequisites"}],
 "graphEdit":{"action":"save","max":2,"editable":["proof"],"allowed":[{"id":"proof","choices":["art"]}]}}
```

  Supply 1 to 64 nodes with IDs of up to eight characters. Put prerequisites
  earlier than the nodes that reference them. Each node may have up to
  `max` prerequisites (1 to 8). The total 65,536-byte wire limit still
  includes the envelope, labels and any choice lists. Keep space for JSON
  encoding. Use a smaller page if necessary.

  For editing, name one input action. List each editable node once.
  Optional `allowed` contains one row per editable ID in the same order.
  Choices must be unique earlier IDs and include the existing prerequisites.
  By default every earlier node is eligible. For inspection alone use
  `"graphEdit":{"max":2,"editable":[]}` without an action or choice lists.

  Save replaces the entire set on one node. The ordinary input value
  contains its ID, then the new prerequisite IDs in graph order, separated
  by single spaces. `proof art` sets one dependency. `proof` clears it.
  Check again against current state before changing it. The host revalidates
  the offer, selection, activation and shape before it admits the command.
* `command` gets the same context plus `revision`, `id`, a unique
  `request` (32 hex digits) and `value` only for an input. In one
  transaction check revision, selection and offered action, apply your
  change, and store the request and outcome. Return
  `{"status":"applied"}`, `{"status":"stale"}` or `{"status":"refused"}`.
  No effect here. Schedule work for a future step.
* `outcome` takes only `{"request":"..."}`. Return the recorded status
  or `{"status":"unknown"}` without executing a command. Keep unresolved
  requests until settled. The preview retains 256 finalized tickets.
* In the session operator declare `API["notify"] = 1` and supply
  `notify(path, event)` if your scheduler needs trusted operator input.
  The event carries `request` (32 hex digits) and `value` (printable text,
  at most 1,024 UTF-8 bytes). Check the expected state and the binding to
  the original request in the same transaction that stores your outcome.
  Return the same statuses as `command`. No operation port is available.
  The host assigns fresh IDs and calls `outcome` to resolve interrupted
  commands or notifications. The session operator pauses new writes while
  one input is unresolved. A module that journals its state and outcomes
  atomically may return `{"status":"absent"}` for that pending request
  after verifying it never committed. The operator records a refusal.
  Never infer this from time, an evicted historical row or an unreadable
  store. A refresh must never recreate a missing journal and turn an
  unknown outcome into a refusal. The examples keep an initialization
  marker beside the journal. Loss or replacement of the whole directory
  is outside their recovery contract. Return `unknown` whenever evidence
  is incomplete. If an outcome
  stays unknown, new operator writes and updates stay blocked until
  revocation. Never replay a command to make progress.
* Coordinate the initial schema with the installer (default 1). The
  provider initializes empty state at that version. `migrate` gets
  `{"from":1,"to":2}` on a private copy. Move the state
  transactionally and return `{"schema":2}`. The higher version must also
  support the reverse direction, retaining receipts and pending work.
