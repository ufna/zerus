// @vitest-environment happy-dom
import { expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createComponent, createSignal } from "solid-js";
import type { AccountPriority } from "../../../store/maintenance";
import { AccountOrder } from "./AccountPriority";

vi.mock("../../../bridge", () => ({ inTauri: () => false }));
vi.mock("../../../store/accounts", () => ({
  accountsPage: () => ({ accounts: ["primary", "second"].map((id) =>
    ({ label: id, provider: "codex", members: [{ priority_key: id, id }] })) }),
}));
vi.mock("../../../store/projects", () => ({
  projectsPage: () => ({ projects: [{ id: "p", name: "Example", accessible: true }] }),
}));

it("keeps project edits separate and disables switching when only one account remains", () => {
  const panel = document.body.appendChild(document.createElement("div"));
  const [value, set] = createSignal<AccountPriority>({
    global: { codex: { order: ["primary", "second"], switch_on_limit: true } }, projects: {},
  });
  const dispose = render(() => createComponent(AccountOrder, {
    get value() { return value(); }, disabled: false, recovery: true, change: set,
  }), panel);
  try {
    const click = (selector: string) => panel.querySelector<HTMLButtonElement>(selector)!.click();
    click('[aria-label="Move down"]');
    expect(value().global.codex.order).toEqual(["second", "primary"]);
    click('[aria-label="Project"]');
    const item = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(el => el.textContent === "Example");
    item!.click();
    click('input[type="checkbox"]');
    click('[aria-label="Remove"]');
    expect(value().projects.p.codex).toEqual({ order: ["primary"], switch_on_limit: false });
    expect(value().global.codex.switch_on_limit).toBe(true);
    click('input[type="checkbox"]');
    expect(value().projects).toEqual({});
  } finally { dispose(); panel.remove(); }
});
