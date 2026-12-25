import { createMemo, createSignal, For, Show } from "solid-js";
import { ACTIVITY_WINDOW_LIMIT, type ActivityHistogram } from "../../extensions/activityBreakdown";
import { validActivityRules } from "../../extensions/activityRules";
import { planCards } from "../../extensions/layouts";
import { activePackages } from "../../extensions/packages";
import { tr } from "../../i18n";
import { Dropdown } from "../lib/Dropdown";
import { InspectorCard } from "./InspectorCard";
import { RetainedActivity, type HistoryInput } from "./RetainedActivity";
import { counters, Sources, type CardInput } from "./SessionPackageCards";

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
  const [preferred, choose] = createSignal<string>();
  const current = createMemo(() => choices().find(c => c.value === preferred()) ?? choices().at(0));

  const groupCount = (kinds: string[]) => kinds.reduce((n, kind) => n + (counts()?.byKind.get(kind) ?? 0), 0);
  const matched = createMemo(() => current()?.rules.groups.reduce((n, group) => n + groupCount(group.kinds), 0));

  return <Show when={current()}>{source =>
    <Show when={counts()}>{histogram =>
      <InspectorCard id="plan-package-groups" title={planCards["package-groups"].label()}
        aside={<Sources ids={[source().value]} />}>
        <Show when={choices().length > 1}>
          <Dropdown class="field ipkg-picker" aria-label={tr("Activity group source")}
            value={source().value} options={choices()} onChange={choose} />
        </Show>
        <dl class="ipkg-groups tabular">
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
        </dl>
        <div class="ipkg-window">{tr("Matched %1 of %2 events in this window", matched() ?? 0, histogram().total)}
          <Show when={histogram().truncated}> <span class="warn">{tr("Last %1 entries only", ACTIVITY_WINDOW_LIMIT)}</span></Show>
        </div>
        <details class="ipkg-rules">
          <summary>{tr("Grouping rules")}</summary>
          <For each={source().rules.groups}>{group =>
            <div><bdi>{group.id}</bdi><code>{group.kinds.join(", ")}</code></div>
          }</For>
          <p>{tr("Only selected kinds appear in groups. Bars use all counted events as the scale.")}</p>
        </details>
        <Show when={props.selection}>
          <RetainedActivity selection={props.selection} id={source().value} kind="groups" />
        </Show>
      </InspectorCard>
    }</Show>
  }</Show>;
}
