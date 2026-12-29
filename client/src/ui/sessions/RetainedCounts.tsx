import { For, Show } from "solid-js";
import type { Report } from "../../extensions/retainedActivity";
import type { ActivityBreakdown } from "../../extensions/activityBreakdown";
import { LegacyToolOutcomes } from "../../extensions/legacyToolOutcomesView";
import { tr } from "../../i18n";

export function ActivityCounts(props: { value: Omit<ActivityBreakdown, "truncated">; saved?: boolean }) {
  return <dl class="ipkg-counts ipkg-activity-counts tabular" classList={{ "ipkg-saved": props.saved }}>
    <div><dt>{tr("Prompts")}</dt><dd>{props.value.prompts}</dd></div>
    <div><dt>{tr("Replies")}</dt><dd>{props.value.replies}</dd></div>
    <div><dt>{tr("Tool events")}</dt><dd>{props.value.tools}</dd></div>
    <div><dt>{tr("Other events")}</dt><dd>{props.value.other}</dd></div>
  </dl>;
}

export function RetainedCounts(props: { totals: Report; kind: "breakdown" | "groups" }) {
  return <>
    <Show when={props.kind === "groups" && props.totals.outcomes}>{outcomes =>
      <LegacyToolOutcomes value={outcomes()} ungrouped={props.totals.ungrouped ?? 0} />
    }</Show>
    <Show when={props.kind === "groups" && !props.totals.outcomes && props.totals.groups}>{groups =>
      <dl class="ipkg-groups tabular">
        <For each={Object.entries(groups())}>{([key, count]) =>
          <div><dt><bdi>{key}</bdi></dt><dd class="ipkg-group-value">{count}</dd></div>
        }</For>
        <div><dt>{tr("Ungrouped")}</dt><dd>{props.totals.ungrouped}</dd></div>
      </dl>
    }</Show>
    <Show when={props.kind === "breakdown" && props.totals.breakdown}>{value =>
      <ActivityCounts value={value()} />
    }</Show>
    <Show when={props.totals.excluded > 0}><div class="ipkg-window">{tr("Inherited entries excluded: %1", props.totals.excluded)}</div></Show>
    <Show when={props.totals.partial}><div class="warn">
      {tr("Incomplete counts. Invalid entries: %1, too large: %2", props.totals.malformed, props.totals.oversized)}
    </div></Show>
  </>;
}
