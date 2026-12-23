// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createComponent, createSignal } from "solid-js";
import type { AccountPriority } from "../../../store/maintenance";
import { AccountOrder } from "./AccountPriority";
import { ProjectPriority } from "./ProjectPriority";

vi.mock("../../../bridge", () => ({ inTauri: () => false }));
vi.mock("../../../store/ui", () => ({ setPage: vi.fn() }));
vi.mock("../../../store/accounts", () => ({
  accountsPage: () => ({ accounts: ["primary", "second", "backup"].map((id) =>
    ({ label: id, provider: id === "backup" ? "claude" : "codex",
      members: [{ priority_key: id, id, installed: true, online: true, signed_in: true, machine: "Linux" }] })) }),
}));
vi.mock("../../../store/projects", () => ({
  projectsPage: () => ({ projects: [{ id: "p", name: "Example", accessible: true }] }),
}));

let dispose: () => void;
afterEach(() => { dispose(); document.body.replaceChildren(); });
function mount(value: AccountPriority = {
  global: { codex: { order: ["primary", "second"], switch_on_limit: true } }, projects: {},
}) {
  const panel = document.body.appendChild(document.createElement("div"));
  const [policy, set] = createSignal(value);
  dispose = render(() => createComponent(AccountOrder, {
    get value() { return policy(); }, disabled: false, recovery: true, change: set,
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

it("retains a project order and consent across pauses, inheritance, reload and explicit deletion", () => {
  const policy = mount();
  click('[aria-label="Move down"]');
  expect(policy().global.codex.order).toEqual(["second", "primary"]);
  select("Project", "Example");
  button("Custom order");
  expect(policy().projects.p.codex.switch_on_limit).toBe(false);
  check("Continue on");
  click('[aria-label="Remove"]');
  expect(policy().projects.p.codex.order).toEqual(["primary"]);
  expect(policy().projects.p.codex.switch_on_limit).toBe(true);
  expect(document.body.textContent).toContain("Switching requires two accounts");
  check("Use priority in this project");
  check("Use account priority");
  expect(policy().paused).toBe(true);
  expect(policy().paused_projects).toEqual(["p"]);
  button("No priority");
  expect(policy().projects.p.codex.mode).toBe("off");
  click('[aria-label="Project priority"] button:first-child');
  expect(policy().projects.p.codex.mode).toBe("inherit");
  dispose(); document.body.replaceChildren();
  const restored = mount(JSON.parse(JSON.stringify(policy())));
  select("Project", "Example");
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
  expect(panel.textContent).toContain("Agent change");
  expect(panel.textContent).toContain("No priority");
});
