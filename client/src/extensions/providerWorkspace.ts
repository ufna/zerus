import { clearProviderFocus, focusedProvider, mountProviderGroups } from "./providerSessionGroups";
import { invoke } from "@tauri-apps/api/core";
import { createEffect, createSignal, lazy, on, onCleanup, onMount } from "solid-js";
import { inTauri } from "../bridge";
import { tr, trNoop } from "../i18n";
import { detailTab, page, selected, setDetailTab, setPage, subagentOpen } from "../store/ui";
import { providerNames, retireProvider } from "../ui/providers/provider";
export { providerNames, validProviderId } from "../ui/providers/provider";
import type { Session } from "../ui/sessions/types";
import { extensionsPaused } from "./diagnostics";
import type { InstalledProvider } from "./localProviders";
import { consolePanel, disconnectConsole } from "./providerConsole";
import { retireProviderTools } from "./providerTools";

const [names, setNames] = createSignal<string[]>([]);
const [installed, setInstalled] = createSignal<InstalledProvider[]>();
export const localProviders = () => extensionsPaused() ? [] : installed()?.map(p => p.id) ?? names();
export const activeProvider = (id: string) => installed()?.find(item => item.id === id);
const visible = () => localProviders().length > 0 || !!consolePanel();
let probed = false;

async function discover() {
  if (probed || installed() || !inTauri()) return;
  probed = true;
  let discovered: string[];
  try {
    const result = await invoke("provider_views", { request: { op: "list" } });
    discovered = providerNames(result);
  } catch { return; }
  // Keep the empty path cheap. Classify nonempty results before publishing
  // any slots so view-only tools never poll the operator's group interface.
  if (!discovered.length || installed()) return;
  try {
    const { providerRegistry } = await import("./localProviders");
    if (!installed() && !providerRegistry.inventory() && !providerRegistry.issue()) await providerRegistry.refresh();
  } catch { /* An older host can still provide the original socket preview. */ }
  if (!installed()) setNames(discovered);
}

export function resultNoteNotice(bytes: number) {
  return tr("Agents can include a short note (up to %1 bytes) with a result. This provider can save these notes and forward them to other agents without asking again.", bytes);
}

export function sessionDocumentNotice(bytes: number) {
  return tr("Assignments and replies can each include up to %1 KiB of text. This provider can save the text and share it with other agents without asking again.", bytes / 1024);
}

export function sessionInterruptNotice() {
  return tr("This provider can request an interruption without asking again. Zerus checks that its message started the current Codex turn and sends Escape at most once to that terminal. New input just after the check can change which turn receives it. Each attempt uses one operation. The session stays open.");
}

export function sameInstallation(a?: InstalledProvider, b?: InstalledProvider) {
  return a?.id === b?.id && a?.generation === b?.generation && a?.digest === b?.digest &&
    a?.session?.resultTextBytes === b?.session?.resultTextBytes &&
    a?.session?.documentBytes === b?.session?.documentBytes &&
    a?.session?.interrupt === b?.session?.interrupt &&
    a?.session?.operationLimit === b?.session?.operationLimit;
}

// The native registry supersedes even a late startup response. An external
// operator keeps its own discovery, command channels and group projections.
export function publishInstalledProviders(next: InstalledProvider[]) {
  for (const id of installed()?.map(p => p.id) ?? names()) {
    const previous = activeProvider(id);
    const current = next.find(p => p.id === id);
    if (!current || !sameInstallation(previous, current)) {
      retireProvider(id);
      retireProviderTools(id);
    }
  }
  setInstalled(next);
}

let opening: InstalledProvider | undefined;
export function openInstalledProvider(item: InstalledProvider) {
  if (!extensionsPaused() && activeProvider(item.id) === item) {
    opening = item;
    setPage(route);
  }
}

export function initialProvider() {
  const wanted = opening;
  opening = undefined;
  return wanted && activeProvider(wanted.id) === wanted ? wanted.id : consolePanel()?.page().key ?? localProviders()[0];
}

// Local comparison only. The IPC selection comes from an exact operator
// binding or a fresh random handle. Never send these fields to the guest.
export function providerSelection(row?: Session) {
  if (localProviders().length && row && !row.archiveId && row.state !== "archived" && row.conversationId && row.runId && !subagentOpen())
    return JSON.stringify([row.computer, row.key, row.sessionId, row.conversationId, row.runId]);
}

const route = "providers";
const label = trNoop("Local providers");
export const providerWorkspace = {
  id: "provider.view/1",
  pages: [{
    id: route, visible,
    screen: lazy(() => import("../ui/providers/ProviderScreen").then(m => ({ default: m.ProviderPage }))),
  }],
  rail: [{ id: route, icon: "layers", label, tip: label, visible }],
  tabs: [{
    id: route,
    entry: (row?: Session) => ({ id: route, label: tr("Local providers"), show: !!providerSelection(row) } as const),
    screen: lazy(() => import("../ui/providers/ProviderScreen").then(m => ({ default: m.ProviderTab }))),
  }],
  mount() {
    onCleanup(() => disconnectConsole());
    createEffect(() => { if (extensionsPaused()) disconnectConsole(); });
    mountProviderGroups(
      () => localProviders().filter(id => !installed() || activeProvider(id)?.session?.phase === "active"),
      id => activeProvider(id)?.generation,
    );
    onMount(() => void discover());
    createEffect(on(() => detailTab() === route && visible() && providerSelection(selected()), current => {
      if (!current || !focusedProvider(selected())) clearProviderFocus();
    }, { defer: true }));
    createEffect(() => {
      if (page() !== route) opening = undefined;
      if (!visible() && page() === route) setPage("sessions");
      if (!localProviders().length && detailTab() === route) setDetailTab("activity");
    });
  },
} as const;
