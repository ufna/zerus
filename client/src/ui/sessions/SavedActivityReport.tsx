import { createSignal, Show } from "solid-js";
import { createRetainedJob, type Failure, type SavedReport } from "../../extensions/retainedJobs";
import type { RetainedSelection } from "../../extensions/retainedActivity";
import { tr } from "../../i18n";
import { RetainedCounts } from "./RetainedCounts";

function status(value: SavedReport) {
  switch (value.status) {
    case "idle": return tr("No report saved yet.");
    case "other": return value.active
      ? tr("Another report is running. Check again when it finishes.")
      : tr("A different report is saved on this computer.");
    case "running": return tr("Counting in the background");
    case "pausing": return tr("Pausing at a saved position…");
    case "complete": return tr("End of retained history");
    case "invalid": return value.reason === "retention_gap"
      ? tr("Some events were removed. Start a new report.")
      : tr("The history changed. Start a new report.");
    case "paused": {
      switch (value.reason) {
        case "requested": return tr("Paused at your request");
        case "budget": return tr("Step complete. Resume to count more events.");
        case "interrupted": return tr("Interrupted. Resume from the last saved position.");
        case "busy": return tr("The journal was busy. Resume when ready.");
        case "source_unavailable": return tr("History unavailable. Progress saved.");
      }
    }
  }
}

function failure(reason: Failure) {
  switch (reason) {
    case "busy": return tr("History is busy. Try again shortly.");
    case "unsupported": return tr("Update the local CLI to manage saved reports.");
    case "stale": return tr("The report or its source changed. Check the saved report again.");
    case "unavailable": return tr("Could not verify the result. Check the saved report before trying again.");
  }
}

type Props = { id: string; kind: "groups" | "breakdown"; selection?: RetainedSelection };

export function SavedActivityReport(props: Props) {
  const job = createRetainedJob(() => props.selection, () => props.id);
  const [replacing, confirm] = createSignal<SavedReport>();
  const reviewed = () => !!replacing() && replacing() === job.value();
  const totals = () => {
    const value = job.value();
    if (value && "rows" in value && value.status !== "invalid") return value;
  };
  const replaceable = () => {
    const value = job.value();
    return value?.status === "complete" || value?.status === "paused" || value?.status === "invalid" ||
      (value?.status === "other" && !value.active);
  };
  function replace() {
    if (!reviewed() || job.busy() || !replaceable()) return;
    confirm(undefined);
    void job.start();
  }

  return <details class="ipkg-job" onToggle={event => {
    if (!event.currentTarget.open) { confirm(undefined); job.reset(); }
  }}>
    <summary>{tr("Saved history report")}</summary>
    <p>{tr("One extension report per computer. Each run counts up to %1 entries in the background and saves its position. Resume manually.", 4096)}</p>
    <div class="ipkg-window">{tr("Source")} <bdi>{props.id}</bdi></div>
    <div aria-live="polite">
      <Show when={job.value()} fallback={
        <Show when={job.busy()}><div class="ipkg-retained-status">
          {job.working() ? tr("Counting in the background") : tr("Checking report…")}
        </div></Show>
      }>{value => <div class="ipkg-retained-status">{status(value())}</div>}</Show>
      <Show when={totals()}>{value => <>
        <RetainedCounts totals={value()} kind={props.kind} />
        <div class="ipkg-window">{tr("Entries read: %1, pages: %2", value().rows, value().pages)}</div>
      </>}</Show>
      <Show when={job.error()}>{error => <div class="warn">{failure(error())}</div>}</Show>
    </div>
    <Show when={job.error() !== "unsupported"}>
      <div class="ipkg-snapshot-actions">
        <Show when={!reviewed()} fallback={<>
          <span>{tr("Replace the saved report and its progress on this computer?")}</span>
          <button type="button" class="btn small" onClick={() => confirm(undefined)}>{tr("Cancel")}</button>
          <button type="button" class="btn small danger" onClick={replace}>{tr("Replace and start")}</button>
        </>}>
          <Show when={job.value()?.status === "running"}>
            <button type="button" class="btn small" disabled={job.busy() && !job.working()} onClick={() => void job.pause()}>{tr("Pause report")}</button>
          </Show>
          <Show when={!job.busy()}>
            <Show when={job.value()?.status === "idle"}>
              <button type="button" class="btn small primary" onClick={() => void job.start()}>{tr("Start report")}</button>
            </Show>
            <Show when={job.value()?.status === "paused"}>
              <button type="button" class="btn small primary" onClick={() => void job.resume()}>{tr("Resume report")}</button>
            </Show>
            <button type="button" class="btn small" onClick={() => void job.inspect()}>
              {job.value() ? tr("Refresh report") : tr("Check saved report")}
            </button>
            <Show when={replaceable()}>
              <button type="button" class="btn small" onClick={() => confirm(job.value())}>{tr("New report…")}</button>
            </Show>
          </Show>
        </Show>
      </div>
    </Show>
  </details>;
}
