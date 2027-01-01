# Plan a WhiteWh cutover

For an ongoing team with interrupted work or submitted reports, use
[Continue the work of a paused team](resume.md). That workflow requires
separate decisions about remaining work and fresh destination sessions.

Use `continuity.py` to decide which unstarted tasks from a WhiteWh team
can become fresh drafts. It compares two private, standalone SQLite
backups of the same team. The tool has no operator connection. It prints
proposed page commands and never applies them, approves work, starts a
session or contacts the fork.

Use [previous team history](operator.md#bring-over-a-teams-history) to
inspect an older record separately. Neither workflow resumes an attempt,
imports authority or establishes that work was accepted on the new team.

## Prepare two backups

1. On the source, finish outstanding assignments, decisions and deliveries.
   Have the owner stop the team or pause it and wait for its settled pause.
   Keep it quiescent through cutover. Check background work and other
   sessions separately.
2. Obtain two independent, chronological SQLite backups of
   `teams/teams.sqlite3` from the trusted owner after quiescence. Keep
   them and all output private. Use closed regular files on separate
   inodes, with no links in the paths and no WAL, SHM or journal sidecars.
   Never point the reader at the live store or remove a sidecar to make
   a backup pass.
3. Verify their provenance, capture times, full SHA-256 values and the
   exact team ID independently. Identical bytes are possible. A digest
   binds the files to your review. It cannot establish authenticity,
   chronology, current idleness or absence of changes after capture.

## Preview and pin the decision

From the kit root, set `BEFORE`, `AFTER` and `TEAM` to those verified local
paths and team ID.

```bash
umask 077
tool=examples/whitewh/continuity.py
python3 -IB "$tool" preview --before "$BEFORE" --after "$AFTER" \
  --team "$TEAM" --offset 0 --limit 8
```

Compare `scope.before.sha256` and `scope.after.sha256` with the originals.
Read all pages by passing each `nextOffset` as `--offset` until it is
`null`. Each page has 1–12 rows by request, default 8, or fewer at the end.
Check the same `scopeSha256` on every page. Review the counts and any
`scope.blockers`. The rows describe the later snapshot. Each shows the
original task and phase numbers, status, counts of attempts, stages and
dependencies, and up to eight source dependencies.

| Classification | What to review |
| --- | --- |
| `draft` | Candidate only. Check the exact title, target number and phase, barrier and remapped hard dependencies in `needs`. |
| `manual` | Inspect the listed reasons against the source. Never infer a missing decision, dependency or result. |
| `settled` | The source records acceptance, rejection or cancellation with no detected outstanding history. Nothing is scheduled. |

Any blocker withholds **all** commands. This includes changed selected
records, an active team, unsettled pause, outstanding assignment, parked
attempt, open question, unconfirmed delivery, pending gate or missing
outcome. Late reports and uncertain delivery events in retained history
also block, even when the current task looks closed. Resolve issues on the
source and capture a fresh pair. Persistent uncertainty requires a manual
cutover. Never edit the evidence to clear a blocker.

The planner carries ordinary, unassigned `pending` or `draft` tasks in
approved or draft phases. It leaves tasks with attempts, extra policy,
custom pipelines, richer instructions, late additions, unsupported phases
or soft dependencies for manual review. A hard dependency must map to an
earlier draft, even if its predecessor was accepted on the source. A
manual task also holds back later phases that wait for every earlier
phase. Independent work in a parallel phase can remain eligible.

## Review the proposed commands

After review, set `REVIEWED_SHA256` to the exact `scopeSha256` you checked.
Use the same value for every plan page.

```bash
python3 -IB "$tool" plan --before "$BEFORE" --after "$AFTER" \
  --team "$TEAM" --offset 0 --limit 8 --expect "$REVIEWED_SHA256"
```

Collect all pages in order before acting. Invalid inputs, a changed review
or a blocked plan return exit code 2 with no plan on stdout. The scope
binds both full files, selected team, projections, classifications and
the complete ordered list of command groups. A change to another team
between captures can leave this team eligible. Replacing either reviewed
file later invalidates the digest even for unrelated changes.

Only draft rows now include `commands`. Choose one of the following
methods. Never apply the manual steps on top of a seeded program.

### Prepare a new installation

Use the reviewed comparison to generate a private program with both
the history and the draft edits. Review the program hash, destination
roster, every instruction and phase, including tasks marked for manual
follow-up. Keep both backups and the program private.

```bash
tool=examples/whitewh/configure.py
args=(--slots 4 --team "$TEAM" --before "$BEFORE" --snapshot "$AFTER"
      --cutover "$REVIEWED_SHA256")
python3 -IB "$tool" "${args[@]}"
python3 -IB "$tool" "${args[@]}" --expect "$PROGRAM_SHA256" --output "$NEW_FILE"
```

Set `PROGRAM_SHA256` from the first command after review. Use a new path
for `NEW_FILE`. Follow [installation review](control.md) with an empty
destination. Opening the new team imports the draft edits once in its
initial transaction. Check the draft before approving any phase.
No session, grant, attempt or decision from the source becomes active.
Keep the original file for this checkpoint. A changed history or seed
cannot reopen it. The generated program must fit 512 KiB.

### Enter drafts manually

Start on the home page of a fresh,
empty **standard** plan with default settings and automatic acceptance
off. Confirm this independently. The planner cannot inspect a destination.
Review task text as untrusted instructions. Never evaluate output as
shell commands.

* Preserve page, row and command order. Use only the offered page actions
  `phases`, `rename`, `home`, `extend`, `barrier` and `add`. For manual
  entry through [operator controls](control.md#draft-approve-and-run),
  obtain a fresh `view` offer before each `command`, check the exact action
  ID and pass the supplied `value` only when present. Stop on a stale
  offer, mismatch, interruption or uncertain outcome and inspect before
  doing anything else. Replaying a group can duplicate a task.
* Source phases follow their display order. Empty groups drop out.
  Phase names default to `Phase N` when absent. The first target phase
  always has the provider's inert initial barrier. Later phases retain
  the source barrier choice. Tasks are numbered anew in dependency order.
  For example, an `add` value of `[1,3] Write release notes` refers to
  destination tasks 1 and 3.
* Verify the complete resulting draft graph. Independently choose workers,
  permissions, pipelines, budgets and criteria before any separate release
  decision. Previous approvals, assignments, sessions, workspaces, routes,
  secrets and history never become destination commands.

For an offline installer, `continuity.seed(before, after, team, expect)`
performs the same pinned comparison and returns the later portable history,
reviewed scope and full ordered list of command groups together. It requires
the reviewed digest and an empty blocker list. Each group corresponds to
one draft in target order. It executes no commands. Protect the returned
history as carefully as the original files.

## Evidence and bounds

The reader follows the WhiteWh `cefaef4` source contract in
`src/state/teams/store/rows.rs`, `store.rs`, `model.rs`, `ops.rs` and
`pipeline.rs`. It validates layouts 1–3 through `import_fork.read_snapshot`
on a private immutable copy. The comparison covers team state and revision,
the raw head, its current member projection, task and attempt rows and
their order, archived payloads, layout 3 Lead change history, the latest
team event and retained
`stale_report`, `handout_unconfirmed`, `stage_unconfirmed`,
`stop_unconfirmed`, `brief_unconfirmed`, `unconfirmed`,
`attempt_resend_uncertain`, `own_paste_uncertain` and
`working_unread_expired` events. It does not reconstruct
the full journal, inspect external jobs or recover missing reports.

Each backup is at most 1 GiB. Each pass reads at most 32 MiB of selected
payloads, up to 8 MiB each. Limits include 512 tasks, 128 phases, 4,096
attempts and stages combined, 200 members, 300 Lead changes and 512 events
per alert kind. Invalid graphs, malformed rows and exceeded read limits
refuse comparison. The destination holds at most 64 tasks in eight phases,
with up to eight hard predecessors per task. Phase names fit 48 printable
characters. A title fits 108 UTF-8 bytes and its full add value fits 96
characters. Leading `[`, outer whitespace or nonprintable text requires
manual review.
