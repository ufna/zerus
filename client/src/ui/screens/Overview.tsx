import { overviewBlocks } from "../../extensions/overview";
import { mountOverviewBlock } from "./overview-blocks";
import { rememberList, viewSlot, type ListPosition } from "../view-memory";
import { createMemo, createSignal, For, Show } from "solid-js";
import { tr } from "../../i18n";
import { dashboardRefreshLabel, refreshDashboard, refreshingDashboard } from "../../store/dashboard";
import { shortcutTooltip } from "../../store/shortcuts";
import { useNow } from "../../store/latest";
import { Icon } from "../lib/icons";
import { parentKeyOf } from "../sessions/model";
import { plainComputers, plainRows } from "../../store/catalog";
import { createOverview, mainSessions } from "../../store/overview";
import { favorite } from "../../store/favorites";
import { setMachineFilter, setPage, setProjectFilter, setAccountFilter, setFolderFilter, setStateFilter, type StateFilter } from "../../store/ui";
import { CenteredPage } from "../components/CenteredPage";
import { overviewLayout, type OverviewPart } from "../../extensions/overviewLayout";
import { OverviewLayout } from "./OverviewLayout";
import { flag, setSetting, settingsAvailable } from "../../store/settings";
import { OverviewSessions } from "./OverviewSessions";
import { OverviewMetrics } from "./OverviewMetrics";
import "../usage/usage.css";
import "./overview.css";
import "./overview-layout.css";

function sessions(filter: StateFilter, machine?: string) {
  setMachineFilter(machine ? [machine] : []);
  setProjectFilter([]);
  setAccountFilter([]);
  setFolderFilter(undefined);
  setStateFilter(filter);
  setPage("sessions");
}

/** Attention & in progress lists main sessions only unless the person asks for sub-sessions too (owner 2026-11-07). */
const withSubSessions = () => flag("client/overviewSubSessions");

const useDashboardView = viewSlot(() => ({} as ListPosition));

export function OverviewScreen() {
  let scroller!: HTMLDivElement;
  const ov = createOverview(plainRows, plainComputers);
  const now = useNow(15_000);
  const layout = overviewLayout();
  const [editing, setEditing] = createSignal(false);
  const context = { stats: ov.stats, now, openMachineSessions: (machine: string) => sessions("all", machine) };
  const machines = mountOverviewBlock(overviewBlocks.machines, context);
  const limits = mountOverviewBlock(overviewBlocks.limits, context);
  function block(id: OverviewPart) {
    switch (id) {
      case "machines": return <>{machines()?.body}</>;
      case "limits": return <>{limits()?.body}</>;
      case "metrics": return <Show when={settingsAvailable() && layout.visible(id)}><OverviewMetrics stats={ov.stats} /></Show>;
      case "sessions": return <Show when={layout.visible(id)}><SessionFeed /></Show>;
    }
  }
  function SessionFeed() {
    const feed = ov.createFeed();
    // Only plain rows participate in grouping. The bounded preview subscribes
    // to the reactive catalog rows it actually mounts.
    const main = createMemo(() => new Set(mainSessions(feed.live(), plainRows(), parentKeyOf(), favorite).map(row => row.key)));
    const groups = createMemo(() => withSubSessions() ? feed.bands() : feed.bands().map(group => group.filter(s => main().has(s.key))));
    return <OverviewSessions groups={groups()} now={now()} scroller={() => scroller} expanded={withSubSessions()}
      extra={feed.live().length - main().size} scope={value => void setSetting("client/overviewSubSessions", value)} />;
  }
  const refreshLabel = createMemo(dashboardRefreshLabel);
  rememberList(useDashboardView(), () => scroller, true);
  return (
    <CenteredPage page="overview" scroller={el => { scroller = el; }}>
      <div class="ov-layout" classList={{ "ov-no-limits": !limits(), "ov-no-machines": !machines(),
        "ov-arranged": layout.arranged(), "ov-wide-metrics": layout.wide("metrics"), "ov-wide-sessions": layout.wide("sessions"),
        "ov-wide-limits": layout.wide("limits"), "ov-wide-machines": layout.wide("machines") }}>
        <header class="su-head ov-top">
          <h1>{tr("Overview")}</h1>
          <Show when={refreshLabel()}>{label =>
            <button class="icon-btn ov-refresh" aria-label={machines() ? tr("Refresh dashboard") : label()}
              data-tip={shortcutTooltip(label(), "view.refresh")}
              disabled={refreshingDashboard()} aria-busy={refreshingDashboard()} onClick={() => void refreshDashboard()}>
              <Icon name="refresh-cw" size={16} class={refreshingDashboard() ? "su-spin" : undefined} />
            </button>
          }</Show>
          {machines()?.toolbar}
          <span class="grow" />
          {limits()?.toolbar}
          <button onClick={() => sessions("active")}><Icon name="zap" size={14} />{tr("Active")} <b>{ov.stats().active}</b></button>
          <button onClick={() => sessions("all")}>{tr("All sessions")} <b>{ov.stats().all}</b><Icon name="chevron-right" size={14} /></button>
          <button class="icon-btn ov-edit" aria-label={tr("Customize Overview")} data-tip={tr("Customize Overview")}
            disabled={!settingsAvailable()} onClick={() => setEditing(true)}><Icon name="layout-dashboard" size={16} /></button>
        </header>
        <For each={layout.items()}>{block}</For>
      </div>
      <Show when={editing()}><OverviewLayout layout={layout} close={() => setEditing(false)} /></Show>
    </CenteredPage>
  );
}
