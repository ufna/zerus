import { clearProviderFocus, focusedProvider, mountProviderGroups } from "./providerSessionGroups";
import { invoke } from "@tauri-apps/api/core";
import { createEffect, createSignal, lazy, on, onMount } from "solid-js";
import { inTauri } from "../bridge";
import { tr, trNoop } from "../i18n";
import { detailTab, page, selected, setPage, subagentOpen } from "../store/ui";
import type { Session } from "../ui/sessions/types";
import { extensionsPaused } from "./diagnostics";

const [names, setNames] = createSignal<string[]>([]);
export const localProviders = () => extensionsPaused() ? [] : names();
const visible = () => localProviders().length > 0;
let probed = false;

export function providerNames(value: unknown): string[] {
  if (!value || typeof value !== "object" || Object.keys(value).length !== 1 || !("providers" in value)) return [];
  const list = value.providers;
  if (!Array.isArray(list) || list.length > 4 || new Set(list).size !== list.length) return [];
  for (const id of list) {
    if (typeof id !== "string" || id.length > 64 || !/^[a-z0-9-]+\.[a-z0-9-]+$/.test(id)) return [];
  }
  return list;
}

async function discover() {
  if (probed || !inTauri()) return;
  probed = true;
  try {
    const result = await invoke("provider_views", { request: { op: "list" } });
    setNames(providerNames(result));
  } catch { /* Older hosts and ordinary builds have no preview. */ }
}

// Local comparison only. The IPC selection comes from an exact operator
// binding or a fresh random handle. Never send these fields to the guest.
export function providerSelection(row?: Session) {
  if (visible() && row && !row.archiveId && row.state !== "archived" && row.conversationId && row.runId && !subagentOpen())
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
    mountProviderGroups(localProviders);
    onMount(() => void discover());
    createEffect(on(() => detailTab() === route && visible() && providerSelection(selected()), current => {
      if (!current || !focusedProvider(selected())) clearProviderFocus();
    }, { defer: true }));
    createEffect(() => { if (page() === route && !visible()) setPage("sessions"); });
  },
} as const;
