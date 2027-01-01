# Ask one Lead for a plan

Use this optional Linux source operator from the extracted kit. It can
start or attach one ordinary local Codex or Claude session, then return
revisions to the same session. Only the Lead receives a message. The
operator never installs the proposed team, approves a phase, runs the
proposal as code or grants the planner access to the team's workers.

Read [the operator requirements](control.md) first. Use a trusted kit,
a compatible local Zerus CLI, Python 3.11+ and working Bubblewrap.
Use a dedicated private directory for the Lead, outside every repository
and separate from the operator, config, kit and any projects. Leave its
contents alone during the exchange. This keeps files separate. The native
agent still has its ordinary OS access. Only the Python guest runs under
the SDK's confinement. Never include credentials in a request.

## Set up the Lead

[Prepare the private review](control.md#prepare-a-review) as for a team.
Choose a separate new operator path and config path. Create the Lead's
directory with mode 0700. Use the config below with the real local machine
UUID, project UUID, CLI path, Lead folder and Unix expiry. Zero expiry
intentionally refuses installation. The installed guest is always
`examples/whitewh/lead.py`. Do not add a program path. Use mode 0600
for the config and each request file. Use absolute paths without symlinks.

```json
{
  "cli": "/absolute/path/to/hgs",
  "project": "d1517168-af1d-4c84-b49b-61d543471f23",
  "expires": 0,
  "limit": 3,
  "targets": [
    {"machine":"790ecbfa-6e8d-4fb9-8c43-5c0ba86c4715","slots":[{"agent":"codex","folder":"/private/lead-folder"}]}
  ]
}
```

A limit of three allows one start or attachment and two requests. Choose
2–9 operations, up to 8 rounds. Omit `per_hour` or set it to the same
number as `limit`. The slot can pin an account, model or
an existing origin as in the team config. Check the program, account,
folder, project, expiry, budget and CLI before approving the exact
`scopeSha256`. Enrollment alone issues no session operations.

```bash
planner=examples/whitewh/planner.py
python3 -IB "$planner" plan --operator "$OPERATOR" --config "$CONFIG"
python3 -IB "$planner" install --operator "$OPERATOR" --config "$CONFIG" --scope "$REVIEWED_SHA256"
```

If installation was interrupted, use `status --operator "$OPERATOR"`.
Use `enroll` with that operator for an enrolling grant or resume an
active one. Keep the approved binaries in place.

## Request and review

In [New team](new-team.md#ask-a-lead-or-request-changes), prepare and
read the initial request. Save it privately as `$FIRST`. The operator
accepts one nonempty UTF-8 request up to 128 KiB per round. Each explicit
`run` advances the specified request for a bounded number of steps
(1–128). Reuse its exact file and round number if more steps are needed.

```bash
python3 -IB "$planner" run --operator "$OPERATOR" --round 1 --brief "$FIRST" --steps 60
python3 -IB "$planner" audit --operator "$OPERATOR"
```

The operator places `brief-1.txt` in the approved folder. The Lead
checks its digest, creates a private `proposal-1.json` there and reports
an integer through the original Zerus ticket. A result of 1 means the
Lead reports a file. The number cannot establish its contents. The
operator checks the first stable copy it captures after that reply
against the [plan format](new-team.md). No phase is approved.

* **ready** saves `$OPERATOR/plan-1.json`. Check its `proposalSha256` and
  compare the editor's provider digest with `programSha256`. Import this
  copy in New team. Review all text, dependencies, assignments and cost.
  Over-budget plans need editing before download.
* **working**, **waiting** or **unknown** may need more steps. Repeating
  the same command consults the original receipts. A missing receipt
  after an interrupted submission can stay unknown. Never trigger a
  duplicate. Inspect the Lead session for pending questions.
* **invalid** means the file failed validation. **refused** with a numeric
  result means the Lead did not report success. The next round can request
  a correction. Changes to files after a recorded decision cannot turn
  the previous round into a success. Without a result, stop and inspect.
* **occupied_proposal** or **conflicting_file** means a reserved name is
  already taken or different. Do not overwrite or import that file.
  Review the private folder and the original submission before proceeding.

For revisions choose **Request changes** in the editor. The downloaded
request includes the selected draft and your feedback. Save it privately
as `$SECOND`. Ask the same Lead and compare `plan-2.json` with the open
draft. A round number cannot be reused with changed request bytes.

```bash
python3 -IB "$planner" run --operator "$OPERATOR" --round 2 --brief "$SECOND" --steps 60
python3 -IB "$planner" audit --operator "$OPERATOR"
python3 -IB "$planner" revoke --operator "$OPERATOR"
python3 -IB "$planner" remove --operator "$OPERATOR"
```

Revocation stops new admissions. It cannot recall delivered requests or
stop the agent. Removal keeps operator receipts, plan copies and private
state, as well as the Lead's separate files. Follow [operator recovery](control.md)
for a replaced CLI or unresolved input. Keep all private material protected.
Revoke before selecting this same session as the team's Lead. Verify
its current origin again when [installing the team](new-team.md#review-and-install).
No planning grant transfers to that installation.
