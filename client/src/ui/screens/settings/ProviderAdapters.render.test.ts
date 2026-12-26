// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { capabilities, providerAdapters } from "../../../extensions/providerAdapters";
import * as accounts from "../../../store/accounts";
import { agentPreviews } from "../../../store/agyPreview";
import * as preferences from "../../../store/settings";
import { page, setPage } from "../../../store/ui";
import { ProviderAdapters, providerRequirements, providerSummary } from "./ProviderAdapters";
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

it("keeps a labelled disclosure and a separate New session control on every provider card", async () => {
  await preferences.settingsReady;
  const change = mount();
  for (const entry of providerAdapters) {
    const card = row(entry.agent);
    const disclosure = card.querySelector<HTMLButtonElement>(".extension-disclosure")!;
    const visibility = card.querySelector<HTMLButtonElement>("[role=switch]")!;
    const panel = document.getElementById(disclosure.getAttribute("aria-controls")!)!;
    const label = document.getElementById(disclosure.getAttribute("aria-labelledby")!)!;
    const hint = document.getElementById(disclosure.getAttribute("aria-describedby")!)!;
    expect(label.textContent).toBe(entry.label);
    expect(hint.textContent).toBe(providerSummary(entry));
    expect(visibility.getAttribute("aria-label")).toBe(`Show ${entry.label} in New session`);
    expect(disclosure.contains(visibility)).toBe(false);
    expect(disclosure.textContent).not.toContain(entry.id);
    expect(disclosure.querySelector(".chip")).toBeNull();
    expect(panel.hidden).toBe(true);
    disclosure.click();
    expect(disclosure.getAttribute("aria-expanded")).toBe("true");
    expect(panel.hidden).toBe(false);
    expect(panel.textContent).toContain(entry.id);
    for (const key of entry.capabilities) expect(panel.textContent).toContain(capabilities[key].label);
    disclosure.click();
    expect(panel.hidden).toBe(true);
    expect(disclosure.getAttribute("aria-expanded")).toBe("false");
  }
  expect(change).not.toHaveBeenCalled();
  row("grok").querySelector<HTMLButtonElement>("[role=switch]")!.click();
  expect(change).toHaveBeenCalledExactlyOnceWith("grok", false);
  expect(document.querySelector(".adapter-info")).toBeNull();
});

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
  const visibility = row("codex").querySelector<HTMLButtonElement>("[role=switch]")!;
  expect(visibility.disabled).toBe(true);
  expect(visibility.getAttribute("aria-checked")).toBe("false");
  open("codex");
  expect(row("codex").querySelector(".adapter-info")).not.toBeNull();
});
