import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import { dashboardWatch, fleetRefresh } from "../bridge";
import { showOverviewLimits, showOverviewMachines } from "../extensions/overview";
import { tr } from "../i18n";
import { loadAccounts } from "./accounts";
import { plainComputers } from "./catalog";
import { toast } from "./notices";
import { pageHidden } from "./visibility";

// One in-flight control and one desired state, even across a quick page
// change. A late renewal must never overtake a release or a manual request.
let next: { visible: boolean; refresh: boolean } | undefined;
let sending: Promise<void> | undefined;
function send(visible: boolean, refresh = false) {
  next = { visible, refresh: visible && (refresh || !!next?.refresh) };
  return sending ??= drain();
}

async function drain() {
  try {
    while (next) {
      const current = next;
      next = undefined;
      try {
        await dashboardWatch(current.visible, current.refresh);
      } catch {
        // A missed renewal retries on the next tick. An older service keeps
        // its standard stream and cannot satisfy an explicit fast refresh.
        if (current.refresh) toast(tr("Overview"), tr("Could not request fresh machine and session data."), "warn");
      }
    }
  } finally {
    sending = undefined;
  }
}

/** Mounted only on the Dashboard. Renew before the watcher's 30 s expiry
 * and on a new live connection, independently of session and metric updates. */
export function useDashboardFeed() {
  const sources = createMemo(() => {
    const computers = plainComputers();
    return JSON.stringify(Object.keys(computers).filter(id => computers[id].status === "live"));
  });
  createEffect(() => {
    if (pageHidden()) return;
    createEffect(() => { sources(); void send(true); });
    const timer = setInterval(() => void send(true), 10_000);
    onCleanup(() => { clearInterval(timer); void send(false); });
  });
}

const [refreshingDashboard, setRefreshingDashboard] = createSignal(false);
export { refreshingDashboard };

export function dashboardRefreshLabel() {
  if (showOverviewMachines()) return showOverviewLimits()
    ? tr("Refresh machines, sessions and account limits") : tr("Refresh machines and sessions");
  // The native fast refresh also subscribes to machine metrics. Without the
  // cards, the remaining fleet action can only reconnect unavailable peers.
  const reconnect = Object.values(plainComputers()).some(c =>
    c.status !== "live" && c.status !== "polled" && c.status !== "ended");
  if (showOverviewLimits()) return reconnect
    ? tr("Reconnect unavailable computers and refresh account limits") : tr("Refresh account limits");
  return reconnect ? tr("Reconnect unavailable computers") : undefined;
}

/** Shared by the header and the window Refresh command. Keep the existing
 * reconnect action for unavailable hosts alongside live catalog refreshes. */
export async function refreshDashboard() {
  if (refreshingDashboard() || pageHidden() || !dashboardRefreshLabel()) return;
  const metrics = showOverviewMachines();
  setRefreshingDashboard(true);
  try {
    const results = await Promise.allSettled([
      metrics && send(true, true),
      fleetRefresh(),
      showOverviewLimits() && loadAccounts(true),
      // Mirror the native minimum gap for manual refresh. Account inspects
      // have their own progress indicator and may run longer.
      metrics && new Promise(resolve => setTimeout(resolve, 2000)),
    ]);
    if (results.some(r => r.status === "rejected")) {
      toast(tr("Overview"), tr("Some dashboard data could not be refreshed."), "warn");
    }
  } finally {
    setRefreshingDashboard(false);
  }
}
