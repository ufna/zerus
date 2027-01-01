// @vitest-environment happy-dom
import { createComponent, createRoot } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { tr } from "../i18n";
import * as ui from "../store/ui";
import { ProviderConsole } from "../ui/providers/ProviderConsole";
import { ProviderPage } from "../ui/providers/ProviderScreen";
import type { Session } from "../ui/sessions/types";
import { setExtensionsPaused } from "./diagnostics";
import type { InstalledProvider } from "./localProviders";
import { consolePanel, disconnectConsole } from "./providerConsole";
import { providerNotices } from "./providerSessionGroups";
import { localProviders, openInstalledProvider, providerWorkspace, publishInstalledProviders } from "./providerWorkspace";
import { trackSessionMembership } from "./sessionGroups";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke }));
const provider = "cedar.notes";
const second = "maple.forecast";
const local = "provider_views", remote = "provider_console_views";
const connection = "a".repeat(32), token = "1".repeat(32);
const installed: InstalledProvider = {
  id: provider, name: "Notes", generation: "5".repeat(32), digest: "6".repeat(64), enabled: true,
  session: { phase: "active", targets: 1, expires: 100 },
};
const page = { surface: "page", selection: null, provider };
const generation = crypto.randomUUID();
const machine = crypto.randomUUID();
const row = { computer: "private-host", key: "private-key", launchId: crypto.randomUUID(),
  runId: crypto.randomUUID(), conversationId: crypto.randomUUID() } as Session;
const member = { machine, launch: row.launchId, run: row.runId, conversation: row.conversationId,
  primary: true, label: "Writer", selection: "member." + "8".repeat(32) };
const group = { id: "main", label: "West", members: [member] };
const empty = { generation, groups: [] };
const cleanup = new Set<() => void>();
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };
const calls = () => invoke.mock.calls.filter(([name]) => name === remote || name === local);
const button = (root: HTMLElement, label: string) =>
  [...root.querySelectorAll("button")].find(node => node.textContent?.trim() === label)!;

function mount(show: () => ReturnType<typeof ProviderPage>) {
  const root = document.body.appendChild(document.createElement("div"));
  const dispose = render(show, root);
  const stop = () => { cleanup.delete(stop); dispose(); root.remove(); };
  cleanup.add(stop);
  return { root, stop };
}

async function connect() {
  const settings = mount(() => createComponent(ProviderConsole, { tr }));
  button(settings.root, "Connect local console…").click();
  await settle();
  return settings;
}

function start(groups: (provider: string, connection?: string) => unknown, providers = [provider]) {
  let handle = connection;
  invoke.mockImplementation(async (op, args) => {
    if (op === "provider_console_connect") return { connection: handle, providers };
    if (op === "provider_console_disconnect") return;
    const { request } = args;
    if (request.op === "groups") return groups(request.provider, args.connection);
    if (request.op === "command") throw new Error("lost");
    if (request.op === "outcome") return { status: "applied" };
    return { token, view: { revision: 1, title: op === remote ? "Connected" : "Installed",
      rows: [], actions: [{ id: "mark", label: "Mark" },
        { id: "import", label: "Import", input: "Source text", document: { maxBytes: 1024 } }] } };
  });
  const membership = createRoot(stop => {
    cleanup.add(stop);
    providerWorkspace.mount();
    return trackSessionMembership(() => [row], () => machine);
  });
  return { membership, replace: (value: string) => { handle = value; } };
}

afterEach(() => {
  for (const stop of cleanup) stop();
  cleanup.clear();
  publishInstalledProviders([]);
  setExtensionsPaused(false);
  ui.setPage("sessions");
  ui.setDetailTab("activity");
  invoke.mockReset();
});

it("keeps notices and the original outcome across Settings, with a matching installed ID and token", async () => {
  publishInstalledProviders([installed]);
  start((_, handle) => ({ ...empty, notices: [handle ? "<b>External</b>" : "Local"] }));
  const settings = await connect();
  button(settings.root, "Mark").click();
  await settle();
  settings.stop();
  expect(localProviders()).toEqual([provider]);
  expect(invoke).not.toHaveBeenCalledWith("provider_console_disconnect", { connection });
  openInstalledProvider(installed);
  const { root } = mount(() => createComponent(ProviderPage, {}));
  await settle();
  const summary = root.querySelector<HTMLDetailsElement>(".provider-bulletin")!;
  expect(summary.querySelector("summary strong")?.textContent).toBe("2");
  expect([...summary.querySelectorAll("li")].map(item => item.textContent)).toEqual(["Local", "<b>External</b>"]);
  expect(summary.querySelector("li b")).toBeNull();
  expect(root.querySelector("article h3")?.textContent).toBe("Installed");
  expect(button(root, "Check outcome")).toBeUndefined();
  const open = summary.querySelector<HTMLButtonElement>('[aria-label="Open Console / cedar.notes"]')!;
  open.click();
  await settle();
  expect(root.querySelector("article h3")?.textContent).toBe("Connected");
  expect(document.activeElement).toBe(button(root, "Console / " + provider));
  expect(root.innerHTML).not.toContain(connection);
  expect(root.innerHTML).not.toContain("console/");
  button(root, "Check outcome").click();
  await settle();
  expect(calls().filter(([, args]) => ["command", "outcome"].includes(args.request.op))).toEqual([
    [remote, { connection, request: { op: "command", ...page, token, id: "mark" } }],
    [remote, { connection, request: { op: "outcome", ...page, token } }],
  ]);
  const picker = root.querySelector<HTMLInputElement>("input[type=file]")!;
  Object.defineProperty(picker, "files", { value: [new File(["draft"], "private.txt")] });
  picker.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
  const send = button(root, "Send full text to Console / " + provider);
  expect(send.disabled).toBe(false);
  button(root, "Disconnect").click();
  await settle();
  expect(summary.querySelector("summary strong")?.textContent).toBe("1");
  expect(root.textContent).not.toContain("External");
  const prior = calls().length;
  open.click();
  send.click();
  expect(calls()).toHaveLength(prior);
  expect(invoke).toHaveBeenCalledWith("provider_console_disconnect", { connection });
});

it("opens only the exact console page and withdraws conflicting claims without creating a tab", async () => {
  publishInstalledProviders([]);
  const { membership } = start((id, handle) => handle && id !== second ? empty :
    { generation, groups: [group] }, [provider, second]);
  (await connect()).stop();
  expect(providerWorkspace.rail[0].visible()).toBe(true);
  expect(providerWorkspace.tabs[0].entry(row).show).toBe(false);
  const before = membership().get(row.key)!;
  publishInstalledProviders([installed]);
  await settle();
  expect(membership().size).toBe(0);
  before.destination!();
  expect(ui.page()).toBe("sessions");
  publishInstalledProviders([]);
  await settle();
  const display = membership().get(row.key)!;
  const card = mount(() => display.strip!(() => display.destination!()));
  const strip = card.root.querySelector("button")!;
  expect(strip.textContent).toContain("Console / " + second);
  strip.click();
  expect(ui.page()).toBe("providers");
  expect(ui.detailTab()).toBe("activity");
  const { root } = mount(() => createComponent(ProviderPage, {}));
  await settle();
  expect(root.querySelector("article h3")?.textContent).toBe("Connected");
  expect(calls().at(-1)).toEqual([remote, { connection, request: { op: "view", ...page, provider: second } }]);
  expect(calls().filter(([, args]) => args.request.op === "groups")).toEqual([
    [remote, { connection, request: { op: "groups", provider } }],
    [remote, { connection, request: { op: "groups", provider: second } }],
    [local, { request: { op: "groups", provider } }],
  ]);
  for (const privateId of [row.key, row.launchId!, row.conversationId!, row.runId!, machine, member.selection]) {
    expect(JSON.stringify(calls())).not.toContain(privateId);
    expect(document.body.innerHTML).not.toContain(privateId);
  }
  setExtensionsPaused(true);
  expect(membership().size).toBe(0);
  expect(consolePanel()).toBeUndefined();
  expect(ui.page()).toBe("sessions");
  setExtensionsPaused(false);
  strip.click();
  expect(ui.page()).toBe("sessions");
  expect(providerWorkspace.rail[0].visible()).toBe(false);
  expect(invoke).toHaveBeenCalledWith("provider_console_disconnect", { connection });
});

it("discards a late projection from a disconnected handle and keeps installed notices live", async () => {
  let resolve!: (value: unknown) => void;
  const delayed = new Promise(done => { resolve = done; });
  publishInstalledProviders([installed]);
  const { membership, replace } = start((_, handle) => handle === connection ? delayed :
    { ...empty, notices: [handle ? "Replacement" : "Local"] });
  (await connect()).stop();
  const stale = consolePanel()!;
  expect(providerNotices(provider)).toEqual(["Local"]);
  disconnectConsole();
  replace("b".repeat(32));
  (await connect()).stop();
  disconnectConsole(stale);
  resolve({ generation, groups: [group], notices: ["Old"] });
  await settle();
  expect(providerNotices(stale.page().key)).toBeUndefined();
  expect(providerNotices(consolePanel()!.page().key)).toEqual(["Replacement"]);
  expect(providerNotices(provider)).toEqual(["Local"]);
  expect(membership().size).toBe(0);
});
