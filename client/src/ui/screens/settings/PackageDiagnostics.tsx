import { createMemo, createSignal, Show } from "solid-js";
import { readLayout } from "../../../extensions/overviewLayout";
import { packages } from "../../../extensions/packages";
import { tr } from "../../../i18n";
import { text } from "../../../store/settings";

function Measurements() {
  const stats = packages.diagnostics;
  const totals = createMemo(() => {
    const enabled = packages.snapshot()?.packages.filter(p => p.enabled) ?? [];
    const metrics = new Set<string>();
    const cards = new Set<string>();
    let views = 0;
    for (const pkg of enabled) for (const c of pkg.manifest.contributes) {
      if (c.slot === "overview.metric/1") metrics.add(c.query);
      else if (c.slot === "sessions.view/1") views++;
      else if (c.slot === "session.inspector/1") cards.add(c.query);
      else if (c.slot === "session.widget/1" && c.widget.placements.includes("inspector")) cards.add(c.query);
    }
    return { enabled: enabled.length, metrics: metrics.size, views, cards: cards.size };
  });
  const hidden = () => readLayout(text("client/overviewLayout")).hidden.metrics;
  return <>
    <p>{tr("All views in this window share one package subscription.")}</p>
    <dl class="tabular">
      <div><dt>{tr("Active subscriptions")}</dt><dd>{Number(stats().subscribed)}</dd></div>
      <div><dt>{tr("Views using the reader")}</dt><dd>{stats().viewers}</dd></div>
      <div><dt>{tr("Pending reads")}</dt><dd>{stats().pending}</dd></div>
      <div><dt>{tr("Package list reads")}</dt><dd>{stats().reads}</dd></div>
      <div><dt>{tr("Last read")}</dt><dd>{stats().lastMs == null ? "—" : tr("%1 ms", stats().lastMs!)}</dd></div>
      <div><dt>{tr("Read or subscription failures")}</dt><dd>{stats().failures}</dd></div>
    </dl>
    <Show when={packages.snapshot()}>{snapshot => <>
      <p>{tr("%1 of %2 packages enabled", totals().enabled, snapshot().packages.length)}</p>
      <Show when={totals().cards}><p>{tr("Side panel cards enabled by packages (%1)", totals().cards)}</p></Show>
      <Show when={totals().metrics > 0 && hidden()}><p>{tr("Extension metrics are hidden in the Overview layout.")}</p></Show>
      <Show when={totals().views > 1}><p>{tr("Several packages share the Background filter.")}</p></Show>
    </>}</Show>
  </>;
}

export function PackageDiagnostics() {
  const [open, setOpen] = createSignal(false);
  return <details class="pkg-diagnostics" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{tr("Package diagnostics")}</summary>
    <Show when={open()}><Measurements /></Show>
  </details>;
}
