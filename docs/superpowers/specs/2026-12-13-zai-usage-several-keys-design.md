# Several Z.ai Coding Plan keys on one computer

**Date:** 2026-12-13
**Status:** proposed. Handed over on 2026-12-13, at the owner's request, by the
session `claude/zerus-work-dc0b9fdd/zerus-zai-support` to the session
`codex/zerus-work-fd80f5f5/zerus-astra-3` for analysis, review and delivery.
**Amends:** `2026-12-11-zai-coding-plan-usage-design.md` (deliveries 1 and 2) where
the two differ; everything that design says and this one does not change stays.

## Intent

The owner has two Z.ai GLM Coding Plan keys, each in a Claude account that Zerus
manages, and asked for both to stand in the **Subscriptions** list. Today the store
of delivery 2 holds one key per plan source per computer, and the only way in is the
paste dialog. He approved the approach on 2026-12-13: "несколько ключей на план —
это отлично".

The rule he gave on 2026-12-12 stands: the list shows only what exists and is
configured.

## Goals

1. A computer holds several keys of one plan source. Each is a row of
   **Subscriptions**, with its own name and its own limits.
2. **From an account**: the key of a Claude account on Z.ai on that computer is
   added in two clicks, without pasting. The key moves inside Zerus.
3. The footer of an OpenCode session keeps showing the limits of the key OpenCode
   spends there. The person says which saved key that is.
4. A computer with one saved key needs nothing: it keeps its name, its limits and
   its sessions' footers.

## Non-goals

- No link back to the Claude account: replacing a key in the store does not change
  the account's settings. The copy is one-way.
- No other tool's credential store is read, OpenCode's included (owner's direction
  of 2026-12-11).
- No binding per session: the choice for OpenCode is one per computer.
- No automatic rows for Claude accounts on Z.ai: their limits stay on their account
  rows (delivery 1).
- No other plan source (the China host), no ZCode, no copy of a key to another
  computer, nothing new on the phone.
- No order of the person's own: rows keep the order in which the keys were added.

## Anti-goals

- A key in an argument, a log, a listing, a reply or the webview.
- A call that an older `hgs` answers by replacing a key the person meant to keep.
- A confirmation between the click and the row: adding a key stays one dialog, as
  today.

## Constraints

- The key goes to a child's stdin, to `https://api.z.ai/api/monitor/usage/quota/limit`,
  or from one private file of this `hgs` to another; nowhere else.
- Keys stay with the person: no agent, no clipboard. **From an account** is the
  person's own click in the desktop app.
- **From an account** is an ordinary edit in the CLI, as `set` is: no proof of a
  click travels with the command. The copy prints no key and reads a settings file
  that this account can already read.
- `hgs` keeps its call shapes and meanings (CLAUDE.md); a computer's store is
  written only by that computer's `hgs`.
- The webview never separates values with dots; every shown string is in the
  Russian catalog; lists are bounded.

## Approaches

- **A. Several keys per source, each with an id, one of them chosen for OpenCode,
  and a command that takes the key from a Claude account.** Chosen. It keeps the
  store the owner asked for, serves OpenCode and later ZCode from the same keys,
  and leaves the account rows as they are.
- **B. List every Claude account on Z.ai as a subscription without a copy,
  merged by the key's marker.** Not now: read-only account keys and replaceable
  stored keys would share one list, the limits would stand on two rows, and it
  would not say which key OpenCode spends. A later unified view can build on A.
- **C. Leave the store at one key; the two keys stay on their account rows.** This
  is today, and the owner asked for more.
- **D. Find the key OpenCode uses in OpenCode's own credential file.** It reads
  another tool's store, which the owner ruled out.

## The store

`keys/usage/zai.json` in the `hgs` configuration directory keeps its path, its
privacy rules and its limit of 8 KiB. Its shape becomes:

```json
{"keys": [{"id": "9f2c41a7b0e3", "api_key": "…", "label": "Work"}],
 "opencode": "9f2c41a7b0e3"}
```

- `id` is 12 lowercase hexadecimal characters that `hgs` chooses at random when it
  saves a key. It is never derived from the key. Ids are unique in the file.
- `opencode` names the key that OpenCode sessions on this computer spend. It is
  absent when none is chosen.
- A source holds at most 16 keys on a computer. A 17th is refused.
- **The earlier shape** (`api_key` and `label` at the top level) is still read: one
  key with the id `legacy`, chosen for OpenCode. The next write stores the new
  shape and keeps `legacy`. Nothing is rewritten by a read.
- **One key means one choice.** Whenever exactly one key is saved, it is the
  OpenCode key. Adding a second key moves nothing: the first stays chosen. Removing
  the chosen key leaves the choice empty when two or more remain.
- **No copy of a saved key.** A request whose key has the fingerprint of a saved
  key of that source is refused, and the sentence names the saved one by its
  label, or by its id without a label.
- **A damaged file** (neither shape, an id twice, a key that is not usable, an
  `opencode` id that names no key) reads as no key, as today. Unlike today, a
  `set` then refuses and says that the file is damaged and that `rm` removes it;
  only `rm` replaces it. With several keys one file holds more to lose.
- **A downgrade.** An older `hgs` reads the new shape as no key, and its `set` or
  `rm` can overwrite the file. Nothing here protects against that: the keys are
  added again, two clicks each from an account.

## The CLI

Every command checks a given `--revision` against the catalog and prints the
account listing, as today. The key without an id is always **the OpenCode key**:
the chosen one, else the only one. That is what the calls of an older GUI mean.

| Command | Effect |
|---|---|
| `account usage-key set zai --json` | The key on stdin becomes the OpenCode key: it replaces that key, or is added and chosen when there is none. Today's call. |
| `account usage-key set zai --key new --json` | Adds the key on stdin. |
| `account usage-key set zai --key ID [--expect C] --json` | Replaces that key's key and name. Its id and its choice stay. |
| `… --from-account PROFILE` | In place of stdin: the GLM Coding Plan key of the Claude profile `PROFILE` on that computer, read by the rule delivery 1 uses (the base URL's authority is `api.z.ai` and the token is usable). Without `--label` the name is the profile's label. Nothing is read from stdin. |
| `account usage-key rm zai [--key ID] [--expect C] --revision R` | Removes that key, else the OpenCode key. A key that is already gone is no error. |
| `account usage-key use zai --key ID [--expect C] --revision R` | Chooses that key for OpenCode. |
| `account usage-key accounts zai --json` | The Claude profiles on this computer that hold a plan key: `[{"id", "label", "saved"}]`, `saved` when a stored key has the same fingerprint. No key is printed. |

- `--expect C` names the credential of the marker the caller saw, as the listing
  shows it. Under the write lock the command refuses when the key's marker is not
  `C`: "The key changed since it was read. Read the list again." A key replaced
  from a terminal or by another Zerus in the second between the listing and the
  write is never overwritten, removed or chosen. It goes with `--key ID` only.
- A profile without a plan key: "PROFILE has no Z.ai GLM Coding Plan key in its
  settings." Nothing changes. A profile is any Claude profile of that computer's
  catalog, the native one included. A hidden profile is accepted by its id and
  `accounts` leaves it out.
- `hgs account ls` keeps one row per source when the source has no key, as today.
  With keys it carries one row per key, in the order saved: `id`, `key_id`,
  `name`, `host`, `key_saved` (true), `label`, `opencode`, `usage_binding` and
  `usage`, the last two as today. Every row of an `hgs` that knows several keys
  carries `key_count`, the saved keys of that source on that computer, 0 on the
  row of a source without a key: it is what tells a newer GUI that this `hgs`
  takes the new calls. `--provider P` still carries an empty array.
- `account inspect --usage-key zai --key ID [--refresh]` answers exactly the key
  `ID` names. Without `--key` it answers the chosen key, else the only one; with
  two or more keys and no choice it names the ids and refuses.
- An OpenCode session on `zai-coding-plan` binds to the OpenCode key. With two or
  more keys and no choice it binds nothing, as with no key at all.

## The GUI core

- A subscription's usage ref keeps the key's id in its `home` (empty for a row
  without a key, and in a listing of an older `hgs`, which names no key ids). A
  slot and a queued read exist per saved key.
- The row the webview gets gains `key_id`, `key_count` (the saved keys of that
  source on that machine), `opencode` and `key_hint`. `key_hint` is the last four
  characters of the key's marker, and only for a key without a name on a machine
  that holds more than one key of that plan; else it is empty. The marker is
  already public in listings; nothing of the key is.
- `key` is `host U+001F id` for a row without a key, as today, and
  `host U+001F id U+001F key_id` for a saved key.
- The calls take the key's id as an option, and the pinned marker as `--expect`
  for a Replace, a Remove and a Use that name a key. `None` builds today's
  arguments, so a listing without `key_count` is edited as today. The marker is
  pinned per key as delivery 2 pins it per source. The read of a key's limits is
  `account inspect --usage-key ID --key K --refresh`.

## The desktop host

- `usage_key_open` takes a third part `new`: an Add of another key, allowed only
  when that computer's rows carry `key_count`.
- The request of an apply gains `account`. An Add carries a key or an account,
  never both; a Replace carries a key; a Remove and a Use carry neither.
- A new action, `use`, has no dialog: the webview opens it and applies it at once.
  It goes through the same plan queue, with the same marker pin and busy guard.
- The view of an Add carries `accounts`, read with one `usage-key accounts` on
  that computer when its rows carry `key_count`, with or without a saved key. It
  is empty otherwise.
- The fake `hgs` of the host tests learns every call.

## The webview

- **Rows.** One per saved key. The title is the key's name, else the plan's name
  followed by ` (a1b2)` when `key_hint` is set.
- **The detail of a row.** **Replace…** and **Remove…** as today. When the machine
  holds two or more keys of the plan: a chosen key shows "OpenCode sessions on this
  computer use this key."; each other offers **Use for OpenCode**.
- **Add key in the header.** Offered while a filtered machine has the plan source
  and either no key or rows that carry `key_count`, so that another key can be
  added. The target is the first such computer that is online, as merged on
  2026-12-13. This amends the rule of 2026-12-12, which offered it only while a
  computer had no key.
- **The Add dialog.** When `accounts` is not empty it starts with a choice:
  **Paste a key**, as today, or **From an account** with a list of the accounts.
  An account whose key is already saved is marked and cannot be chosen. With
  **From an account** the key field is gone and the name field holds the account's
  label, which the person may change. The Replace dialog does not change.
- **Notices.** "Z.ai Coding Plan key saved on %1." and "… key removed from %1." as
  today; "OpenCode sessions on %1 now use %2." after a Use. The focus rules of
  2026-12-13 stay.

## Computers with different versions

| This GUI | That computer's `hgs` | What the person gets there |
|---|---|---|
| new | new | Everything above. |
| new | older (rows without `key_count`) | Today's behaviour: one key, pasted, no account list, **Add key** only while there is no key. |
| older | new | Today's behaviour with one key: its calls name no key, so they act on the OpenCode key. With two or more keys there it shows one row, the last of the listing, and refuses an edit on it as changed, because its lookup meets two rows of one source. |
| any | a store in the earlier shape | The one key, as the OpenCode key; migrated at the next write. |

## Tests

- **CLI:** both shapes and the migration; ids; the bound of 16; the refused copy;
  every `set`, `rm`, `use`, `accounts` and `inspect` form, including each refusal
  sentence; `--expect` on each call that names a key, refused under the lock when
  the marker differs; `key_count` on every row; `accounts` with a native profile
  and without a hidden one; a session bound to the chosen key, and bound to
  nothing with no choice; a damaged file refused by `set` and removed by `rm`; no
  output, log or argument holding a key; `--from-account` against a fixture profile
  whose settings name Z.ai, and one that does not.
- **Core:** two rows of one source give two refs and two slots; the row's new
  fields; `key_hint` only where defined; every call with a key id and its
  expectation, and without them; the marker pin per key; a listing without
  `key_count`.
- **Host:** add another, from an account, and use; each refusal; the `accounts`
  read on an Add with no saved key, and none on a listing without `key_count`;
  the fake `hgs`.
- **Connector:** a listing with two rows of one source: nothing of them reaches the
  phone, as today.
- **Webview:** rows and their titles; the detail's line and button; the header's
  button in both of its cases; the dialog's choice; the notices; the catalog.

## What is left to the builder

The order of the fields in the store, the names inside the crates, how the hub
reads `accounts`, and how the webview lays out the choice in the dialog. Where
this document gives a sentence, a command or a field name, they are exact.

## Rulings while the design was written

The session that wrote this design settled six questions its builder check
raised. The owner can overturn each.

- **D3-P1.** A downgrade to an older `hgs` may overwrite a store of several
  keys; nothing protects against it, and the keys are added again. A second file
  or an opt-in listing would cost synchronization and fallback logic for a rare
  case.
- **D3-P2.** `--from-account` carries no proof of a click: it is an ordinary
  edit, as `set` is, and prints no key.
- **D3-P3.** **From an account** works for the first key. Every row of an `hgs`
  that knows several keys carries `key_count`, and that field is what tells the
  GUI that the `hgs` takes the new calls.
- **D3-P4.** A Replace, a Remove or a Use that names a key also carries
  `--expect`. It closes a known limit of delivery 2 for those calls.
- **D3-P5.** Any Claude profile of the computer may give a key, the native one
  included; a hidden one is accepted by its id and left out of the picker.
- **D3-P6.** `inspect --key ID` answers exactly that key.

## Calls made for the owner

Each is a choice he can overturn.

1. The key without an id in a call is the OpenCode key. It keeps every older GUI
   working with a newer `hgs`.
2. **Add key** stays in the header when keys exist, to add another.
3. A key added from an account takes the account's label as its name. A key
   without a name, among several, shows four characters of its marker.
4. A damaged file is no longer replaced by the next Add: `set` refuses and `rm`
   clears it.
5. **From an account** asks for no proof of a click: in the CLI it is an ordinary
   edit, as `set` is.
6. A Replace, a Remove or a Use that names a key also names the marker the dialog
   saw (`--expect`). This closes a known limit of delivery 2 for those calls.
7. Any Claude profile of the computer may give a key, the native one included.
8. A downgrade to an older `hgs` may cost the keys saved with several. They are
   added again.
