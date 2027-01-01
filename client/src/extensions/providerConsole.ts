import { invoke } from "@tauri-apps/api/core";
import { createSignal } from "solid-js";
import { tr } from "../i18n";
import { createProviderChannel, type ProviderChannel } from "../ui/providers/provider";
import { extensionsPaused } from "./diagnostics";

export type ConsolePage = { id: string; key: string; channel: ProviderChannel };
export type ConsolePanel = {
  connection: string;
  pages: ConsolePage[];
  page: () => ConsolePage;
  choose: (item: ConsolePage) => void;
  open: (item: ConsolePage) => void;
};

// Keep the native handle and command channels for this workspace only. A
// renderer-only key distinguishes even a reconnect to the very same IDs.
const [panel, setPanel] = createSignal<ConsolePanel>();
let attachment = 0;
export const consolePanel = () => extensionsPaused() ? undefined : panel();
export const consolePage = (key: string) => consolePanel()?.pages.find(item => item.key === key);
export const consoleKeys = () => consolePanel()?.pages.map(item => item.key) ?? [];
export const consoleLabel = (item: ConsolePage) => tr("Console / %1", item.id);

export async function releaseConsole(connection: string) {
  try { await invoke("provider_console_disconnect", { connection }); }
  catch { /* The handle dies on replacement or desktop exit. */ }
}

export function disconnectConsole(active = panel()) {
  if (!active || active !== panel()) return;
  setPanel(undefined);
  void releaseConsole(active.connection);
}

export function attachConsole(connection: string, names: string[], show: () => void) {
  const prefix = "console/" + ++attachment + "/";
  const pages = names.map(id => ({ id, key: prefix + id, channel: createProviderChannel(connection) }));
  const [page, choose] = createSignal(pages[0]);
  setPanel({ connection, pages, page, choose, open(item) {
    if (consolePage(item.key) !== item) return;
    choose(item);
    show();
  } });
}

export async function readConsoleGroups(key: string) {
  const active = consolePanel();
  const item = consolePage(key);
  if (active && item) return invoke("provider_console_views", {
    connection: active.connection, request: { op: "groups", provider: item.id },
  });
}
