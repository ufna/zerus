# Recover history from the retired team planner

Old Dev packages could run a second scheduler inside an extension board.
Zerus now keeps its records for review. The desktop has no planner, auto
assignment, new team handoff or status sharing action. Native Agent Teams,
project Tasks, [ordinary package boards](extension-boards.md) and their
jobs continue to operate separately.

## Read and export

Open **Settings → Extensions → More → Planner history and team handoffs**.
The list includes transfers made on this computer, including transfers
from removed packages. **Check** looks up the saved original of an unknown
transfer. It never submits it again. A missing result remains unknown.
Queued or created native work keeps its original owner. Review that work in
Tasks. Closing this page, exporting and disabling the package do not cancel it.

Choose **Export history** and a new private `.jsonl` file. Existing files
are never replaced. The export can include titles, notes, assignments,
member, team and project identifiers. Protect it like the original task data.
It omits login credentials, board tokens, private review payloads and native
work bindings. It is a reading copy. It cannot reinstall packages, restore
authority, resume a plan or recreate a missing ledger.

Read one JSON object per line. Schema 1 starts with
`{"kind":"zerus-planner-history","schema":1}`.

| Kind | Contents |
| --- | --- |
| `plan` | One validated snapshot per retained planner board, including unresolved assignments. The package ID can be null after removal. |
| `event` | One original planner command receipt in ascending revision order within that board. Revision gaps include ordinary board operations. |
| `handoff` | One public transfer record, newest first. Use `board` to match a plan even after removal. |
| `summary` | Numbers of planner boards, events and transfers. An empty export only means no retained history was found. |

The exporter opens existing SQLite files read-only, before or after migration.
It reads bounded pages and releases each cursor before writing to disk.
Each file has its own consistency check. If a checked file changes while
being read, or an installed board or witnessed transfer is missing, the
export fails. No partial archive is published. Retry with a fresh filename
after other writers settle. For damaged storage, recover the original
records from a consistent backup first.

## Compatibility and rollback

While writers are stopped, keep the package JSON, lock and checkpoint,
`extension-boards-v1` and `extension-handoffs-v1` together in a current
trusted backup. A complete loss or coordinated replacement of all records
cannot be detected locally.

On startup and package changes Zerus visits installed boards, including
disabled packages. First access also runs the check. For a schema 4 board
one transaction clears the scheduler revision and sponsor and sets schema
5. It preserves plan, cursor, journal, job state, handoff witnesses and
shared observations. Older desktops refuse that entire board, including
any ordinary rows on it. Use a current desktop to work with those rows.
Standalone boards at schemas 1 through 3 keep their formats. Rolling back
a package never downgrades its database. Existing jobs retain their normal
[settlement rules](extension-boards.md).

Do not run an old desktop against unrestored or unmigrated records.
A busy database is retried. A damaged database may still be at schema 4.
Restoring a pre-retirement backup also restores the old scheduling consent.
Open it with a current desktop first. Never lower the SQLite version by hand.

## CLI and SDK

Run `hgs extension board --describe` and inspect `teamEngine.readOnly`.
Authorized readers of an enabled historical package can use the existing
[board envelope](extension-boards.md) with `action` set to `plan`,
`journal` (start at `after: 0` and follow `next`) or `receipt` with
the original `requestId`. A historical plan may still contain the last
shared status of a specific developer attempt. It never refreshes that
observation. The plan reports `scheduled: false`. Historical assignments
do not authorize new effects.

The CLI refuses `engine` writes before forwarding, including to older
desktops. The current desktop also refuses requests from older clients.
The legacy manifest remains decodable for digest verification, inspection,
updates and rollback. New authors should use the board or workflow starter.
See the [extension host design](extension-host-design.md) for the independent
provider tests.
