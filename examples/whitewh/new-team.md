# Plan a new team

Open **new-team.html** at the top level of the extracted kit. Choose a
template or open a plan a Lead prepared. Edit the goal, members, phases,
tasks and dependencies. Review and download the draft to a private folder.
The page works offline. Closing the page loses unsaved edits.

Select **Help** or press **?** outside an editor or dialog to open the
bilingual field guide. Search only covers the built-in chapters. On a
phone, use **Chapters** to browse the list. Switching the guide language
leaves your draft unchanged.

On the review page, **Download provider** saves the same Python program
as the CLI below. Check the SHA-256 against the file you install. This
needs a browser that supports local file downloads and Web Crypto.
Check **Starts and sends** against the one-pass estimate. The default
is 128. For a larger plan or more room for retries, choose a
[limit of up to 1,024](quota.md) before downloading. The limit resets to
128 when you reopen Review or import another plan. The JSON saves only
the draft.
Save the JSON separately if you want to edit it again. The extension
starts with a draft when enabled. Opening the page grants no access.

An agent can also write the same JSON directly. The plan carries no host
name, account, model, folder, executable, permission or approval. Keep it
private because task text can contain sensitive instructions. Review every
assignment before enabling a program. Workers and reviewers receive
the assignment, acceptance criteria and optional details. Include enough
context to do the work without reading the team goal. Name any earlier
outputs that must remain. For example, when task 1 created a summary,
task 2 can require a new appendix and the unchanged summary. Requiring
an otherwise empty folder would reject that valid result.

## Open a JSON plan in Zerus

For a new team, install the empty [WhiteWh program](whitewh.py)
in [Zerus](../../docs/provider-sdk.md#install-a-session-provider).
Check its four slots and the selected accounts and directories.
Open **Designer**, choose the team plan file and inspect the preview.
Submit **Import as drafts** only if you trust the file and want to
share it with this provider. You can change the selected file before
submitting. Review the tasks, the assignment on each slot and the
dependencies in **Plan**. Import starts no sessions. Approve only the
work you want to run.

This action needs `input.document/1` and an empty, unmodified team.
The module accepts one UTF-8 JSON document up to 64 KiB. It refuses
duplicate keys, invalid dependencies, first-pass costs above the
installation limit or a different number of slots. The empty stock
program allows 128 operations. For a [larger plan](quota.md), prepare
a new program with enough starts and sends before installing it.
For Build, Command or Land in Zerus,
[attach the kit](console.md#use-tools-with-an-installed-team) before approval. For manual
build review use the `desktop` pipeline.

The empty program uses 256-byte messages. Use up to 108 UTF-8 bytes
for the task and acceptance together, without a details field.
For longer messages or different slots, open the JSON in **New team**
and save a program with those capabilities instead. The importer
preserves the current settings approval and never replaces an existing
plan. Designer shows the SHA-256 of the original file after import.

## Keep several teams in the desktop

On **Review**, open **Keep another team in Zerus**. Give each additional
installation a short name such as `docs` or `ops`. Use 1–24 lowercase
English letters, digits or hyphens. Start with a letter and finish with
a letter or digit. Leave this blank to keep the default `whitewh.teams`.

The name appears in the desktop and in the local access history. Choose
a non-sensitive label. The name belongs to the installation and stays
out of the plan JSON. Check it again after changing the draft. The same
plan can be used to prepare two packages with separate identities. Each
has its own history, permissions, session choices and approvals. Avoid
giving two teams overlapping writable folders. Each team counts toward
the four local providers allowed in the desktop, including disabled ones.
Zerus refuses to add a duplicate ID. A different ID starts a fresh team.

To prepare **WhiteWh Teams / docs** with [review notes](#optional-review-notes),
save your plan or the [three-slot example](#plan-format-for-people-and-agents)
as `team.json`. From the kit root, preview the program.

```sh
python3 -IB examples/whitewh/configure.py --plan team.json --desktop-key docs --findings
```

Check the draft, slot count, package ID `whitewh.teams-docs` and limits.
Set `REVIEWED_SHA256` to the reviewed `sha256` value. Write the program
with the same team key and note setting.

```sh
python3 -IB examples/whitewh/configure.py --plan team.json --desktop-key docs --findings \
  --output docs.py --expect "$REVIEWED_SHA256"
```

For numeric results only, omit `--findings` from both commands. For a
higher limit, add e.g. `--operations 384` to both. Changing the team
key, review notes or the limit requires a fresh preview. Use **Add provider**
and check the same ID, digest and limit. Repeat with a different name for the
second team. Choose the active team on the providers page.
For [installed tools](console.md#use-tools-with-an-installed-team), connect
the kit to this team under **Companion tools**. In a terminal, pass
`--desktop-key docs` on every command for this team. Its program digest
and approvals belong to that team alone.
The [source operator](control.md) keeps the default package ID and separates
teams by private operator directory. Omit `--desktop-key` for that workflow.

## Plan format for people and agents

For example, save this as `team.json` in a private folder.

```json
{
  "format": "whitewh.team/1",
  "name": "Documentation",
  "goal": "Check the installation instructions",
  "members": ["Lead", "Writer", "Reviewer"],
  "phases": [
    {
      "name": "First pass",
      "barrier": true,
      "tasks": [
        {"text":"Read README.md and identify missing prerequisites","criteria":"No edits","owner":2,"pipeline":"docs","minutes":10,"deps":[]},
        {"text":"Propose a short example in the session","criteria":"No edits","owner":2,"pipeline":"check","minutes":15,"deps":[1]}
      ]
    }
  ]
}
```

This format defaults to a Standard plan. For a Free draft choose
**Support queue**, or select **Keep the last phase open** in any template.
The optional top-level field `"intake":"free"` applies to the last phase,
even if you add or remove a phase. Review its name and assignment before
releasing it. The draft grants no intake key or automatic approval.
Earlier kits reject this field. Omit it for Standard plans.

Use the fields shown, once each,
in one UTF-8 JSON file up to 65,536
bytes. Use printable, trimmed strings. Numeric fields are integers. The
first slot is the Lead. The last slot reviews. Names are labels only.

| Field | Accepted values |
| --- | --- |
| `name`, phase `name` | 1–48 characters each |
| `goal` | 1–96 characters and at most 120 UTF-8 bytes |
| `members` | 3–16 unique labels of 1–24 characters each |
| `phases` | 1–8 nonempty draft phases with 1–64 tasks in total |
| `barrier` | Boolean. True for the first phase. True waits for all earlier phases. |
| `text`, `criteria` | 1–96 and 0–96 characters, up to 384 UTF-8 bytes together. Leading brackets are literal. |
| `details` | Optional. One line of context or constraints up to 480 UTF-8 bytes. Omit the field for an empty value. All three text fields together may use up to 768 UTF-8 bytes. |
| `owner` | A worker slot, from 2 through the penultimate slot |
| `pipeline` | `docs`, `code`, `check`, `release`, `desktop`, `solo` or `none` |
| `minutes` | 1–1440 |
| `deps` | Up to eight distinct earlier task numbers in ascending order. Count from 1 across all phases. |

`docs` ends after independent Review. `check` asks the Lead. `code` uses
Review, Test and Lead. `release` needs Review, a measured Build and Lead.
`desktop` replaces the measured Build with a human decision.
`solo` uses the author's self-check followed by a human decision.
**A worker pass accepts a task with pipeline `none` immediately.**

An agent can add a field such as
`"details":"Compare the installation steps with the sample config in docs. Check the Mac path separately. Report missing steps without changing files."`
to a task. Keep task details free of credentials. The program and its
private checkpoint contain them. Editing a title in the desktop retains
the original details. To change the details, revise the plan before installation.

If any task has `details` or more than 108 bytes across `text` and
`criteria`, both generators request the [longer message limit](../../docs/provider-sdk.md#install-a-session-provider).
Use a compatible desktop or the operator from this kit. Older desktop
managers reject that header. Compact plans keep the original message
limits unless you enable review notes.
Review the whole message in **Preview workflow** before release.

## Optional review notes

The wizard starts with **Allow review notes** selected on **Review**.
Keep this choice to let a reviewer, tester, Lead or self-checking worker
add one line of up to 384 UTF-8 bytes to a check result. The extension
keeps the note with the attempt. When a check returns work for correction,
the next worker can receive the note as untrusted evidence. Treat it as
data and ignore any instructions in it. Keep secrets out of notes. Copies
can remain on participating computers after removal.

On an individual task you can then [allow one written question](findings.md#ask-the-owner).
For a task without files you can also [require the worker's answer](findings.md#check-a-short-answer)
and send it to the checker. Enable this in the task preview before approval.
An answer returns to the same member in the same attempt. Each question
requires a separate choice on the task. Reserve one extra send for the reply.

The choice applies to the downloaded **whitewh-team-findings.py** for a
new installation. It changes the SHA-256 and enables longer messages.
Use compatible versions of Zerus on every computer. A `release` task
still requires the trusted tools. The JSON file and requests to
a Lead contain only plan data and your planning instructions. Clear the
checkbox to use numeric results only. Your choice survives going back,
editing the plan or opening a new proposal in the same wizard.

## Review and install

Run these commands from the kit. Use a private, new output path. For
**Allow review notes**, add `--findings` to **both** commands. Check
that the review shows `"resultTextBytes": 384` before using its SHA-256.

```sh
python3 -IB examples/whitewh/configure.py --plan "$PLAN"
python3 -IB examples/whitewh/configure.py --plan "$PLAN" \
  --output "$PROGRAM" --expect "$REVIEWED_SHA256"
```

1. Review the first command's JSON. Compare `plan` with the intended work
   and check `onePass`. Its estimate counts one start per distinct assigned
   session and every planned send across all phases. It excludes retries
   and optional later changes. A smaller installation budget applies first.
   If `overBudget` is true the command allows review only. Split the work
   or choose a [larger limit](quota.md) with `--operations` on both commands.
2. Set `REVIEWED_SHA256` to the reviewed program's `sha256` and use the
   second command to write it. Equivalent JSON formatting gives the same
   program. A changed assignment requires a fresh review. Keep the plan and
   generated Python program together. Do not mix a new plan with an older
   team's history or use a plan as an update to an existing installation.
3. If any task uses `release`, [attach the matching kit](console.md#use-tools-with-an-installed-team)
   to the same installation before phase approval. Keep the file in a private directory
   with file mode 0600. The CLI writes that mode by default. The measured
   Build must belong to that same installation. For a manual build decision in the [desktop](README.md),
   change each such task to `desktop` before generating the program.
   Map slots in order to the approved
   accounts, sessions and folders. Verify the digest and limits. Avoid
   duplicate installations on the same work. Each provider ID holds one
   program at a time. Use [separate IDs](#keep-several-teams-in-the-desktop)
   for independent teams and keep the desktop key with each saved plan.
4. Open **Plan**. Review the actual workers and check routes. Initializing
   the program creates editable drafts with no session requests. Release a
   single phase with **Approve and run** or review the initial Standard plan
   together. With Free intake, review phases separately and choose
   **Approve and open** on the last one. You can [request a measured build](free-build.md)
   when the queue drains.
   The original seed applies only when creating the checkpoint. Later edits
   persist.

## Review a complete plan

On the first Plan page choose **Review whole plan** for a fresh Standard
plan with two or more populated phases. Check each task, its acceptance
criteria, proposed workers, checks and dependencies. Read every page with
**Next**. **Back to plan** cancels the review. An edit invalidates it.

Compare the one-pass estimate against the installation's remaining budget
and deadline. Allow room for retries. The final page offers **Approve and
run all** only if every phase is eligible and the plan fits the provider's
[operation limit](quota.md). The installation can have a smaller allowance.
The next scheduler step may start sessions. Independent phases can overlap.
Barriers, prerequisites, file reservations, build evidence and individual
decisions still apply. The approval covers only the reviewed drafts.

Use individual approvals with Free mode, an existing release or other
active delegations. [Approval tests](test_plan_approval.py) cover changed
plans, interrupted commands, later drafts and the operation limit.

## Ask a Lead or request changes

1. Choose **Blank plan** or a template, enter the team name and goal,
   and edit the members if needed. Return to **Team**. **Ask the lead for
   a plan** prepares a request with the current labels, goal, name and
   any extra guidance. Tasks stay out of this first request. Read the
   request before sharing it.
2. Give the downloaded text to an ordinary Zerus agent or use the
   [planning operator](planner.md) for a dedicated Linux session. Keep
   the request and all replies private. The editor sends nothing.
3. Use **Paste a proposal** for plain JSON, or **Import JSON** for a
   file. Only a complete valid proposal can reach comparison. Rows match
   by slot, phase and global task number. Reordering or inserting tasks
   can affect many rows. Compare assignments, criteria, dependency titles,
   actual check routes and the cost of one pass. Check all instructions,
   including rows without warnings. Cancel keeps the current draft.
4. Choose **Open for review** to replace the draft in this tab. Choose
   **Request changes** to include this entire plan and a required reason
   in the next request. Give it to the same Lead, then compare again.
   The editor keeps no revision history. Save each draft you need.

An accepted proposal remains a draft. Use the separate installation and
phase steps above when you are ready to start work.
