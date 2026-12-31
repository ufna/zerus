# Keep writers apart

Open a **draft** task and choose **Task settings → Set output lock**.
One entry replaces the entire declaration. Review the **Output** row and
any advisory or shared outputs before approving the phase.

| Input | Effect |
|---|---|
| `guide` | Keeps the original exact label. Two tasks using `guide` take turns. |
| `paths src/api,docs/schema.md` | Claims the API module and the schema file together. |
| `paths src/api/input.rs,src/apis/index.rs` | Waits for the preceding module because of `src/api/input.rs`. The spelling `src/apis` alone is independent. |
| `paths client/src,Makefile` | Warns about the broad area. Only `Makefile` holds another task. |
| `paths lore:docs,docs/index.md` | Declares the exact area name `lore:docs` and the file. |
| `exact paths example` | Uses the literal legacy label `paths example`. |
| `-` | Clears all declarations on this task. |

Use the `paths ` prefix on **both** tasks for module containment. Two
path lists overlap if a protected entry in one equals or contains a
protected entry in the other, in either direction. A legacy label can
match an identical protected entry but never expands to descendants.
Previously saved labels keep their original interpretation, even if they
start with `paths `. Prefix a new literal label with `exact ` to escape
`paths `, `exact ` or `-`.

## What waits

The settings page lists other unfinished tasks sharing outputs. Add
dependencies to fix the order or require a predecessor's accepted work.
Otherwise the first eligible writer takes the outputs. A queued task
waiting for its member takes nothing. For example, **Output held by #3 /
src/api** means task 3 must finish before this writer can start.
Independent work can still run when slots and gates allow.

A Work reservation protects all its outputs together through checks,
waits, holds, corrections and manual retries until acceptance. An
unresolved session start also temporarily reserves the outputs. A task
parked or held before its first Work reservation holds none. Output
declarations stay fixed after approval. Saving and applying a phase
template copies them to the new draft.

## Names and limits

- The whole field allows 96 characters, including `paths `. List one to
  eight distinct case-sensitive names separated by commas without spaces.
  Use canonical relative paths with `/` between components. Components
  accept ASCII letters, digits and `_.@+-`. A component cannot end in a
  dot or name `.git`. Omit trailing slashes. The special `lore:AREA`
  accepts an alphanumeric first character followed by letters, digits,
  underscores or hyphens.
- The root `.` and top-level folder names such as `src` are advisory.
  So are folder names directly under `client`, `crates`, `mobile`,
  `packaging`, `services` or `tray`. A name with an extension counts as a
  file. A leading dot alone does not count as an extension. Known
  extensionless root files are `AUTHORS`, `COPYING`, `Containerfile`,
  `DEV_VERSION`, `Dockerfile`, `LICENSE`, `Makefile`, `VERSION` and `hgs`.
  Use an exact label on both tasks for other ambiguous root files.
- These are scheduling declarations within one team. The provider never
  resolves filesystem aliases, restricts writes or expands an approved
  build scope. Keep actual file instructions in the assignment. Review
  changes and arrange any necessary transfer between working folders.
- Using path mode marks the checkpoint as 501 or 502. Use the matching
  provider and companions. Clearing a declaration keeps this compatibility
  guard in place.
