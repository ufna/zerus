import { createEffect, createMemo, createSignal, lazy, onCleanup, type Accessor } from "solid-js";
import { windowVisibility } from "../../bridge";
import { extensionEnabled, type ExtensionFor } from "../../extensions/registry";
import { processes, processesTab } from "../../store/processes";
import { flag } from "../../store/settings";

const id = "session.processes" satisfies ExtensionFor<"session.tab">;
const available = () => extensionEnabled(id);
const enabled = () => available() && flag("processes/enabled");

// The tab header needs the configured background count. Only the mounted
// panel needs process output. Both release their interest with their owner.
// Stop requests and their receipts stay in the native hub.
const [headers, setHeaders] = createSignal(0);
const [panels, setPanels] = createSignal(0);
export const processPanel = {
  available,
  enabled,
  tab: () => processesTab(enabled(), processes.view()?.count ?? 0),
  component: lazy(() => import("./Processes").then(m => ({ default: m.ProcessesTab }))),
  reading: () => headers() > 0,
  showing: () => panels() > 0,
  mountHeader(selected: Accessor<boolean>) {
    const active = createMemo(() => enabled() && selected());
    createEffect(() => {
      if (!active()) return;
      let visible = false;
      const update = (show: boolean) => {
        if (show === visible) return;
        visible = show;
        setHeaders(n => n + (show ? 1 : -1));
      };
      const refresh = () => update(!windowVisibility.hidden());
      const stop = windowVisibility.onChange(refresh);
      refresh();
      onCleanup(() => { stop(); update(false); });
    });
  },
  mountOutput() {
    setPanels(n => n + 1);
    onCleanup(() => { setPanels(n => n - 1); processes.cancelMenu(); });
  },
} as const;
