import { invoke } from "@tauri-apps/api/core";
import { createEffect, createRoot } from "solid-js";
import { activityTarget, catalog, catalogFilling, orderedRows } from "../store/catalog";
import { grouping, groupOf } from "../store/organization";
import { revealing, revealRow, selectedKey, setPage, setSelectedKey, setStateFilter, setStripMode } from "../store/ui";
import { badgeKind } from "../ui/sessions/SessionCard";
import { timeLiveBatches } from "./liveBatch";
import { heldNeighbours } from "../ui/sessions/model";
import { frameLines } from "./liveFrame";
import { watchRows } from "./liveRows";

// Only the live status and launch benchmarks set this mode. No row identity
// leaves the webview. Wall time is shared with the hook driver on this host.
export function observeLiveStatus(label: string) {
  const parsed = /^(latency-[0-9a-f]{12})(?::([1-9][0-9]{0,6}))?(:select)?(?::(ready|opening|arrival))?$/.exec(label);
  if (!parsed) return;
  const tag = parsed[1];
  const expected = Number(parsed[2] ?? 0);
  const timing = timeLiveBatches();
  const totals = () => ({ ...timing.totals(), loaded: grouping().loaded, headers: grouping().headers.length });
  setPage("sessions");
  setStateFilter("all");
  setStripMode(false);
  const report = (data: object) => void invoke("perf_log", { line: "live-status " + JSON.stringify(data) });
  const launch = parsed[4];
  const early = launch === "arrival";
  if (launch && (!parsed[3] || expected < 2)) return;
  report({ started: true, rows: catalog.order.length, at: Date.now() });
  createRoot(() => {
    let key: string | undefined;
    let arrival: { at: number; rows: number } | undefined;
    let selectedAt: number | undefined;
    let rows: ReturnType<typeof watchRows> | undefined;
    let measured = false;
    let held = 0, loading = 0;
    let complete = false;
    let last: string | undefined;
    let generation = 0;
    if (launch === "ready") {
      let reported = false;
      createEffect(() => {
        if (reported || catalog.order.length !== expected - 1) return;
        const complete = Date.now();
        const show = (previous?: number) => {
          if (reported || catalog.order.length !== expected - 1) return;
          const visible = !document.hidden && Array.from(document.querySelectorAll(".sp-scroll .vrow .sbadge")).some(el => {
            const box = el.getBoundingClientRect();
            return box.width > 0 && box.height > 0 &&
              el.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2));
          });
          if (visible && previous !== undefined) {
            reported = true;
            report({ ready: Date.now(), complete, rows: catalog.order.length, totals: totals() });
            return;
          }
          if (Date.now() - complete < 30000) requestAnimationFrame(() => show(visible ? Date.now() : undefined));
        };
        requestAnimationFrame(() => show());
      });
    }
    createEffect(() => {
      // The visible prefix can arrive well before the last startup page.
      // Only gate initial readiness. Report any later row loss to the driver.
      if (!key) {
        const rows = catalog.order.length;
        const name = "codex/p/" + tag;
        // A launch can be in an early batch during startup. Observe its
        // arrival independently of the complete-roster selection barrier.
        // The name index avoids materializing every row in the probe.
        const target = launch ? activityTarget("", name)?.key : undefined;
        if (target) arrival ??= { at: Date.now(), rows };
        if (!early && expected && rows !== expected) return;
        key = launch ? target : orderedRows().find(s => s.name === name)?.key;
      }
      if (!key) return;
      const session = catalog.rows[key];
      const status = session?.status ?? "missing";
      // Recheck the same selection after the tail arrives, even if its
      // status never changed. Do not select or scroll a second time.
      const full = early && catalog.order.length === expected;
      if (status === last && full === complete) return;
      complete = full;
      last = status;
      const applied = Date.now();
      const seq = ++generation;
      if (seq === 1 && parsed[3]) {
        selectedAt = applied;
        setSelectedKey(key);
        revealRow(key);
      }
      const batch = timing.observation(key);
      const selector = `.sp-scroll .vrow[data-key="${CSS.escape(key)}"] .sbadge`;
      const check = (first?: number) => {
        if (seq !== generation) return;
        const el = document.querySelector<HTMLElement>(selector);
        const box = el?.getBoundingClientRect();
        const scroll = el?.closest(".sp-scroll");
        const bounds = scroll?.getBoundingClientRect();
        const selected = selectedKey() === key;
        const inView = box && bounds &&
          box.width > 0 && box.height > 0 && box.top >= Math.max(0, bounds.top) &&
          box.bottom <= Math.min(innerHeight, bounds.bottom) &&
          box.left >= Math.max(0, bounds.left) && box.right <= Math.min(innerWidth, bounds.right);
        const matches = el && session && el.classList.contains("k-" + badgeKind(session));
        const shown = el && inView && getComputedStyle(el).visibility === "visible";
        const hit = el && shown && el.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2));
        const visible = (!parsed[3] || selected) && !document.hidden && matches && hit;
        if (early && visible && scroll && key) rows ??= watchRows(scroll, key, groupOf, () => {
          if (heldNeighbours()?.length) held++;
          if (session && catalogFilling(session.computer)) loading++;
        });
        if (visible && first !== undefined) {
          if (full && rows && !measured) {
            measured = true;
            report({ neighbours: { ...rows.finish(), held, loading } });
          }
          const lines = frameLines({ seq, status, selected, batch, arrival, applied, first, frame: Date.now(), rows: catalog.order.length,
            ...(early ? { full, selectedAt, top: scroll?.scrollTop, badgeY: box.top - bounds.top, height: bounds.height,
              mounted: rows?.count(), below: scroll!.scrollHeight - scroll!.scrollTop - scroll!.clientHeight } : {}),
            totals: launch ? totals() : undefined });
          for (const line of lines) void invoke("perf_log", { line });
        } else if (Date.now() - applied < 10000) {
          const time = visible ? Date.now() : undefined;
          requestAnimationFrame(() => check(time));
        } else {
          // A virtual row can be missing even with a complete catalog
          // and the correct selection. Keep the viewport evidence then too.
          const list = scroll ?? document.querySelector<HTMLElement>(".sp-scroll");
          report({
            seq, status, timeout: true, badge: !!el, hidden: document.hidden, selected,
            matches: !!matches, inView: !!inView, shown: !!shown, hit: !!hit,
            pending: revealing() === key, rows: catalog.order.length, mounted: list?.querySelectorAll(".vrow").length,
            top: list?.scrollTop, height: list?.clientHeight, total: list?.scrollHeight,
            ...(box && bounds ? { badgeY: box.top - bounds.top } : {}),
          });
        }
      };
      requestAnimationFrame(() => check());
    });
  });
}
