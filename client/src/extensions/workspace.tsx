import { createEffect, lazy, on, onCleanup } from "solid-js";
import { extensionEnabled, extensionsReady, type ExtensionFor } from "./registry";
import { trNoop } from "../i18n";
import { modelServers } from "../store/modelServers";
import { page, setPage } from "../store/ui";
import { LazyBoundary } from "../ui/lazy-boundary";

const id = "workspace.model-servers" satisfies ExtensionFor<"workspace.page">;
const route = "modelservers";
const enabled = () => extensionEnabled(id);
const label = trNoop("Model servers");
const ServerSettings = lazy(() => import("../ui/screens/settings/ModelServersSection").then(m => ({ default: m.ModelServersSection })));

// Discovery needs only the configured list. The page owns its status reads
// and the store owns commands even when the last page goes away.
const modelServerPage = {
  id: route,
  visible: () => enabled() && modelServers.listed() && modelServers.available(),
  rail: { id: route, icon: "hard-drive", label, tip: label, command: "go.modelservers" },
  screen: lazy(() => import("../ui/screens/ModelServers").then(m => ({ default: m.ModelServersScreen }))),
  settings: {
    id: route, label, icon: "cpu", visible: enabled,
    component: () => <LazyBoundary><ServerSettings /></LazyBoundary>,
    topics: [{ label: trNoop("Server root") }, { label: trNoop("API key") }, { label: trNoop("SSH host") }],
  },
  mount() {
    createEffect(on(enabled, active => {
      if (!active) return;
      void modelServers.refreshList();
      onCleanup(modelServers.suspendDiscovery);
    }));
    createEffect(() => {
      if (page() !== route || !extensionsReady()) return;
      if (!enabled() || (modelServers.listed() && !modelServers.available())) setPage("sessions");
    });
  },
} as const;

export const workspacePages = [modelServerPage] as const;
