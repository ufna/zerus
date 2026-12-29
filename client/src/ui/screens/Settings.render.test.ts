// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { ViewMemory } from "../view-memory";
import { translateWithCatalog } from "../../i18n";
import ru from "../../i18n.ru.json";
import { SettingsScreen } from "./Settings";
import { available, openSettings, resolveSection, section, setSection } from "./settings/sections";
import { settingsIndex } from "./settings/search";
import { keys, nativeText } from "../../store/shortcuts";
import { modelServers } from "../../store/modelServers";
import { agentPreviews } from "../../store/agyPreview";
import { teams } from "../../store/teams";
import { extensionEnabled, extensionIds, isRequiredExtension, preferenceIds, setExtensionEnabled } from "../../extensions/registry";
import { extensionOption, extensionOptions, optionIds, setExtensionOption } from "../../extensions/options";
import { packages } from "../../extensions/packages";
import { DEFAULTS, settingsReady, STORAGE_KEY } from "../../store/settings";
import { builtinPlan, defaultPlan, launcherOrder, planOrder, saveLauncherOrder, savePlanOrder } from "../../extensions/layouts";
import { launcherVisible, setLauncherVisible } from "../../extensions/providerVisibility";
import * as preferences from "../../store/settings";

const reads = vi.hoisted(() => ({ mount: vi.fn(), refresh: vi.fn() }));
vi.mock("./settings/Worktrees", () => ({
  WorktreesSection: () => { reads.mount(); return document.createElement("input"); },
  refreshWorktrees: reads.refresh,
}));
let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  vi.restoreAllMocks();
  document.body.replaceChildren();
  setSection("appearance");
  vi.clearAllMocks();
});
function mount() {
  const host = document.createElement("div");
  document.body.append(host);
  dispose = render(() => createComponent(SettingsScreen, {}), host);
}
const find = (selector: string) => document.querySelector<HTMLElement>(selector)!;
function type(field: HTMLElement, value: string) {
  field.focus();
  (field as HTMLInputElement).value = value;
  field.dispatchEvent(new Event("input", { bubbles: true }));
}
function key(el: HTMLElement, key: string) {
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
}

it("keeps unique routes in contiguous groups and resolves old links", () => {
  const sections = available();
  expect(sections.filter((s, i) => s.group !== sections[i - 1]?.group).map(s => s.group))
    .toEqual(["Interface", "Workspace", "Agents and models", "Automation", "Integrations", "System"]);
  expect(sections.filter(s => s.group === "Integrations").map(s => s.id)).toEqual(["telegram"]);
  expect(new Set(sections.map(s => s.id)).size).toBe(sections.length);
  for (const entry of sections) expect(resolveSection(entry.id)).toBe(entry.id);
  expect(resolveSection("analytics")).toBe("files");
  expect(resolveSection("antigravity")).toBe("agents");
  expect(resolveSection("invalid")).toBe("appearance");
});

it("highlights the Telegram group on the first search while its form loads", async () => {
  await settingsReady;
  mount();
  type(find(".set-sidebar input"), "Bot token");
  find(".set-result").click();
  await vi.waitFor(() => expect(find('[data-setting="telegram"]')).toBeTruthy());
  expect(find("[data-found]")?.dataset.setting).toBe("telegram");
  expect(section()).toBe("telegram");
});

it("retries saving a pause without turning the messenger back on", async () => {
  await settingsReady;
  const key = "extensions/messaging.telegram";
  const [unsaved, setUnsaved] = createSignal(false);
  vi.spyOn(preferences, "settingNeedsRetry").mockImplementation(k => k === key && unsaved());
  const set = preferences.setSetting;
  const save = vi.spyOn(preferences, "setSetting")
    .mockImplementationOnce(async (k, value) => {
      await set(k, value, { persist: false });
      setUnsaved(true);
      return false;
    })
    .mockImplementationOnce(async (k, value) => {
      const ok = await set(k, value);
      setUnsaved(false);
      return ok;
    });
  try {
    setSection("extensions");
    mount();
    const row = find('[data-setting="messaging.telegram"]');
    row.querySelector<HTMLElement>('[role="switch"]')!.click();
    await vi.waitFor(() => expect(row.textContent).toContain("may resume after a restart"));
    expect(extensionEnabled("messaging.telegram")).toBe(false);
    row.querySelector<HTMLButtonElement>('[role="alert"] button')!.click();
    await vi.waitFor(() => expect(row.querySelector('[role="alert"]')).toBeNull());
    expect(save.mock.calls).toEqual([[key, false], [key, false]]);
    expect(extensionEnabled("messaging.telegram")).toBe(false);
  } finally {
    save.mockRestore();
    await set(key, true);
  }
});

it("routes a hidden messenger to Extensions and restores its own settings on enable", async () => {
  await settingsReady;
  const search = (query: string) => settingsIndex(available(), label => label)(query);
  expect(search("Telegram")[0]?.section.id).toBe("telegram");
  try {
    await setExtensionEnabled("messaging.telegram", false);
    expect(available().some(s => s.id === "telegram")).toBe(false);
    expect(resolveSection("telegram")).toBe("extensions");
    expect(search("Telegram")[0]).toMatchObject({ section: { id: "extensions" }, anchor: "messaging.telegram" });
    expect(search("Bot token")).toEqual([]);
  } finally {
    await setExtensionEnabled("messaging.telegram", true);
  }
  expect(resolveSection("telegram")).toBe("telegram");
  expect(search("External Chat")[0]?.section.id).toBe("telegram");
});

it("ranks labels ahead of related terms, preserving distinct groups and English names in Russian", () => {
  vi.spyOn(packages, "supported").mockReturnValue(true);
  const search = settingsIndex(available(), source => translateWithCatalog(ru, "ru", source));
  for (const [q, id, anchor] of [
    ["ТЕМНАЯ", "appearance", "theme"], ["микрофон", "voice", "microphone"],
    ["горячие клавиши", "keyboard"], ["AGY", "agents"], ["qwen", "agents"], ["Hermes", "agents"],
    ["budget token", "files", "token-usage"], ["хранение токен", "files", "token-usage"],
    ["Analytics", "files", "analytics"], ["Аналитика", "files", "analytics"],
    ["Надёжность", "extensions", "analytics.reliability"],
    ["Порядок агентов в новой сессии", "extensions", "launcher-order"],
    ["Card order in Plan & agents", "extensions", "plan-order"],
    ["Activity breakdown", "extensions", "extension-packages"],
    ["Activity groups", "extensions", "extension-packages"],
    ["Extension profiles", "extensions", "extension-profiles"],
    ["Каталог расширений", "extensions", "extension-catalog"],
    ["Providers", "extensions", "provider-adapters"],
    ["Провайдеры", "extensions", "provider-adapters"],
    ["Provider adapters", "extensions", "provider-adapters"],
    ["Адаптеры провайдеров", "extensions", "provider-adapters"],
    ["For developers", "extensions", "catalog-versions"],
    ["Возможности и версии", "extensions", "catalog-versions"],
    ["Версии API", "extensions", "catalog-versions"],
    ["builtin.activity.reply", "extensions", "activity.reply-media"],
    ["studio.fleet-review", "extensions", "catalog-studio.fleet-review"],
    ["Профили расширений", "extensions", "extension-profiles"],
    ["Groups example", "extensions", "extension-packages"],
    ["Сводка активности", "extensions", "extension-packages"],
    ["Saved Activity snapshot", "extensions", "extension-packages"],
    ["Сохранённый снимок активности", "extensions", "extension-packages"],
    ["Machine cards per page", "extensions", "machineCards"],
    ["Accounts per preview page", "extensions", "limitPreview"],
    ["Token usage shortcut in Accounts", "extensions", "tokenShortcut"],
    ["Local package notices", "extensions", "packageNotices"],
    ["Расширения", "extensions"], ["media previews", "extensions", "activity.reply-media"],
    ["SessionS", "sessions"], ["SSH", "modelservers"], ["migration", "service", "migration"],
  ]) {
    const matches = search(q);
    expect(matches[0]?.section.id, q).toBe(id);
    expect(matches[0]?.anchor, q).toBe(anchor);
  }
  expect(search("width").filter(m => m.section.id === "appearance")).toHaveLength(1);
  expect(search("builtin.session.inspector").map(m => m.anchor)).toEqual([
    "session.claude-loops", "session.goal", "session.plan", "session.usage-breakdown",
  ]);
  expect(search("notifications").map(m => m.anchor)).toEqual(["questions", "phone-notifications"]);
  expect(search("   ")).toEqual([]);
});

it("navigates to the collapsed package API reference from Settings without inspecting versions", async () => {
  await settingsReady;
  vi.spyOn(packages, "supported").mockReturnValue(true);
  mount();
  type(find(".set-sidebar input"), "Features and versions");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("catalog-versions"));
  expect(find("[data-filter=catalog]").getAttribute("aria-pressed")).toBe("true");
  expect(find("[data-found]").hasAttribute("open")).toBe(false);
  expect(find("[data-found] .pc-slots")).toBeNull();
  type(find(".set-sidebar input"), "Providers");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("provider-adapters"));
});

it("keeps the existing built-ins on by default and stores each switch independently", async () => {
  await settingsReady;
  expect(Object.keys(DEFAULTS).filter(k => k.startsWith("extensions/")).sort())
    .toEqual(preferenceIds.map(id => `extensions/${id}`).sort());
  setSection("extensions");
  mount();
  const reports = find('[data-setting="analytics.tokens"]').closest(".set-group")!;
  expect(reports.querySelector("h3")?.textContent).toBe("Analytics");
  expect([...reports.querySelectorAll<HTMLElement>(".extension-setting")].map(el => el.dataset.setting))
    .toEqual(["analytics.tokens", "analytics.activity", "analytics.reliability", "analytics.voice"]);
  for (const id of preferenceIds) {
    const control = find(`[data-setting="${id}"] [role=switch]`);
    expect(control.getAttribute("aria-checked")).toBe("true");
    try {
      control.click();
      await vi.waitFor(() => expect(control.hasAttribute("disabled")).toBe(false));
      expect(control.getAttribute("aria-checked")).toBe("false");
      expect(JSON.parse(localStorage.getItem(STORAGE_KEY)!)[`extensions/${id}`]).toBe(false);
      for (const other of preferenceIds) expect(extensionEnabled(other)).toBe(other !== id);
    } finally {
      await setExtensionEnabled(id, true);
    }
    expect(control.getAttribute("aria-checked")).toBe("true");
  }
});

it("keeps an exact search destination for each grouped extension", async () => {
  await settingsReady;
  mount();
  type(find(".set-sidebar input"), "Observed timing in Teams");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("teams.observed-timing"));
  expect(find("[data-found]")?.closest(".set-group")?.querySelector("h3")?.textContent).toBe("Tasks and Teams");
  expect(find("[data-found] .extension-disclosure").getAttribute("aria-expanded")).toBe("true");
  expect(find("[data-found] .extension-panel").textContent).toContain("Agent Teams (preview)");
  expect(document.querySelectorAll(".extension-setting .extension-control [role=switch]")).toHaveLength(extensionIds.filter(id => !isRequiredExtension(id)).length);
});

it("opens a card from the keyboard, keeps owner settings visible and only navigates on request", async () => {
  await settingsReady;
  setSection("extensions");
  const save = vi.spyOn(preferences, "setSetting");
  mount();
  const input = find(".extension-tools input");
  type(input, "SESSION.PLAN");
  expect(document.querySelectorAll(".extension-card")).toHaveLength(1);
  key(input, "Enter");
  const button = find(".extension-disclosure");
  expect(document.activeElement).toBe(button);
  const panel = document.getElementById(button.getAttribute("aria-controls")!)!;
  expect(panel.hidden).toBe(true);
  button.click();
  expect(panel.hidden).toBe(false);
  expect(panel.textContent).toContain("steps for the current plan");
  expect(button.textContent).toContain("Plan & agents");
  type(input, "live metrics require");
  expect(find(".extension-card").dataset.setting).toBe("overview.machines");
  expect(find(".extension-card [data-setting=machineCards]").closest("[hidden]")).toBeNull();
  type(input, "session.processes");
  find(".extension-disclosure").click();
  expect(section()).toBe("extensions");
  expect(save).not.toHaveBeenCalled();
  find(".extension-panel .set-actions button").click();
  expect(section()).toBe("processes");
});

it("searches account groups and preview requirements but keeps full adapter IDs exact", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  const input = find(".extension-tools input");
  const ids = () => [...document.querySelectorAll<HTMLElement>(".adapter-row")].map(node => node.dataset.setting);
  type(input, "Cursor");
  expect(ids()).toEqual(["provider.cursor", "provider.grok"]);
  type(input, "provider.cursor");
  expect(ids()).toEqual(["provider.cursor"]);
  type(input, "agent preview");
  expect(ids()).toEqual(["provider.qwen", "provider.hermes", "provider.agy"]);
});

it("stores only the offered device options and keeps their values while the owner is off", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  const saved = () => JSON.parse(localStorage.getItem(STORAGE_KEY)!);
  expect(document.querySelectorAll(".extension-option")).toHaveLength(optionIds.length - 1);
  try {
    for (const id of ["machineCards", "limitPreview"] as const) {
      const option = extensionOptions[id], control = find(`[aria-label="${option.label}"]`);
      expect(extensionOption(id)).toBe(DEFAULTS[option.key]);
      control.click();
      const choices = [...document.querySelectorAll<HTMLElement>(".dropdown-list [role=option]")];
      expect(choices.map(el => Number(el.dataset.value))).toEqual(option.choices);
      choices[1].click();
      await vi.waitFor(() => expect(control.hasAttribute("disabled")).toBe(false));
      expect(saved()[option.key]).toBe(option.choices[1]);
      expect(extensionOption(id)).toBe(option.choices[1]);
    }
    // @ts-expect-error a caller cannot borrow another option’s choice
    expect(await setExtensionOption("machineCards", 8)).toBe(false);
    expect(extensionOption("machineCards")).toBe(2);
    for (const id of ["tokenShortcut", "packageNotices"] as const) {
      if (id === "packageNotices") type(find(".extension-tools input"), "Local package notices");
      const control = find(`[data-setting="${id}"] [role=switch]`);
      expect(control.getAttribute("aria-checked")).toBe("true");
      control.click();
      await vi.waitFor(() => expect(control.hasAttribute("disabled")).toBe(false));
      expect(saved()[extensionOptions[id].key]).toBe(false);
      expect(extensionOption(id)).toBe(false);
      expect(extensionEnabled("analytics.tokens")).toBe(true);
    }
    type(find(".extension-tools input"), "");
    await setExtensionEnabled("analytics.tokens", false);
    expect(find('[data-setting="tokenShortcut"] [role=switch]').hasAttribute("disabled")).toBe(true);
    type(find(".extension-tools input"), "Local package notices");
    expect(find('[data-setting="packageNotices"] [role=switch]').hasAttribute("disabled")).toBe(false);
    await setExtensionEnabled("analytics.tokens", true);
    expect(extensionOption("tokenShortcut")).toBe(false);
  } finally {
    await setExtensionEnabled("analytics.tokens", true);
    await Promise.all(optionIds.map(id => preferences.setSetting(extensionOptions[id].key, DEFAULTS[extensionOptions[id].key])));
  }
});

it("keeps default-on extensions inactive if device preferences were unavailable", async () => {
  await settingsReady;
  vi.spyOn(preferences, "settingsAvailable").mockReturnValue(false);
  setSection("extensions");
  mount();
  expect(find("#set-content [role=alert]").textContent).toContain("Could not load preferences");
  expect(document.querySelectorAll(".adapter-row [role=switch]:disabled")).toHaveLength(10);
  expect(extensionOption("packageNotices")).toBe(false);
  expect(extensionOption("tokenShortcut")).toBe(false);
  expect(await setExtensionOption("machineCards", 1)).toBe(false);
  expect(document.querySelectorAll(".extension-option button:disabled")).toHaveLength(optionIds.length - 1);
  type(find(".extension-tools input"), "Local package notices");
  expect(find('[data-setting="packageNotices"] [role=switch]').hasAttribute("disabled")).toBe(true);
  type(find(".extension-tools input"), "");
  for (const id of preferenceIds) {
    expect(extensionEnabled(id)).toBe(false);
    expect(await setExtensionEnabled(id, true)).toBe(false);
    expect(find(`[data-setting="${id}"] [role=switch]`).hasAttribute("disabled")).toBe(true);
  }
});

it("shows the team list width in Appearance and search only during the preview", () => {
  const [enabled, setEnabled] = createSignal(false);
  vi.spyOn(teams, "available").mockImplementation(enabled);
  mount();
  const slider = () => document.querySelector<HTMLInputElement>('[aria-label="Default team list width"]');
  const search = find(".set-sidebar input");
  type(search, "Team list width");
  expect(slider()).toBeNull();
  expect(find(".set-result")).toBeNull();
  setEnabled(true);
  expect(slider()?.value).toBe("1440");
  expect(find(".set-result").textContent).toContain("Team list width");
  setEnabled(false);
  expect(slider()).toBeNull();
  expect(find(".set-result")).toBeNull();
});

it("keeps a model server draft and search focus when the list arrives late", async () => {
  let finish!: () => void;
  const pending = new Promise<void>(resolve => { finish = resolve; });
  vi.spyOn(modelServers, "refreshList").mockReturnValueOnce(pending);
  setSection("modelservers");
  mount();
  await vi.waitFor(() => expect(find("#msf-name")).toBeTruthy());
  type(find("#msf-name"), "draft");
  const search = find(".set-sidebar input");
  type(search, "SSH");
  finish();
  await pending;
  await Promise.resolve();
  expect(document.activeElement).toBe(search);
  expect((find("#msf-name") as HTMLInputElement).value).toBe("draft");
});

it("removes the model server form and SSH search on disable without reopening an old link", async () => {
  await settingsReady;
  const reads = vi.spyOn(modelServers, "refreshList").mockResolvedValue();
  setSection("modelservers");
  mount();
  try {
    await vi.waitFor(() => expect(find("#msf-name")).toBeTruthy());
    await setExtensionEnabled("workspace.model-servers", false);
    expect(section()).toBe("extensions");
    expect(find("#msf-name")).toBeNull();
    expect(find("#set-nav-modelservers")).toBeNull();
    expect(resolveSection("modelservers")).toBe("extensions");
    openSettings("modelservers");
    expect(section()).toBe("extensions");
    const search = find(".set-sidebar input");
    type(search, "SSH");
    expect(find(".set-result")).toBeNull();
    type(search, "Model servers");
    expect(find(".set-result small")?.textContent).toBe("Extensions");
    type(search, "SSH");
    await setExtensionEnabled("workspace.model-servers", true);
    expect(find(".set-result small")?.textContent).toBe("Model servers");
    expect(section()).toBe("extensions");
    expect(reads).toHaveBeenCalledOnce();
    find(".set-result").click();
    await vi.waitFor(() => expect(reads).toHaveBeenCalledTimes(2));
  } finally {
    await setExtensionEnabled("workspace.model-servers", true);
  }
});

it("keeps navigation and filtering passive and reads a new section once", async () => {
  setSection("keyboard");
  mount();
  const tab = find("#set-nav-sessions");
  tab.focus();
  key(tab, "ArrowDown");
  expect(document.activeElement).toBe(find("#set-nav-worktrees"));
  const search = () => find(".set-sidebar input");
  type(search(), "worktree");
  key(search(), "ArrowDown");
  expect(document.activeElement).toBe(find(".set-result"));
  expect(section()).toBe("keyboard");
  expect(reads.mount).not.toHaveBeenCalled();
  find(".set-result").click();
  await Promise.resolve();
  expect(reads.mount).toHaveBeenCalledTimes(1);
  const form = find("#set-content input") as HTMLInputElement;
  form.value = "draft";
  type(search(), "automatic worktree cleanup");
  key(search(), "Enter");
  await Promise.resolve();
  expect(document.activeElement).toBe(find("#set-nav-worktrees"));
  expect(find("#set-content input")).toBe(form);
  expect(form.value).toBe("draft");
  expect(reads.refresh).not.toHaveBeenCalled();
  type(search(), "Qwen");
  openSettings("worktrees");
  expect(reads.refresh).toHaveBeenCalledTimes(1);
  expect((search() as HTMLInputElement).value).toBe("");
});

it("filters commands by name or actual chord, and never resets an invisible row", () => {
  setSection("keyboard");
  mount();
  const field = find(".kb-tools input");
  type(field, "OPEN SETTINGS");
  key(field, "Enter");
  expect(document.activeElement?.textContent).toContain("Open Settings");
  const reset = find(".kb-tools > button") as HTMLButtonElement;
  expect(reset.disabled).toBe(false);
  type(field, "no_such_command");
  expect(find(".kb-row")).toBeNull();
  expect(reset.disabled).toBe(true);
  type(field, nativeText(keys("go.overview")[0]));
  expect(find(".kb-row[tabindex='0']").textContent).toContain("Go to Overview");
  key(field, "Escape");
  expect(document.querySelectorAll(".kb-row").length).toBeGreaterThan(10);
});

it("restores a window search, opens a direct destination and can go back to results", async () => {
  const memory = new Map<symbol, unknown>();
  const open = () => {
    dispose = render(() => createComponent(ViewMemory.Provider, {
      value: memory, get children() { return createComponent(SettingsScreen, {}); },
    }), document.body.appendChild(document.createElement("div")));
  };
  open();
  type(find(".set-sidebar input"), "worktree");
  dispose!();
  open();
  expect((find(".set-sidebar input") as HTMLInputElement).value).toBe("worktree");
  expect(find(".set-result")).toBeTruthy();
  dispose!();
  openSettings("keyboard");
  open();
  expect((find(".set-sidebar input") as HTMLInputElement).value).toBe("");
  expect(find("#set-nav-keyboard").getAttribute("aria-selected")).toBe("true");
  find(".catalog-header button").click();
  await Promise.resolve();
  expect((find(".set-sidebar input") as HTMLInputElement).value).toBe("worktree");
  key(find(".set-sidebar input"), "Escape");
  expect(find(".set-result")).toBeNull();
});

it("opens extension profiles from Settings search and the manager button", async () => {
  await settingsReady;
  mount();
  type(find(".set-sidebar input"), "Extension profiles");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("dialog.extension-profiles")?.hasAttribute("open")).toBe(true));
  find("dialog.extension-profiles").dispatchEvent(new Event("cancel", { cancelable: true }));
  expect(find("dialog.extension-profiles")).toBeNull();
  find(".extension-more").click();
  find('[role=option][data-value="profiles"]').click();
  expect(find("dialog.extension-profiles").hasAttribute("open")).toBe(true);
});

it("discovers provider adapters and their capabilities with launcher visibility controls", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  const search = find(".extension-tools input");
  const rows = () => [...document.querySelectorAll<HTMLElement>(".adapter-row")].map(e => e.dataset.setting);
  expect(rows()).toEqual(["provider.codex", "provider.claude", "provider.kimi", "provider.qwen", "provider.hermes",
    "provider.cursor", "provider.agy", "provider.dsh", "provider.opencode", "provider.grok"]);
  find("[data-filter=providers]").click();
  expect(find(".extension-setting")).toBeNull();
  expect(document.querySelectorAll('.adapter-row [role=switch][aria-label$="in New session"]')).toHaveLength(10);
  type(search, "ACP");
  expect(rows()).toEqual(["provider.cursor", "provider.grok"]);
  type(search, "Model catalog");
  expect(rows()).toEqual(["provider.codex", "provider.claude", "provider.kimi", "provider.agy", "provider.opencode"]);
  type(search, "provider.kimi");
  expect(rows()).toEqual(["provider.kimi"]);
  find(".adapter-toggle").click();
  expect(find(".adapter-info").textContent).toContain("Message history");
  expect(find(".adapter-info").textContent).not.toContain("Launch options");
  type(search, "no-such-extension");
  expect(find("#set-content .catalog-empty").textContent).toContain("No matching extensions");
  type(find(".set-sidebar input"), "provider.grok");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("provider.grok"));
  expect(find("[data-found] .adapter-info").textContent).toContain("Cursor account group");
  expect((find(".extension-tools input") as HTMLInputElement).value).toBe("");
  expect(find(".extension-setting")).toBeTruthy();
});

const parts = () => [...document.querySelectorAll<HTMLElement>(".extension-order li")].map(e => e.dataset.part);
const settledOrder = () => vi.waitFor(() => expect(find(".extension-order ol")?.getAttribute("aria-busy")).toBe("false"));

it("moves hidden launchers without enabling them and resets separately from the card order", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  try {
    await setLauncherVisible("claude", false);
    find(".extension-more").click();
    find('[role=option][data-value="order"]').click();
    expect(parts()).toHaveLength(10);
    expect(find(".extension-order-caption button").hasAttribute("disabled")).toBe(true);
    const claude = find('[data-part="claude"]');
    expect(claude.querySelector(".chip")?.textContent).toBe("Hidden");
    find('[aria-label="Move Claude up"]').click();
    await settledOrder();
    expect(parts().slice(0, 2)).toEqual(["claude", "codex"]);
    expect(launcherOrder()?.[0]).toBe("claude");
    expect(find(".adapter-row").dataset.setting).toBe("provider.claude");
    expect(document.activeElement).toBe(claude);
    expect(launcherVisible("claude")).toBe(false);
    find(".extension-order [aria-pressed=false]").click();
    expect(parts()).toEqual(builtinPlan);
    const goal = find('[data-part="goal"]');
    goal.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true }));
    await settledOrder();
    expect(parts()).toEqual(["loops", "goal", "main", "plan", "agents"]);
    expect(document.activeElement).toBe(goal);
    find(".extension-order-caption button").click();
    await settledOrder();
    expect(planOrder()).toEqual(defaultPlan);
    expect(launcherOrder()?.[0]).toBe("claude");
    find(".extension-order [aria-pressed=false]").click();
    find(".extension-order-caption button").click();
    await settledOrder();
    expect(launcherOrder()).toBeUndefined();
    expect(find(".adapter-row").dataset.setting).toBe("provider.codex");
    expect(launcherVisible("claude")).toBe(false);
    find(".extension-heading button").click();
    expect(find(".extension-order")).toBeNull();
  } finally {
    await Promise.all([saveLauncherOrder(undefined), savePlanOrder(undefined), setLauncherVisible("claude", true)]);
  }
});

it("opens the right editor from Settings search and exits for an individual contribution", async () => {
  await settingsReady;
  mount();
  const jump = async (label: string, anchor: string) => {
    type(find(".set-sidebar input"), label);
    find(".set-result").click();
    await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe(anchor));
  };
  await jump("Card order in Plan & agents", "plan-order");
  expect(parts()).toEqual(builtinPlan);
  await jump("Agent order in New session", "launcher-order");
  expect(parts()).toHaveLength(10);
  await jump("Session goal", "session.goal");
  expect(find(".extension-order")).toBeNull();
});

it("refuses overlapping moves and reports an unsaved order", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  find(".extension-more").click();
  find('[role=option][data-value="order"]').click();
  let resolve!: (v: boolean) => void;
  const save = vi.spyOn(preferences, "setSetting").mockImplementationOnce(() => new Promise(r => { resolve = r; }));
  const row = find('[data-part="claude"]');
  const move = () => row.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true }));
  move();
  move();
  expect(save).toHaveBeenCalledOnce();
  resolve(false);
  await settledOrder();
  expect(find(".extension-order [role=alert]").textContent).toContain("Could not save");
  expect(parts()[0]).toBe("codex");
});

it("filters hidden agents and changes Grok visibility independently of Cursor", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  const grok = () => find('[data-setting="provider.grok"] [role=switch]');
  try {
    expect(grok().getAttribute("aria-label")).toBe("Show Grok Build in New session");
    grok().click();
    await vi.waitFor(() => expect(grok().hasAttribute("disabled")).toBe(false));
    expect(JSON.parse(localStorage.getItem(STORAGE_KEY)!)["client/launcher/grok"]).toBe(false);
    expect(launcherVisible("cursor")).toBe(true);
    expect(find(".adapter-info")).toBeNull();
    find("[data-filter=disabled]").click();
    expect(document.querySelectorAll(".adapter-row")).toHaveLength(1);
    expect(grok().getAttribute("aria-checked")).toBe("false");
    grok().click();
    await vi.waitFor(() => expect(find(".adapter-row")).toBeNull());
    expect(launcherVisible("grok")).toBe(true);
  } finally { await setLauncherVisible("grok", true); }
});

it("reports a refused launcher preference without changing the saved visibility", async () => {
  await settingsReady;
  vi.spyOn(preferences, "setSetting").mockResolvedValueOnce(false);
  setSection("extensions");
  mount();
  find(".adapter-row [role=switch]").click();
  await vi.waitFor(() => expect(find("#set-content [role=alert]").textContent).toContain("Could not save"));
  expect(launcherVisible("codex")).toBe(true);
});

it("finds disabled features, their options and exact destinations under restrictive filters", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  const search = find(".extension-tools input");
  type(search, "Machine cards per page");
  expect(find('.extension-setting').dataset.setting).toBe("overview.machines");
  try {
    await setExtensionEnabled("overview.machines", false);
    find("[data-filter=disabled]").click();
    expect(find(".adapter-row")).toBeNull();
    find(".extension-setting [role=switch]").click();
    await vi.waitFor(() => expect(find(".extension-setting")).toBeNull());
    expect(extensionEnabled("overview.machines")).toBe(true);
    type(find(".set-sidebar input"), "Scheduled tasks in the side panel");
    find(".set-result").click();
    await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("session.claude-loops"));
  } finally { await setExtensionEnabled("overview.machines", true); }
});

it("opens a provider from another section without probing agents, then routes explicit setup", async () => {
  await settingsReady;
  const probes = Object.values(agentPreviews).map(agent => vi.spyOn(agent, "recheck"));
  mount();
  type(find(".set-sidebar input"), "provider.qwen");
  find(".set-result").click();
  await vi.waitFor(() => expect(find("[data-found]")?.dataset.setting).toBe("provider.qwen"));
  const preview = find("[data-found] .adapter-info button:last-child");
  expect(preview.textContent).toBe("Manage agent previews");
  for (const probe of probes) expect(probe).not.toHaveBeenCalled();
  preview.click();
  expect(section()).toBe("agents");
  expect(find("#set-qwen-preview")).toBeTruthy();
  find("#set-content .set-actions button").click();
  expect(section()).toBe("extensions");
  expect(find("[data-setting='provider.qwen']")).toBeTruthy();
});

it("manages Agent Teams through the native switch, including the live-team confirmation", async () => {
  await settingsReady;
  const [active, setActive] = createSignal(false);
  vi.spyOn(teams, "available").mockImplementation(active);
  vi.spyOn(teams, "off").mockImplementation(() => active() ? null : "inactive");
  vi.spyOn(teams, "list").mockReturnValue(undefined);
  const preview = vi.spyOn(teams, "preview").mockImplementation(async on => { setActive(on); return { outcome: "done" }; });
  const preference = vi.spyOn(preferences, "setSetting");
  setSection("extensions");
  mount();
  const control = () => find('[data-setting="workspace.agent-teams"] [role=switch]');
  type(find(".extension-tools input"), "workspace.agent-teams");
  expect(control().getAttribute("aria-checked")).toBe("false");
  control().click();
  await vi.waitFor(() => expect(control().hasAttribute("disabled")).toBe(false));
  expect(control().getAttribute("aria-checked")).toBe("true");
  control().click();
  expect(find("dialog[open]").textContent).toContain("Teams on this computer stop being served");
  find("dialog[open] [data-cancel]").click();
  expect(preview).toHaveBeenCalledTimes(1);
  control().click();
  find("dialog[open] .solid-danger").click();
  expect(preview.mock.calls).toEqual([[true], [false]]);
  expect(preference).not.toHaveBeenCalledWith("extensions/workspace.agent-teams", expect.anything());
});

it("explains why Tasks stays on and offers no preference switch", async () => {
  await settingsReady;
  setSection("extensions");
  mount();
  type(find(".extension-tools input"), "workspace.tasks");
  const card = find('[data-setting="workspace.tasks"]');
  expect(card.closest(".set-group")?.querySelector("h3")?.textContent).toBe("Tasks and Teams");
  expect(card.querySelector(".extension-status")?.textContent).toBe("Required");
  expect(card.querySelector("[role=switch]")).toBeNull();
  card.querySelector<HTMLButtonElement>(".extension-disclosure")!.click();
  expect(card.querySelector(".extension-panel")?.textContent).toContain("track assignments and reports");
});
