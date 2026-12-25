import { Show } from "solid-js";
import { createRetainedReport, type RetainedSelection } from "../../extensions/retainedActivity";
import { RetainedCounts } from "./RetainedCounts";
import { SavedActivityReport } from "./SavedActivityReport";
import { tr } from "../../i18n";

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
          <RetainedCounts totals={totals()} kind={props.kind} />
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
    <SavedActivityReport id={props.id} selection={props.selection} kind={props.kind} />
  </Show>;
}
