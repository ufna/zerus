import { For, Show } from "solid-js";
import { createRetainedReport, type RetainedSelection } from "../../extensions/retainedActivity";
import type { ActivityBreakdown } from "../../extensions/activityBreakdown";
import { tr } from "../../i18n";

export function ActivityCounts(props: { value: Omit<ActivityBreakdown, "truncated">; saved?: boolean }) {
  return <dl class="ipkg-counts ipkg-activity-counts tabular" classList={{ "ipkg-saved": props.saved }}>
    <div><dt>{tr("Prompts")}</dt><dd>{props.value.prompts}</dd></div>
    <div><dt>{tr("Replies")}</dt><dd>{props.value.replies}</dd></div>
    <div><dt>{tr("Tool events")}</dt><dd>{props.value.tools}</dd></div>
    <div><dt>{tr("Other events")}</dt><dd>{props.value.other}</dd></div>
  </dl>;
}

export type HistoryInput = { selection?: RetainedSelection };

// The report and its position live only in this card. Opening it is free.
export function RetainedActivity(props: HistoryInput & { id: string; kind: "groups" | "breakdown" }) {
  const report = createRetainedReport(() => props.selection, () => props.id);
  const failure = () => {
    switch (report.error()) {
      case "busy": return tr("History is busy. Try again shortly.");
      case "unsupported": return tr("Update the local CLI to count retained events.");
      case "stale": return tr("The extension changed. Refresh Extensions and start again.");
      case "unavailable": return tr("Could not verify the local history. Start again.");
    }
  };
  return <Show when={report.available()}>
    <details class="ipkg-retained">
      <summary>{tr("Retained Activity")}</summary>
      <p>{tr("Count events stored on this computer, including earlier conversations kept after Clear. Each step reads up to %1 entries.", 1024)}</p>
      <div class="ipkg-window">{tr("Source")} <bdi>{props.id}</bdi></div>
      <div aria-live="polite" aria-busy={report.busy()}>
        <Show when={report.totals()}>{totals => <>
          <div class="ipkg-retained-status">
            {report.more() ? tr("Entries read so far: %1", totals().rows) : tr("End of history. Entries read: %1", totals().rows)}
          </div>
          <Show when={props.kind === "groups" && totals().groups}>{groups =>
            <dl class="ipkg-groups tabular">
              <For each={Object.entries(groups())}>{([key, count]) =>
                <div><dt><bdi>{key}</bdi></dt><dd class="ipkg-group-value">{count}</dd></div>
              }</For>
              <div><dt>{tr("Ungrouped")}</dt><dd>{totals().ungrouped}</dd></div>
            </dl>
          }</Show>
          <Show when={props.kind === "breakdown" && totals().breakdown}>{value =>
            <ActivityCounts value={value()} />
          }</Show>
          <Show when={totals().excluded > 0}><div class="ipkg-window">{tr("Inherited entries excluded: %1", totals().excluded)}</div></Show>
          <Show when={totals().partial}><div class="warn">
            {tr("Incomplete counts. Invalid entries: %1, too large: %2", totals().malformed, totals().oversized)}
          </div></Show>
        </>}</Show>
        <Show when={failure()}>{message => <div class="warn">{message()}</div>}</Show>
      </div>
      <div class="ipkg-snapshot-actions">
        <Show when={(!report.totals() || report.more()) && report.error() !== "unsupported"}>
          <button type="button" class="btn small" disabled={report.busy()} onClick={() => void report.read()}>
            {report.busy() ? tr("Counting…") : report.more() ? tr("Continue counting") : tr("Count history")}
          </button>
        </Show>
        <Show when={report.totals() || report.busy()}>
          <button type="button" class="btn small" onClick={report.reset}>{tr("Reset counts")}</button>
        </Show>
      </div>
    </details>
  </Show>;
}
