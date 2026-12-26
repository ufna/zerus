// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import sample from "../../../extensions/examples/activity-groups.json";
import inspector from "../../../extensions/examples/inspector.json";
import { validActivityRules } from "../../../extensions/activityRules";
import type { PackageManifest } from "../../../extensions/packages";
import { ActivityRuleEditor } from "./ActivityRuleEditor";

const host = document.createElement("div");
let cleanup: (() => void) | undefined;
afterEach(() => {
  cleanup?.();
  host.remove();
});
function editor() {
  const manifest = structuredClone(sample) as PackageManifest;
  manifest.contributes.push(...(inspector as PackageManifest).contributes);
  manifest.requires.features.push(...inspector.requires.features.slice(1));
  manifest.permissions.push(...inspector.permissions);
  const original = JSON.stringify(manifest);
  const apply = vi.fn(), cancel = vi.fn();
  document.body.appendChild(host);
  cleanup = render(() => createComponent(ActivityRuleEditor, { manifest, apply, cancel }), host);
  const button = (text: string) => {
    const b = [...host.querySelectorAll("button")].find(el => el.textContent === text);
    if (!b) throw new Error("Missing action " + text);
    return b;
  };
  const id = () => host.querySelector<HTMLInputElement>("input")!;
  function rename(name: string) {
    id().value = name;
    id().dispatchEvent(new Event("input", { bubbles: true }));
  }
  const kind = (k: string) => host.querySelector<HTMLButtonElement>('[aria-label="' + k + '"]')!;
  return { button, kind, id, rename, manifest, original, apply, cancel };
}

it("edits a copy, moves kinds, changes the display and preserves other contributions", () => {
  const { button, kind, id, rename, manifest, original, apply } = editor();
  expect(id().value).toBe("messages");
  expect(kind("AgentMessage").getAttribute("aria-pressed")).toBe("true");
  button("Add group").click();
  expect(button("Add group").disabled).toBe(true);
  expect(button("Use JSON").disabled).toBe(true);
  kind("AgentMessage").click();
  kind("PermissionRequest").click();
  for (const invalid of ["messages", "Bad", "-id", "id-", ""]) {
    rename(invalid);
    expect(button("Use JSON").disabled).toBe(true);
  }
  rename("observed");
  button("Counts").click();
  button("Use JSON").click();
  expect(apply).toHaveBeenCalledOnce();
  const result = JSON.parse(apply.mock.calls[0][0]);
  const rules = result.contributes[0].rules;
  expect(validActivityRules(rules)).toBe(true);
  expect(rules.display).toBe("counts");
  expect(rules.groups[3]).toEqual({ id: "observed", kinds: ["AgentMessage", "PermissionRequest"] });
  expect(rules.groups[0].kinds).toEqual(["UserPromptSubmit"]);
  expect(result.contributes.slice(1)).toEqual(inspector.contributes);
  expect(result.permissions).toEqual(manifest.permissions);
  expect(JSON.stringify(manifest)).toBe(original);
});

it("offers the fixed rate without losing a custom draft when switching back", () => {
  const { button, id, rename, manifest, original, apply } = editor();
  rename("edited");
  button("Tool failure rate").click();
  expect(host.querySelector(".rule-kinds")).toBeNull();
  expect(host.textContent).toContain("replaces the current groups");
  button("Bars").click();
  expect(id().value).toBe("edited");
  button("Tool failure rate").click();
  button("Use JSON").click();
  const next = JSON.parse(apply.mock.calls[0][0]);
  expect(next.contributes[0].rules).toEqual({ display: "percentage", groups: [
    { id: "successes", kinds: ["PostToolUse"] },
    { id: "failures", kinds: ["PostToolUseFailure"] },
  ] });
  expect(next.permissions).toEqual(manifest.permissions);
  expect(next.contributes.slice(1)).toEqual(inspector.contributes);
  expect(JSON.stringify(manifest)).toBe(original);
});

it("limits kinds, confirms removals and never mutates a cancelled draft", () => {
  const { button, kind, manifest, original, apply, cancel } = editor();
  for (const k of ["TurnStarted", "Stop", "PermissionRequest", "Interrupt", "PermissionResult", "ToolProgress"])
    kind(k).click();
  expect(kind("CompactFailure").disabled).toBe(true);
  expect(kind("TurnStarted").disabled).toBe(false);
  kind("TurnStarted").click();
  expect(kind("CompactFailure").disabled).toBe(false);
  button("Remove group…").click();
  button("Keep").click();
  expect(kind("Stop").getAttribute("aria-pressed")).toBe("true");
  for (let i = 0; i < 2; i++) {
    button("Remove group…").click();
    button("Remove").click();
  }
  expect(button("Remove group…").disabled).toBe(true);
  button("Cancel").click();
  expect(cancel).toHaveBeenCalledOnce();
  expect(apply).not.toHaveBeenCalled();
  expect(JSON.stringify(manifest)).toBe(original);
});
