import { createMemo, createSignal, onCleanup, Show } from "solid-js";
import { ACTIVITY_WINDOW_LIMIT, type ActivityBreakdown } from "../../extensions/activityBreakdown";
import { changeSnapshot, parseSnapshot, snapshotBusy, snapshotText, type Snapshot } from "../../extensions/activitySnapshot";
import { planCards } from "../../extensions/layouts";
import { tr } from "../../i18n";
import { toast } from "../../store/notices";
import { settingsAvailable } from "../../store/settings";
import { clockOf, dayMonth } from "../lib/dates";
import { Dropdown } from "../lib/Dropdown";
import { InspectorCard } from "./InspectorCard";
import { ActivityCounts } from "./RetainedCounts";
import { activitySource, RetainedActivity, type HistoryInput } from "./RetainedActivity";
import { counters, Sources, type CardInput } from "./SessionPackageCards";

function Counts(props: { value: ActivityBreakdown; saved?: boolean }) {
  const total = () => props.value.prompts + props.value.replies + props.value.tools + props.value.other;
  return <>
    <ActivityCounts value={props.value} saved={props.saved} />
    <div class="ipkg-window">{tr("Events counted in this window")} <b>{total()}</b>
      <Show when={props.value.truncated}> <span class="warn">{tr("Last %1 entries only", ACTIVITY_WINDOW_LIMIT)}</span></Show>
    </div>
  </>;
}

function Comparison(props: { saved: Snapshot }) {
  const stamp = () => new Date(props.saved.at);
  return <div class="ipkg-comparison">
    <strong>{tr("Saved on this device")}</strong>{" "}
    <time datetime={stamp().toISOString()}>{dayMonth(stamp(), true)} {clockOf(stamp(), true)}</time>
    <Counts value={props.saved} saved />
  </div>;
}

// The snapshot is independent of the selected session. Review a replacement
// against the exact saved value and current projection, including revocation.
function SnapshotAction(props: { read?: () => ActivityBreakdown | undefined }) {
  const [review, setReview] = createSignal<{ before: string; value: ActivityBreakdown | null }>();
  const locked = () => snapshotBusy() || !settingsAvailable();
  const current = () => props.read ? props.read() : null;
  const reviewing = () => review()?.before === snapshotText() && review()?.value === current();
  let active = true;
  onCleanup(() => { active = false; });
  async function submit(confirm: boolean) {
    if (!active || locked() || (confirm && !reviewing())) return;
    const value = current();
    if (value === undefined) return;
    const before = snapshotText();
    if (!confirm && before) { setReview({ before, value }); return; }
    setReview(undefined);
    if (!await changeSnapshot(before, value)) toast(tr("Saved Activity snapshot"), tr("Could not save this change."), "warn");
  }
  return <div class="ipkg-snapshot-actions">
    <Show when={reviewing()} fallback={
      <button type="button" class="btn small" disabled={locked()} onClick={() => void submit(false)}>
        {props.read ? snapshotText() ? tr("Replace snapshot…") : tr("Save snapshot") : tr("Delete snapshot…")}
      </button>
    }>
      <span>{props.read ? tr("Replace the saved counts on this device?") : tr("Delete the saved counts on this device?")}</span>
      <button type="button" class="btn small" disabled={locked()} onClick={() => setReview(undefined)}>{tr("Cancel")}</button>
      <button type="button" class="btn small danger" disabled={locked()} onClick={() => void submit(true)}>
        {props.read ? tr("Replace") : tr("Delete")}
      </button>
    </Show>
  </div>;
}

function SavedCounts() {
  const saved = createMemo(() => parseSnapshot(snapshotText()));
  return <Show when={snapshotText()}>
    <Show when={saved()} fallback={<p class="warn">{tr("Saved snapshot unavailable")}</p>}>
      {value => <Comparison saved={value()} />}
    </Show>
  </Show>;
}

export function SavedActivitySnapshot() {
  return <Show when={snapshotText()}><details class="ipkg-snapshot">
    <summary>{tr("Saved Activity snapshot")}</summary>
    <SavedCounts />
    <SnapshotAction />
  </details></Show>;
}

export function PackageActivity(props: CardInput<ActivityBreakdown> & HistoryInput) {
  const counts = counters(props);
  const choices = createMemo(() => props.sources.map(id => ({ value: id, label: id })));
  const { current, choose, history } = activitySource(props, choices, "breakdown");
  return <Show when={(counts() || history()) && current()}>{source =>
    <InspectorCard class="ipkg-activity" id="plan-package-activity" title={planCards["package-activity"].label()}
      aside={<Sources ids={history() ? [source().value] : props.sources} />}>
      <Show when={history() && choices().length > 1}>
        <Dropdown class="field ipkg-picker" aria-label={tr("Activity breakdown source")}
          value={source().value} options={choices()} onChange={choose} />
      </Show>
      <Show when={counts()} fallback={<span class="ipkg-window">{tr("No events to count in the current window.")}</span>}>
        {value => <>
          <Counts value={value()} />
          <span class="ipkg-window">{tr("Tool starts and finishes count separately.")}</span>
          <SavedCounts />
          <SnapshotAction read={counts} />
          <span class="ipkg-window">{tr("One snapshot per device. No session text or names.")}</span>
        </>}
      </Show>
      <RetainedActivity source={history()} remote={props.remote} kind="breakdown" />
    </InspectorCard>
  }</Show>;
}
