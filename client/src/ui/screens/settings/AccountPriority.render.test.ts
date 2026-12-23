// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createComponent, createSignal } from "solid-js";
import type { AccountPriority } from "../../../store/maintenance";
import { commitSessionsWidth, openPriority, setPage, setSessionsWidth, type PriorityTarget } from "../../../store/ui";
import { AccountOrder } from "./AccountPriority";
import { ProjectPriority } from "./ProjectPriority";

vi.mock("../../../bridge", () => ({ inTauri: () => false }));
vi.mock("../../../store/ui", async () => {
  const { createSignal } = await import("solid-js");
  const [sessionsWidth, setSessionsWidth] = createSignal(427);
  return { setPage: vi.fn(), openPriority: vi.fn(), sessionsWidth, setSessionsWidth, commitSessionsWidth: vi.fn() };
});
vi.mock("../../../store/accounts", () => ({
  accountsPage: () => ({ hosts: [
    { computer: "", name: "Linux", online: true }, { computer: "mac", name: "Mac", online: true },
    { computer: "laptop", name: "Laptop", online: false },
  ], accounts: [
    ["primary", "codex", "chatgpt", "Pro"], ["second", "codex", "apiKey", ""],
    ["backup", "claude"], ["third", "kimi"], ["extra", "cursor"],
  ].map(([id, provider, auth_method, plan]) =>
    ({ label: id, provider,
      members: [{ priority_key: id, id, host: "", usage: { identity: { auth_method, plan } },
        priority_state: id === "primary" ? "limited" : "available", installed: true, online: true, signed_in: true, machine: "Linux" }] })) }),
}));
vi.mock("../../../store/projects", () => ({
  projectsPage: () => ({ projects: [
    { id: "p", name: "Example", accessible: true, is_default: true, color: "#345678", folders: [] },
    { id: "two", name: "Second", accessible: true, palette: 2, folders: [{ name: "docs", path: "/srv/catalog", computer: "studio" }] },
  ] }),
}));

let dispose: () => void;
afterEach(() => { dispose(); document.body.replaceChildren(); setSessionsWidth(427); vi.clearAllMocks(); });
function mount(value: AccountPriority = {
  global: { codex: { order: ["primary", "second"], switch_on_limit: true } }, projects: {},
}, target?: PriorityTarget) {
  const panel = document.body.appendChild(document.createElement("div"));
  const [policy, set] = createSignal(value);
  dispose = render(() => createComponent(AccountOrder, {
    target, get value() { return policy(); }, disabled: false, recovery: true, change: set,
  }), panel);
  return policy;
}
const click = (selector: string) => document.querySelector<HTMLButtonElement>(selector)!.click();
const button = (text: string) => Array.from(document.querySelectorAll("button")).find(el => el.textContent === text)!.click();
const check = (text: string) => [...document.querySelectorAll("label")].find(el => el.textContent?.includes(text))!.querySelector("input")!.click();
function select(label: string, value: string) {
  click('[aria-label="' + label + '"]');
  Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(el => el.textContent?.includes(value))!.click();
}

const tiles = (selector: string) => [...document.querySelectorAll(selector + " .agent-tile")].map(tile => tile.getAttribute("title"));

it("shows agent artwork, sign-in methods and the change of agent before adding a fallback", async () => {
  const policy = mount({ global: {}, projects: {} });
  expect(tiles(".priority-tabs")).toEqual(["Codex", "Claude", "Kimi"]);
  await vi.waitFor(() => expect(document.querySelectorAll(".priority-tabs .agent-logo")).toHaveLength(3));
  expect(document.querySelector(".priority-empty")?.textContent).toContain("add Claude or Kimi");
  const add = () => click('button[aria-label="Add to order"]');
  const options = () => [...document.querySelectorAll<HTMLElement>(".dropdown-list [role=option]")];
  add();
  expect(options().map(row => row.dataset.value)).toEqual(["primary", "second"]);
  expect(tiles(".priority-option")).toEqual(["Codex", "Codex"]);
  expect(options()[0].textContent).toContain("ChatGPT Pro");
  expect(options()[1].textContent).toContain("API key");
  options()[0].click();
  add();
  expect(options().map(row => row.dataset.value)).toEqual(["second", "claude:backup", "kimi:third"]);
  expect(tiles(".priority-option")).toEqual(["Codex", "Claude", "Kimi"]);
  expect(options()[0].querySelector(".priority-warn")).toBeNull();
  expect(options()[1].querySelector(".priority-warn")).not.toBeNull();
  expect(options()[1].getAttribute("aria-label")).toContain("Agent change from Codex to Claude");
  options()[1].click();
  expect(tiles(".priority-account")).toEqual(["Codex", "Claude"]);
  expect(policy().global.codex.allow_agent_change).toBe(false);
});

it("shares the Projects divider and keeps the selected rule while resizing", () => {
  const policy = mount(undefined, { from: "projects", project: "two", agent: "claude" });
  const original = policy();
  const layout = document.querySelector<HTMLElement>(".catalog-layout.priority-layout")!;
  const pane = layout.querySelector<HTMLElement>(".catalog-sidebar.priority-side")!;
  const width = () => pane.style.getPropertyValue("--pane-w");
  expect(width()).toBe("427px");
  setSessionsWidth(460);
  expect(width()).toBe("460px");
  Object.defineProperty(layout, "clientWidth", { value: 1200 });
  Object.defineProperty(pane, "offsetWidth", { value: 460 });
  const handle = pane.querySelector<HTMLElement>('[role="separator"]')!;
  handle.setPointerCapture = vi.fn();
  const pointer = (type: string, x: number) => handle.dispatchEvent(new PointerEvent(type, {
    bubbles: true, isPrimary: true, button: 0, pointerId: 1, clientX: x,
  }));
  pointer("pointerdown", 460);
  pointer("pointermove", 380);
  expect(width()).toBe("380px");
  pointer("pointerup", 380);
  expect(commitSessionsWidth).toHaveBeenCalledTimes(1);
  expect(policy()).toBe(original);
  expect(layout.querySelector(".proj-item.on")?.textContent).toContain("Second");
  expect(layout.querySelector(".priority-tabs [aria-pressed=true]")?.textContent).toContain("Claude");
});

it("retains a project order and consent across pauses, inheritance, reload and explicit deletion", () => {
  const policy = mount();
  click('[aria-label="Move down"]');
  expect(policy().global.codex.order).toEqual(["second", "primary"]);
  click(".priority-projects button");
  button("Custom order");
  expect(policy().projects.p.codex.switch_on_limit).toBe(false);
  click(".priority-switch [role=switch]");
  click('[aria-label="Remove"]');
  expect(policy().projects.p.codex.order).toEqual(["primary"]);
  expect(policy().projects.p.codex.switch_on_limit).toBe(true);
  expect(document.body.textContent).toContain("Switching requires two accounts");
  click(".priority-master [role=switch]");
  click(".priority-side > .priority-link");
  click(".priority-master [role=switch]");
  click(".priority-projects button");
  expect(policy().paused).toBe(true);
  expect(policy().paused_projects).toEqual(["p"]);
  button("No priority");
  expect(policy().projects.p.codex.mode).toBe("off");
  click('[aria-label="Project priority"] button:first-child');
  expect(policy().projects.p.codex.mode).toBe("inherit");
  dispose(); document.body.replaceChildren();
  const restored = mount(JSON.parse(JSON.stringify(policy())));
  click(".priority-projects button");
  button("Custom order");
  expect(restored().projects.p.codex.order).toEqual(["primary"]);
  expect(restored().projects.p.codex.switch_on_limit).toBe(true);
  button("Delete custom order");
  expect(restored().projects.p).toBeDefined();
  button("Delete");
  expect(restored().projects).toEqual({});
  expect(restored().global.codex.order).toEqual(["second", "primary"]);
});

it("warns at each boundary, requires separate consent, and keeps the first agent fixed", () => {
  const policy = mount();
  select("Add to order", "backup");
  expect(policy().global.codex.order).toEqual(["primary", "second", "claude:backup"]);
  expect(document.body.textContent).toContain("Agent change from Codex to Claude");
  expect(policy().global.codex.allow_agent_change).toBe(false);
  check("Allow automatic changes");
  expect(policy().global.codex.allow_agent_change).toBe(true);
  const items = () => document.querySelectorAll<HTMLElement>(".priority-account");
  items()[2].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true }));
  expect(policy().global.codex.order).toEqual(["primary", "claude:backup", "second"]);
  expect(policy().global.codex.allow_agent_change).toBe(false);
  expect(document.body.textContent).toContain("Agent change from Claude to Codex");
  expect(items()[0].querySelector<HTMLButtonElement>('[aria-label="Remove"]')!.disabled).toBe(true);
  expect(items()[1].querySelector<HTMLButtonElement>('[aria-label="Move up"]')!.disabled).toBe(true);
  items()[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true }));
  expect(policy().global.codex.order[0]).toBe("primary");
});

it("summarizes the effective project policy including inherited agent changes", () => {
  const panel = document.body.appendChild(document.createElement("div"));
  dispose = render(() => createComponent(ProjectPriority, { id: "p", form: {
    enabled: true, rules: { session_limit: true }, session_limit_mode: "reset", delays: {},
    account_priority: { global: { codex: { order: ["primary", "claude:backup"], switch_on_limit: true, allow_agent_change: true } },
      projects: { p: { kimi: { order: [], mode: "off", switch_on_limit: false } } } },
  } }), panel);
  expect(panel.textContent).toContain("Codex primary → Claude backup");
  expect(tiles(".proj-agent")).toEqual(["Codex", "Claude", "Kimi"]);
  expect(panel.textContent).toContain("Agent change");
  expect(panel.textContent).toContain("No priority");
  click(".proj-priority-row:last-child");
  expect(openPriority).toHaveBeenCalledWith({ from: "projects", project: "p", agent: "kimi" });
});

it("previews the chosen host, skips a full account, and distinguishes missing and offline", () => {
  const policy = mount();
  const text = () => document.querySelector(".priority-preview")!.textContent;
  expect(text()).toContain("Next launch uses second");
  expect(text()).toContain("#2");
  select("Preview on computer", "Mac");
  expect(text()).toContain("Choose an account manually");
  select("Preview on computer", "Laptop");
  expect(text()).toContain("Choose an online computer");
  expect(policy().global.codex.order).toEqual(["primary", "second"]);
});

it("filters exceptions across agents without losing the selected draft", () => {
  const policy = mount({ global: {}, projects: { other: { claude: { order: ["backup"], switch_on_limit: false } } } });
  click(".priority-filter button");
  expect(document.querySelector(".priority-projects")!.textContent).toContain("Claude custom");
  expect(document.querySelector(".priority-projects")!.textContent).not.toContain("Example");
  click(".priority-projects button");
  click(".priority-tabs button:nth-child(2)");
  expect(document.querySelector(".priority-account")!.textContent).toContain("backup");
  expect(policy().projects.other.claude.order).toEqual(["backup"]);
});

it("opens the requested project and agent, then returns to the originating screen", () => {
  mount(undefined, { from: "projects", project: "two", agent: "claude" });
  expect(document.querySelector(".priority-tabs [aria-pressed=true]")!.textContent).toContain("Claude");
  expect(document.querySelector(".priority-projects .on")!.textContent).toContain("Second");
  click(".priority-side-close");
  expect(setPage).not.toHaveBeenCalled();
  click(".priority-path button");
  expect(setPage).toHaveBeenCalledWith("projects");
});

it("uses the project catalog, folder search, keyboard navigation and a bounded page", async () => {
  const projects = Object.fromEntries(Array.from({ length: 205 }, (_, i) =>
    ["extra-" + i, { codex: { order: ["primary"], switch_on_limit: false } }]));
  mount({ global: {}, projects });
  const rows = () => document.querySelectorAll<HTMLButtonElement>(".priority-projects button");
  const input = document.querySelector<HTMLInputElement>(".priority-side input")!;
  const key = (node: Element, key: string) => node.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  expect(rows()).toHaveLength(200);
  expect(rows()[0].querySelector(".su-pldefault")!.textContent).toBe("Default");
  expect(rows()[0].querySelector<HTMLElement>(".su-plabel")!.style.getPropertyValue("--entity")).toBe("#345678");
  expect(rows()[0].querySelector(".proj-priority-badge")).toBeNull();
  key(rows()[0], "End");
  await Promise.resolve();
  expect(rows()).toHaveLength(7);
  expect(document.activeElement?.textContent).toContain("extra-204");
  for (const query of ["studio", "docs", "/srv/catalog"]) {
    input.value = query;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect(rows()).toHaveLength(1);
    expect(rows()[0].textContent).toContain("Second");
  }
  key(input, "Enter");
  await Promise.resolve();
  expect(document.activeElement).toBe(rows()[0]);
  key(input, "Escape");
  key(rows()[1], "ArrowUp");
  expect(rows()[0].classList.contains("on")).toBe(true);
});
