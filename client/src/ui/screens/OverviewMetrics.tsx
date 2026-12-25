import { createMemo, For, Show, type Accessor } from "solid-js";
import { activePackages, metricLabel, usePackages, validPackageId, type MetricQuery } from "../../extensions/packages";
import { tr } from "../../i18n";
import { catalog, computerFresh } from "../../store/catalog";
import { desktopService } from "../../store/desktopService";
import { machineCards } from "../../store/machines";
import { connectionOf, type OverviewStats } from "../../store/overview";
import "./overview-metrics.css";

// Use the window's totals, including its local marks. Per-computer attention
// has different semantics. No package supplies a property name or renderer.
type Totals = Pick<OverviewStats, "attention" | "active" | "all" | "offline">;
const fields = {
  "overview.attention/1": "attention",
  "overview.active/1": "active",
  "overview.all/1": "all",
  "overview.offline/1": "offline",
} as const satisfies Record<MetricQuery, keyof Totals>;

function metricCards() {
  const sources = new Map<MetricQuery, Set<string>>();
  for (const pkg of activePackages().slice(0, 16)) {
    if (!validPackageId(pkg?.id) || !Array.isArray(pkg.contributes) || pkg.contributes.length > 4) continue;
    for (const item of pkg.contributes) {
      if (item?.slot !== "overview.metric/1" || item.scope !== "selection" ||
          typeof item.query !== "string" || !Object.hasOwn(fields, item.query)) continue;
      const ids = sources.get(item.query) ?? new Set<string>();
      ids.add(pkg.id);
      sources.set(item.query, ids);
    }
  }
  return Array.from(sources, ([query, ids]) => ({ query, ids: [...ids] }));
}

// A peer may be missing even before it supplies any rows. Observe only
// computer membership and connection changes, independently of row batches.
function currentStreams() {
  const local = machineCards[""];
  let any = !!(catalog.computers[""] || local) && local?.local_sessions !== false;
  if (any && !computerFresh("")) return false;
  for (const id of Object.keys(catalog.computers)) {
    if (!id || catalog.computers[id].status === "ended") continue;
    if (!computerFresh(id)) return false;
    any = true;
  }
  return any;
}

// A configured peer that has never greeted may be absent from the catalog.
// The service knows that roster and whether every baseline is complete. Its
// shared attention value excludes local marks, so only use coverage here.
function serviceCoverage() {
  const service = desktopService.state();
  if (!service) return true;
  if (!service.connected || service.attention_counts?.aggregate.complete === false) return false;
  const sources = service.fleet_computers;
  if (!sources) return service.attention_counts?.computers.every(c => computerFresh(c.computer)) ?? true;
  return sources.length > 0 && sources.every(({ id, status }) =>
    (!id && machineCards[""]?.local_sessions === false) || (connectionOf(status).fresh && computerFresh(id)));
}

export function OverviewMetrics(props: { stats: Accessor<Totals> }) {
  usePackages();
  const cards = createMemo(metricCards);
  const current = createMemo(() => cards().length > 0 && currentStreams());
  const covered = createMemo(() => current() && serviceCoverage());
  const partial = createMemo(() => !covered() || props.stats().offline > 0);
  return <Show when={cards().length}>
    <section class="ov-ext" aria-label={tr("Extension metrics")}>
      <div class="ov-ext-scope">
        <h2>{tr("Extension metrics")}</h2>
        <span>{tr("All computers")}</span>
        <span classList={{ "ov-warn": partial() }}>{partial() ? tr("Partial data") : tr("Current data")}</span>
      </div>
      <dl>
        <For each={cards()}>{card =>
          <div>
            <dt>
              {metricLabel(card.query)}
              <bdi title={card.ids.join(", ")}>
                <span class="ell">{card.ids[0]}</span>
                <Show when={card.ids.length > 1}>
                  <span aria-hidden="true">+{card.ids.length - 1}</span>
                  <span class="sr-only">, {card.ids.slice(1).join(", ")}</span>
                </Show>
              </bdi>
            </dt>
            <dd class="tabular">{props.stats()[fields[card.query]]}</dd>
          </div>
        }</For>
      </dl>
    </section>
  </Show>;
}
