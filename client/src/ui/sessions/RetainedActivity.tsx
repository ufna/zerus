import { createMemo, createSignal, Show } from "solid-js";
import {
  createRetainedReport, createRetainedSource, type RetainedSelection, type RetainedSource,
} from "../../extensions/retainedActivity";
import { RetainedCounts } from "./RetainedCounts";
import { SavedActivityReport } from "./SavedActivityReport";
import { tr } from "../../i18n";

export type HistoryInput = { selection?: RetainedSelection; remote?: boolean };
type Kind = "groups" | "breakdown";

// Keep the initial or explicitly chosen package across reorder and temporary
// revocation. A fallback is useful while that package is unavailable, but
// must never inherit its report, in-flight responses or confirmation.
export function activitySource<T extends { value: string }>(
  props: HistoryInput, choices: () => readonly T[], kind: Kind,
) {
  const [picked, choose] = createSignal<string>();
  const first = createMemo<string | undefined>(previous => previous ?? choices().at(0)?.value);
  const current = createMemo<T | undefined>(previous => {
    const list = choices();
    const preferred = picked() ?? first();
    return list.find(item => item.value === preferred) ?? list.find(item => item.value === previous?.value) ?? list.at(0);
  });
  const target = createRetainedSource(
    () => current() && !props.remote ? props.selection : undefined,
    () => current()?.value ?? "",
  );
  const history = () => {
    const source = target();
    return source?.[kind] ? source : undefined;
  };
  return { current, choose, history };
}

export function RetainedActivity(props: { source?: RetainedSource; kind: Kind; remote?: boolean }) {
  // Key the entire interaction by its verified identity, including package
  // digest and revision. Detached controls cannot act on a different source.
  return <Show when={props.source} keyed fallback={
    <Show when={props.remote}><p class="ipkg-window">
      {tr("To count retained history, open this session in Zerus on the computer where it runs.")}
    </p></Show>
  }>{source => <HistoryControls selection={source.selection} id={source.id} kind={props.kind} />}</Show>;
}

// The report and its position live only in this card. Opening it is free.
function HistoryControls(props: { selection: RetainedSelection; id: string; kind: Kind }) {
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
