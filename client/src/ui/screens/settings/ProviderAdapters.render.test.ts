// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { providerAdapters } from "../../../extensions/providerAdapters";
import * as accounts from "../../../store/accounts";
import { agentPreviews } from "../../../store/agyPreview";
import * as preferences from "../../../store/settings";
import { page, setPage } from "../../../store/ui";
import { ProviderAdapters, providerRequirements } from "./ProviderAdapters";
import { openSettings } from "./sections";

vi.mock("./sections", () => ({ openSettings: vi.fn() }));

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  vi.restoreAllMocks();
  vi.clearAllMocks();
  document.body.replaceChildren();
  setPage("sessions");
});

function mount() {
  const [selected, select] = createSignal<string>();
  const change = vi.fn();
  dispose = render(() => createComponent(ProviderAdapters, {
    entries: providerAdapters, get selected() { return selected(); },
    get disabled() { return !preferences.settingsAvailable(); },
    select, onChange: change,
  }), document.body);
  return change;
}

const row = (agent: string) => document.querySelector<HTMLElement>(`[data-setting="provider.${agent}"]`)!;
const open = (agent: string) => row(agent).querySelector<HTMLButtonElement>(".adapter-toggle")!.click();

it("shows only the registered account and preview requirements without checking account or agent state", async () => {
  await preferences.settingsReady;
  const reads = Object.values(agentPreviews).flatMap(agent => [vi.spyOn(agent, "probe"), vi.spyOn(agent, "recheck")]);
  const load = vi.spyOn(accounts, "loadAccounts");
  const change = mount();
  expect(document.querySelector(".adapter-info")).toBeNull();
  for (const entry of providerAdapters) {
    const requirements = providerRequirements(entry);
    open(entry.agent);
    const details = row(entry.agent).querySelector(".adapter-info")!;
    expect(document.querySelectorAll(".adapter-info")).toHaveLength(1);
    const preview = ["qwen", "hermes", "agy"].includes(entry.agent);
    expect(requirements).toHaveLength(preview ? 2 : 1);
    for (const requirement of requirements) expect(details.textContent).toContain(requirement);
    expect(details.textContent?.includes("preview on the selected computer")).toBe(preview);
    expect(details.textContent?.includes("Manage agent previews")).toBe(preview);
  }
  expect(change).not.toHaveBeenCalled();
  expect(load).not.toHaveBeenCalled();
  expect(openSettings).not.toHaveBeenCalled();
  for (const read of reads) expect(read).not.toHaveBeenCalled();
});

it("routes Grok to Cursor accounts and Claude to its backend only on explicit actions", async () => {
  await preferences.settingsReady;
  const change = mount();
  open("grok");
  row("grok").querySelector<HTMLButtonElement>(".adapter-info button")!.click();
  expect(page()).toBe("accounts");
  expect(accounts.takeAccountProvider()).toBe("cursor");
  open("claude");
  row("claude").querySelector<HTMLButtonElement>(".adapter-info button:last-child")!.click();
  expect(openSettings).toHaveBeenCalledWith("claude-gateway");
  expect(change).not.toHaveBeenCalled();
});

it("keeps unavailable preferences distinct from a visible launcher", async () => {
  await preferences.settingsReady;
  vi.spyOn(preferences, "settingsAvailable").mockReturnValue(false);
  mount();
  const status = row("codex").querySelector<HTMLElement>(".extension-status")!;
  expect(status.textContent).toBe("Unknown");
  expect(status.dataset.tone).toBe("neutral");
  expect(row("codex").querySelector<HTMLButtonElement>("[role=switch]")!.disabled).toBe(true);
});
