import { createEffect, createRoot, createSignal, on, type Accessor } from "solid-js";
import { onScreensChanged, screenVisible } from "../bridge";
import { showOverviewLimits } from "../extensions/overview";
import type { Screen } from "../types";
import type { PageVisibility } from "./visibility";
import type { Page } from "./ui";
import { loadAccounts } from "./accounts";
import { loadMachines } from "./machines";
import { loadProjects } from "./projects";

// The screens hub runs a screen's reads only while it shows: this keeps
// `screen_visible` in step with the page and the window, and pulls a view
// again when the hub reports it changed.

const SCREEN: Partial<Record<Page, Screen>> = { dashboard: "overview", projects: "projects", teams: "projects", machines: "machines", accounts: "accounts", "account-priority": "accounts" };

/** The screen whose reads run: the page's, while the window shows. */
export function screenOf(page: Page, hidden: boolean): Screen | undefined {
  // The hub's "overview" lease is exclusively for the shared accounts
  // projection. Session rows arrive through the ordinary catalog stream.
  if (hidden || (page === "dashboard" && !showOverviewLimits())) return;
  return SCREEN[page];
}

/** Pulls a screen's view again; Overview and Accounts share the accounts view. */
export function reload(screen: Screen): Promise<void> {
  if (screen === "overview" || screen === "accounts") return loadAccounts();
  if (screen === "machines") return loadMachines();
  return loadProjects();
}

/** Starts the wiring; returns its stop. */
export function startScreens(page: Accessor<Page>, visibility: PageVisibility): () => void {
  return createRoot((dispose) => {
    const [hidden, setHidden] = createSignal(visibility.hidden());
    const stopVisibility = visibility.onChange(() => setHidden(visibility.hidden()));
    let active: Screen | undefined;
    let wanted: Screen | undefined;
    let changing = false;
    const stopEvents = onScreensChanged((screen) => {
      if (screen === active && screen === wanted) void reload(screen);
    });
    // At most one visibility call and one desired screen, including while
    // settings are toggled. Acquire before release so moving from Overview
    // to Accounts preserves queued inspects in the shared native projection.
    async function reconcile() {
      if (changing) return;
      changing = true;
      try {
        while (active !== wanted) {
          const previous = active;
          const next = wanted;
          if (next) await screenVisible(next, true).catch(() => {});
          if (next && next !== wanted) {
            // A superseded page never becomes active. Keep the prior reader
            // until the actual destination has acquired its projection.
            await screenVisible(next, false).catch(() => {});
            if (active && active === wanted) void reload(active);
            continue;
          }
          active = next;
          if (next) void reload(next);
          if (previous) await screenVisible(previous, false).catch(() => {});
        }
      } finally {
        changing = false;
      }
    }
    createEffect(on(() => screenOf(page(), hidden()), next => {
      wanted = next;
      void reconcile();
    }));
    return () => {
      stopVisibility();
      stopEvents();
      dispose();
      wanted = undefined;
      void reconcile();
    };
  });
}
