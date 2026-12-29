# Activity extensions

## Show a session widget

A [session widget](extension-author.md#design-a-session-widget) can show
counts and percentages in the inspector, a session tab or both. Its
`activity.counts/1` query uses the current Activity window. The inspector
shows the first row of the selected view and the tab shows every row.
The package's local command cycles through its views. A percentage with
no qualifying events has no value.

Retained and saved reports below apply to Activity breakdown and Activity
groups. A widget render grant never authorizes a history read.

## Read a report

Open **Plan & agents** and choose the package in **Activity breakdown**
or **Activity groups**. The report follows the package identity even if
the list changes order. A package that supplies both projections shares
one saved checkpoint across its two cards. Each card can select a
different package.

| Source | When it reads | Coverage |
|---|---|---|
| Current window | Reuses the loaded Activity projection | Up to the last 256 positions. A shorter or empty window says nothing about older records. |
| Retained Activity | **Count history**, then **Continue counting** | Up to eight pages of 128 rows per click. Temporary counts disappear on reset, source change or unmount. |
| Saved history report | **Check saved report**, then **Start report** or **Resume report** | Check reads metadata only. Each batch admits up to 32 pages of 128 rows with a five-second budget checked between pages. |

Both history controls work on a verified local session even when the
current window is empty. On a remote session, open Zerus on the owning
computer to count retained history. The viewing computer never submits
the local journal request for a remote selection.

To compare two packages, start the first report, wait for the batch to
settle or pause it, then choose the second package and start its report.
After a restart, select the same package and run and check the report
again. The owner looks up the exact session, run, conversation and
manifest fingerprint. A new package version has a different fingerprint.
Changing the selection drops the old view. It never schedules a resume.

The desktop owner keeps 16 independent reports and can continue a
matching older report in place. At capacity, starting another report
requires explicit review of a replacement. A stale review cannot replace
a newer result. See the [control protocol](analytics.md#desktop-report-controls).
Reports pin their upper bound. New events need a fresh report. A
retention gap or source change detected on continuation invalidates the
partial totals. Reaching the end covers only the retained range.

## Count tool failures

The [legacy tool outcomes example](../crates/extension-contract/examples/tool-outcomes.json)
uses `activity.groups/1` with `display: "percentage"`. It requires
Inspector API 1.3 or later and `activity.groups.render/1`. The two
singleton groups select `PostToolUse` and `PostToolUseFailure`. The host
recognizes the event kinds independently of group IDs and order.

The host computes `100 × failures / (successes + failures)` from the
accumulated counts for each source and rounds to one decimal place.
Seven successes and two failures give 22.2%. With no outcomes the card
shows **No data**. Other eligible events do not change the denominator.
History counts show inherited entries and skipped malformed or oversized
rows separately. A rate with skipped records describes the counted
outcomes only. No package code runs or receives event text.

## Ownership and shutdown

| Surface | Owner and behavior on disable |
|---|---|
| [Reply previews](../client/src/extensions/activity.ts) | The built-in `activity.reply-media` processor sees projected mounted reply text. Disabling it retires previews and prevents new media scans. The message remains visible. |
| [Tool previews](../client/src/extensions/activityHistory.ts) | The built-in `activity.tool-media` processor sees eligible tool output in bounded pages. Disabling it cancels queued projections and previews. Neither media processor asks for older rows. |
| [Inspector](../client/src/ui/sessions/Inspector.tsx) | Enabled package contributions share one host histogram. Removing the last consumer stops scanning. Grant, session and source changes invalidate outstanding results. |
| [Retained counts](../client/src/extensions/retainedActivity.ts) and [saved reports](../client/src/extensions/retainedJobs.ts) | The selected package authorizes a projection of counters only. Disabling it removes the controls, clears the view and stops status sampling. Explicit start or resume permits at most 16 status samples with one in flight. |
| [Desktop bridge](../client/src-tauri/src/settings/extension_packages/retained.rs) | One reader and one separate control request can run. Contention returns busy. No idle polling or pending work queue. |
| [Journal](../src/state/activity_pages.rs) and [worker](../src/state/activity_pages/summary/job.rs) | The owner verifies identity, enforces page budgets, saves totals and guards the single worker lease. Inspection and pause never scan events. A lost worker leaves only the last committed page available for explicit recovery. |

The bridge checks the enabled package, revision and digest before and
after a read. During an active data command it samples the local package
checkpoint every 100 ms. A changed revision or unverifiable checkpoint
requests cancellation of the local CLI child, including when another
process changed the package list. This includes unrelated package edits.
Cancellation is cooperative with the process runner. A page may commit
before cancellation takes effect. No stale result is returned to the
card. Closing the card alone does not revoke the grant or pause a batch.

The timeline, live subscription, history paging, search index, media
file access, session controls and journal retention remain host features.
Their work can continue without an inspector package. Daily Analytics
reports have [separate switches](extensions.md). Neither the desktop
report API nor the media processors provide a remote job queue, arbitrary
formulas, a raw journal subscription or an always-on package worker.
