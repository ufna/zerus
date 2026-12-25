import { overviewBlocks } from "../../extensions/overview";
import { mountOverviewBlock } from "./overview-blocks";
import { rememberList, viewSlot, type ListPosition } from "../view-memory";
import { createMemo, Show } from "solid-js";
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
import { flag, setSetting } from "../../store/settings";
import { OverviewSessions } from "./OverviewSessions";
import { OverviewMetrics } from "./OverviewMetrics";
import "../usage/usage.css";
import "./overview.css";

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
  // Only plain rows participate in grouping. The bounded preview subscribes
  // to the reactive catalog rows it actually mounts.
  const main = createMemo(() => new Set(mainSessions(ov.live(), plainRows(), parentKeyOf(), favorite).map(row => row.key)));
  const groups = createMemo(() => withSubSessions() ? ov.bands() : ov.bands().map(group => group.filter(s => main().has(s.key))));
  const context = { stats: ov.stats, now, openMachineSessions: (machine: string) => sessions("all", machine) };
  const machines = mountOverviewBlock(overviewBlocks.machines, context);
  const limits = mountOverviewBlock(overviewBlocks.limits, context);
  const refreshLabel = createMemo(dashboardRefreshLabel);
  rememberList(useDashboardView(), () => scroller, true);
  return (
    <CenteredPage page="overview" scroller={el => { scroller = el; }}>
      <div class="ov-layout" classList={{ "ov-no-limits": !limits(), "ov-no-machines": !machines() }}>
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
          <OverviewMetrics stats={ov.stats} />
        </header>
        {machines()?.body}
        <OverviewSessions groups={groups()} now={now()} scroller={() => scroller} expanded={withSubSessions()}
          extra={ov.live().length - main().size} scope={value => void setSetting("client/overviewSubSessions", value)} />
        {limits()?.body}
      </div>
    </CenteredPage>
  );
}
