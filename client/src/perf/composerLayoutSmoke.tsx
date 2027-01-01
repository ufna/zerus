// Build with Vite before running menu-smoke.py. The cold stylesheet race
// needs the production split between SessionDetail and the lazy inspector.
import { render } from "solid-js/web";
import { applySkin, skins } from "../skin/runtime";
import { applyBatch } from "../store/catalog";
import { rowOut } from "../store/testing";
import { setInspectorOpen } from "../store/inspector";
import { setSelectedKey } from "../store/ui";
import { emptyBatch } from "../types";
import { setActivityDetails } from "../ui/sessions/Activity";
import { SessionDetail } from "../ui/sessions/SessionDetail";
import "../ui/styles/base.css";
import "../ui/styles/app.css";
import "../ui/styles/sessions.css";
import "../ui/styles/detail.css";
import "../ui/styles/client.css";
import "../ui/styles/motion.css";

const failures: string[] = [];
const frames: number[][] = [];
const frame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
window.addEventListener("error", event => failures.push(event.message));
Object.assign(window, {
  __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
  __TAURI_INTERNALS__: {
    transformCallback: () => 1,
    invoke: async (command: string) => {
      if (command.startsWith("plugin:event|")) return 1;
      if (command === "settings_get") return { values: {}, revision: 0 };
      throw Error("Synthetic fixture refuses " + command);
    },
  },
});

async function run() {
  applySkin(skins[0]);
  setActivityDetails(true);
  setInspectorOpen(true);
  const row = rowOut("", 42, {
    state: "running", status: "working", phase: "working", turn_started: Date.now() / 1000 - 95,
    summary: "Updating the dashboard and refreshing the tab after the first commit",
  });
  applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }], upserts: [row] });
  const host = document.getElementById("root")!;
  const dispose = render(() => <div class="app"><main class="page"><div class="sessions-page">
    <SessionDetail />
  </div></main></div>, host);
  const detail = host.querySelector<HTMLElement>(".detail")!;
  for (const width of [415, 342, 824]) {
    setSelectedKey(undefined);
    detail.style.flex = "0 0 " + width + "px";
    await document.fonts.ready;
    await frame();
    await frame();
    setSelectedKey("\n" + row.key);
    const pane = detail.querySelector<HTMLElement>(".session-composer")!;
    const heights: number[] = [];
    const observer = new ResizeObserver(() => heights.push(pane.clientHeight));
    observer.observe(pane);
    for (let i = 0; i < 5; i++) await frame();
    observer.disconnect();
    if (!heights.length || !pane.clientWidth || heights.some(h => h !== pane.clientHeight)) {
      failures.push("Opening at " + width + " changed height " + heights.join(", "));
    }
    // Cross both toolbar breakpoints and dock and float the inspector.
    for (const next of [712, 295, 390, 525, 688, 690, 1160, width]) {
      detail.style.flexBasis = next + "px";
      const step: number[] = [];
      for (let i = 0; i < 6; i++) { await frame(); step.push(pane.clientHeight); }
      frames.push(step);
      const low = Math.min(step[0], step.at(-1)!);
      const high = Math.max(step[0], step.at(-1)!);
      if (step.some(h => h < low || h > high)) failures.push("Height reversed at " + next);
      for (const [name, limit] of [["compact", 690], ["stacked", 520], ["narrow-status", 370]] as const) {
        if (pane.classList.contains(name) !== (pane.clientWidth < limit)) failures.push("Wrong " + name + " at " + next);
      }
    }
  }
  dispose();
}

run().catch(error => failures.push(String(error))).finally(() => {
  const port = window as unknown as { webkit: { messageHandlers: { result: { postMessage(text: string): void } } } };
  port.webkit.messageHandlers.result.postMessage(JSON.stringify({ failures, frames }));
});
