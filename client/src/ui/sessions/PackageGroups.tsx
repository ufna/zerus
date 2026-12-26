import { createMemo, For, Show } from "solid-js";
import { ACTIVITY_WINDOW_LIMIT, type ActivityHistogram } from "../../extensions/activityBreakdown";
import { validActivityRules } from "../../extensions/activityRules";
import { activityDisplayNames, toolFailureExplanation } from "../../extensions/inspectorSlots";
import { planCards } from "../../extensions/layouts";
import { activePackages } from "../../extensions/packages";
import { tr, uiLanguage } from "../../i18n";
import { Dropdown } from "../lib/Dropdown";
import { InspectorCard } from "./InspectorCard";
import { activitySource, RetainedActivity, type HistoryInput } from "./RetainedActivity";
import { counters, Sources, type CardInput } from "./SessionPackageCards";

// Only the two host-defined outcomes participate. Never infer their meaning
// from author-defined group names, ordering, or retained history counts.
function ToolOutcomes(props: { histogram: ActivityHistogram }) {
  const successful = () => props.histogram.byKind.get("PostToolUse") ?? 0;
  const failed = () => props.histogram.byKind.get("PostToolUseFailure") ?? 0;
  const percent = createMemo(() => new Intl.NumberFormat(uiLanguage(), {
    style: "percent", minimumFractionDigits: 1, maximumFractionDigits: 1,
  }));
  const rate = () => {
    const total = successful() + failed();
    return total ? percent().format(Math.round(failed() * 1000 / total) / 1000) : tr("Unavailable");
  };
  return <dl class="ipkg-counts ipkg-outcomes tabular">
    <div><dt>{tr(activityDisplayNames.percentage)}</dt><dd>{rate()}</dd></div>
    <div><dt>{tr("Successful tool calls")}</dt><dd>{successful()}</dd></div>
    <div><dt>{tr("Failed tool calls")}</dt><dd>{failed()}</dd></div>
  </dl>;
}

// Each package defines its own partition. Never merge equally named groups
// from different packages or add their totals together.
export function PackageGroups(props: CardInput<ActivityHistogram> & HistoryInput) {
  const counts = counters(props);
  const choices = createMemo(() => activePackages().flatMap(manifest => {
    if (!props.sources.includes(manifest.id)) return [];
    for (const c of manifest.contributes) {
      if (c.slot === "session.inspector/1" && c.query === "activity.groups/1" &&
          c.scope === "selection" && validActivityRules(c.rules)) {
        return [{ value: manifest.id, label: manifest.id, rules: c.rules }];
      }
    }
    return [];
  }));
  const { current, choose, history } = activitySource(props, choices, "groups");
  const rate = () => current()?.rules.display === "percentage";
  const live = () => (counts()?.total || rate()) ? counts() : undefined;
  const available = () => live() || history() ||
    (counts() && choices().some(c => c.rules.display === "percentage"));

  const groupCount = (kinds: string[]) => kinds.reduce((n, kind) => n + (counts()?.byKind.get(kind) ?? 0), 0);
  const matched = createMemo(() => current()?.rules.groups.reduce((n, group) => n + groupCount(group.kinds), 0));

  return <Show when={available() && current()}>{source =>
    <InspectorCard id="plan-package-groups" title={planCards["package-groups"].label()}
      aside={<Sources ids={[source().value]} />}>
      <Show when={choices().length > 1}>
        <Dropdown class="field ipkg-picker" aria-label={tr("Activity group source")}
          value={source().value} options={choices()} onChange={choose} />
      </Show>
      <Show when={live()} fallback={<span class="ipkg-window">{tr("No events to count in the current window.")}</span>}>
        {histogram => <>
          <Show when={rate()} fallback={<dl class="ipkg-groups tabular">
            <For each={source().rules.groups}>{group => {
              const count = createMemo(() => groupCount(group.kinds));
              return <div>
                <dt><bdi>{group.id}</bdi></dt>
                <dd>
                  <Show when={source().rules.display === "bars"}>
                    <progress value={count()} max={histogram().total} aria-label={group.id} />
                  </Show>
                  <span class="ipkg-group-value">{count()}</span>
                </dd>
              </div>;
            }}</For>
          </dl>}>
            <ToolOutcomes histogram={histogram()} />
          </Show>
          <div class="ipkg-window">{tr("Matched %1 of %2 events in this window", matched() ?? 0, histogram().total)}
            <Show when={histogram().truncated}> <span class="warn">{tr("Last %1 entries only", ACTIVITY_WINDOW_LIMIT)}</span></Show>
          </div>
        </>}
      </Show>
      <details class="ipkg-rules">
        <summary>{tr("Grouping rules")}</summary>
        <For each={source().rules.groups}>{group =>
          <div><bdi>{group.id}</bdi><code>{group.kinds.join(", ")}</code></div>
        }</For>
        <p>{rate() ? tr(toolFailureExplanation) : tr("Only selected kinds appear in groups. Bars use all counted events as the scale.")}</p>
      </details>
      <RetainedActivity source={history()} remote={props.remote} kind="groups" />
    </InspectorCard>
  }</Show>;
}
