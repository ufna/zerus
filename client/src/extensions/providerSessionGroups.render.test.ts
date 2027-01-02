// @vitest-environment happy-dom
import { createComponent, createRoot } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as ui from "../store/ui";
import { ProviderTab } from "../ui/providers/ProviderScreen";
import { openSessionGroup } from "../ui/sessions/SessionList";
import type { Session } from "../ui/sessions/types";
import type { InstalledProvider } from "./localProviders";
import { providerWorkspace, publishInstalledProviders } from "./providerWorkspace";
import { trackSessionMembership } from "./sessionGroups";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke }));
const machine = crypto.randomUUID();
const cleanup: (() => void)[] = [];

function provider(id: string, name: string, label: string, action: string) {
  const pin = () => crypto.randomUUID().replaceAll("-", "");
  const installation: InstalledProvider = {
    id, name, generation: pin(), digest: pin() + pin(), enabled: true,
    session: { phase: "active", targets: 1, expires: Math.floor(Date.now() / 1000) + 3600 },
  };
  const member = { machine, launch: crypto.randomUUID(), run: crypto.randomUUID(), conversation: crypto.randomUUID(),
    primary: false, label, selection: "member." + pin() };
  const row = { computer: "", key: crypto.randomUUID(), launchId: member.launch,
    runId: member.run, conversationId: member.conversation } as Session;
  const report = { generation: crypto.randomUUID(), groups: [{ id: "main", label: name, members: [member] }] };
  const view = { revision: 1, title: name, rows: [], actions: [{ id: "save", label: action }] };
  const token = pin();
  const command = { op: "command", provider: id, surface: "tab", selection: member.selection, id: "save", token };
  const offer = vi.fn(() => ({ token: pin(), view })).mockReturnValueOnce({ token, view });
  return { installation, member, row, report, offer, action, command };
}

afterEach(() => {
  for (const stop of cleanup.splice(0).reverse()) stop();
  document.body.replaceChildren();
  publishInstalledProviders([]);
  ui.setDetailTab("activity");
  ui.setSelectedKey(undefined);
  vi.useRealTimers();
  vi.restoreAllMocks();
  invoke.mockReset();
});

it("routes identical action IDs by member binding even after labels coincide and one provider rejects a stale offer", async () => {
  vi.useFakeTimers();
  const sky = provider("north.weather", "Rainfall", "Gauge №3", "Save reading");
  const print = provider("ink.press", "Proofs", "Épreuve <B>", "Save proof");
  const sources = [sky, print];
  const rows = sources.map(item => item.row);
  vi.spyOn(ui, "selected").mockImplementation(() => rows.find(row => row.key === ui.selectedKey()));
  invoke.mockImplementation(async (name, { request }) => {
    if (name !== "provider_views") return;
    const item = sources.find(item => item.installation.id === request.provider)!;
    if (request.op === "groups") return item.report;
    if (request.op === "view") return item.offer();
    if (request.op === "command") return { status: item === sky ? "stale" : "applied" };
  });
  publishInstalledProviders(sources.map(item => item.installation));
  const memberships = createRoot(stop => {
    cleanup.push(stop);
    providerWorkspace.mount();
    return trackSessionMembership(() => rows, () => machine);
  });
  const panel = document.body.appendChild(document.createElement("div"));
  cleanup.push(render(() => createComponent(ProviderTab, {}), panel));
  const button = () => panel.querySelector<HTMLButtonElement>(".provider-actions button")!;
  const commands = () => invoke.mock.calls.filter(([name, args]) =>
    name === "provider_views" && args.request.op === "command").map(([, args]) => args.request);
  async function open(item: typeof sky) {
    const group = memberships().get(item.row.key)!;
    const card = document.body.appendChild(document.createElement("div"));
    cleanup.push(render(() => group.strip!(() => openSessionGroup(item.row.key, group)), card));
    expect(card.querySelector("bdi")?.textContent).toBe(item.member.label);
    card.querySelector("button")!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(button().textContent).toBe(item.action);
  }

  await vi.advanceTimersByTimeAsync(0);
  await open(sky);
  const original = button();
  original.focus();
  sky.member.label = print.member.label;
  await vi.advanceTimersByTimeAsync(10_000);
  expect(memberships().get(sky.row.key)?.label).toBe(print.member.label);
  expect(button()).toBe(original);
  original.click();
  await vi.advanceTimersByTimeAsync(0);
  expect(original.disabled).toBe(true);
  expect(panel.querySelector("[role=alert]")).toBeTruthy();

  await open(print);
  expect(button().disabled).toBe(false);
  button().click();
  await vi.advanceTimersByTimeAsync(0);
  const retired = button();
  expect(retired.disabled).toBe(false);
  publishInstalledProviders([sky.installation]);
  expect(memberships().has(print.row.key)).toBe(false);
  document.body.append(retired);
  retired.click();
  expect(commands()).toEqual([sky.command, print.command]);
});
