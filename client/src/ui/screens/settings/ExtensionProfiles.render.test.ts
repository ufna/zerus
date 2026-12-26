// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import * as manager from "../../../extensions/profileManager";
import { MAX_PROFILES, captureProfile, encodeProfiles } from "../../../extensions/profiles";
import { STORAGE_KEY, flag, restoreSettings, setSetting, settingsReady } from "../../../store/settings";
import { ExtensionProfiles } from "./ExtensionProfiles";

const host = document.createElement("div");
const library = "client/extensionProfiles";
const tokens = "extensions/analytics.tokens";
let dispose: () => void;
function mount() {
  const close = vi.fn();
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionProfiles, { close }), host);
  return close;
}
function button(label: string, root: Element = host) {
  const control = [...root.querySelectorAll("button")].find(el => (el.getAttribute("aria-label") || el.textContent) === label);
  if (!control) throw new Error("Missing action " + label);
  return control;
}
const row = (index = 0) => host.querySelectorAll(".ep-saved li")[index];
const alert = () => host.querySelector("[role=alert]")?.textContent;
const status = () => host.querySelector(".dlg-foot [role=status]")?.textContent;
const heading = () => host.querySelector("h2")!;
const textarea = () => host.querySelector("textarea")!;
const field = () => host.querySelector<HTMLInputElement>("input.field")!;
const cancel = () => host.querySelector("dialog")!.dispatchEvent(new Event("cancel", { cancelable: true }));
function type(element: HTMLInputElement | HTMLTextAreaElement, value: string) {
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
}
function choose(file: File) {
  const picker = host.querySelector<HTMLInputElement>("[type=file]")!;
  Object.defineProperty(picker, "files", { configurable: true, value: [file] });
  picker.dispatchEvent(new Event("change", { bubbles: true }));
}
function imported() {
  const profile = captureProfile("Research")!;
  profile.extensions["analytics.tokens"] = false;
  return profile;
}

beforeEach(async () => { await settingsReady; });
afterEach(async () => {
  dispose?.();
  host.remove();
  vi.restoreAllMocks();
  restoreSettings();
  await setSetting(library, null);
  await setSetting(tokens, null);
  localStorage.removeItem(STORAGE_KEY);
});

it("saves a named copy without overwriting, shares only a saved profile and confirms removal", async () => {
  const close = mount();
  const copy = vi.spyOn(bridge, "copyVerbatim").mockResolvedValue();
  const file = vi.spyOn(manager, "exportProfileFile").mockResolvedValue(false);
  const save = vi.spyOn(manager, "saveProfile");
  expect(heading().textContent).toBe("Extension profiles");
  expect(button("Save current").disabled).toBe(true);
  type(field(), "x".repeat(65));
  expect(button("Save current").disabled).toBe(true);
  type(field(), "Focus\t");
  expect(button("Save current").disabled).toBe(true);
  type(field(), "  Focus  ");
  button("Save current").click();
  await vi.waitFor(() => expect(status()).toBe("Profile saved."));
  const snapshot = captureProfile("Focus")!;
  expect(save).toHaveBeenCalledExactlyOnceWith(snapshot, true);
  expect(manager.savedProfiles()).toEqual([snapshot]);
  expect(row().querySelector("bdi")?.textContent).toBe("Focus");
  type(field(), "Focus");
  expect(button("Save current").disabled).toBe(true);
  expect(host.textContent).toContain("A profile with this name already exists.");
  type(field(), "focus");
  expect(button("Save current").disabled).toBe(false);
  button("Copy JSON").click();
  await vi.waitFor(() => expect(status()).toBe("Copied"));
  expect(copy).toHaveBeenCalledExactlyOnceWith(JSON.stringify(snapshot, null, 2));
  button("Export JSON…").click();
  await vi.waitFor(() => expect(button("Review…").disabled).toBe(false));
  expect(file).toHaveBeenCalledExactlyOnceWith(snapshot);
  expect(alert()).toBeUndefined();
  button("Review…").click();
  expect(host.textContent).toContain("This profile matches your current settings.");
  expect(button("Apply").disabled).toBe(true);
  button("Back").click();
  button("Remove…").click();
  expect(document.activeElement).toBe(heading());
  expect(host.textContent).toContain("Remove “Focus”");
  button("Cancel").click();
  expect(manager.savedProfiles()).toEqual([snapshot]);
  button("Remove…").click();
  button("Remove").click();
  await vi.waitFor(() => expect(status()).toBe("Profile removed."));
  expect(row()).toBeUndefined();
  expect(manager.savedProfiles()).toEqual([]);
  expect(flag(tokens)).toBe(true);
  button("Close").click();
  expect(close).toHaveBeenCalledOnce();
});

it("reviews a duplicate import and saves it under another name without applying it", async () => {
  const prior = captureProfile("Research")!;
  const save = vi.spyOn(manager, "saveProfile");
  await setSetting(library, encodeProfiles([prior])!);
  mount();
  button("Import JSON…").click();
  const draft = imported();
  type(textarea(), JSON.stringify(draft));
  button("Review changes").click();
  expect(document.activeElement).toBe(heading());
  const changes = host.querySelector<HTMLDetailsElement>(".ep-changes")!;
  expect(changes.open).toBe(true);
  expect(changes.querySelector("summary")?.textContent).toBe("Settings changes (1)");
  expect(host.querySelector(".ep-diff dt")?.textContent).toBe("Token usage in Analytics");
  expect(host.querySelector(".ep-diff dd span")?.textContent).toBe("Current Enabled");
  expect(host.querySelector(".ep-diff dd strong")?.textContent).toBe("Profile Disabled");
  expect(button("Save profile").disabled).toBe(true);
  expect(button("Apply").disabled).toBe(false);
  expect(manager.savedProfiles()).toEqual([prior]);
  type(field(), "New setup");
  button("Save profile").click();
  await vi.waitFor(() => expect(status()).toBe("Profile saved."));
  expect(flag(tokens)).toBe(true);
  expect(manager.savedProfiles()).toEqual([prior, { ...draft, name: "New setup" }]);
  expect(save).toHaveBeenCalledExactlyOnceWith({ ...draft, name: "New setup" }, false);
  button("Review…", row(1)).click();
  expect(host.querySelector(".ep-diff dt")?.textContent).toBe("Token usage in Analytics");
  button("Apply").click();
  await vi.waitFor(() => expect(status()).toBe("Profile applied."));
  expect(flag(tokens)).toBe(false);
  expect(manager.savedProfiles()).toHaveLength(2);
});

it("bounds pasted text and file reads, rejects invalid UTF-8 and applies a reviewed file without saving", async () => {
  const close = mount();
  button("Import JSON…").click();
  expect(document.activeElement).toBe(textarea());
  type(textarea(), "Я".repeat(524289));
  expect(alert()).toContain("8 KiB");
  expect(button("Review changes").disabled).toBe(true);
  const input = JSON.stringify(imported());
  for (const bad of ["{}", input.replace('{"schema":1', '{"schema":1,"schema":1'),
    JSON.stringify({ ...imported(), accounts: {} })]) {
    type(textarea(), bad);
    button("Review changes").click();
    expect(alert()).toContain("profile format");
    expect(host.querySelector(".ep-diff")).toBeNull();
  }
  const large = new File([" ".repeat(1048577)], "large.json");
  const read = vi.spyOn(large, "arrayBuffer");
  choose(large);
  await vi.waitFor(() => expect(button("Choose file…").disabled).toBe(false));
  expect(read).not.toHaveBeenCalled();
  expect(alert()).toContain("8 KiB");
  choose(new File([new Uint8Array([0xff])], "bad.json"));
  await vi.waitFor(() => expect(alert()).toContain("8 KiB"));
  expect(textarea().value).toBe("");
  expect(flag(tokens)).toBe(true);
  expect(localStorage.getItem(STORAGE_KEY)).toBeNull();
  choose(new File([input], "profile.json"));
  await vi.waitFor(() => expect(textarea().value).toBe(input));
  expect(host.querySelector(".ep-pick bdi")?.textContent).toBe("profile.json");
  expect(host.querySelector<HTMLDetailsElement>(".ep-json")?.open).toBe(false);
  expect(host.querySelector(".ep-diff")).toBeNull();
  button("Review changes").click();
  expect(flag(tokens)).toBe(true);
  cancel();
  expect(textarea().value).toBe(input);
  const editor = host.querySelector<HTMLDetailsElement>(".ep-json")!;
  expect(editor.open).toBe(false);
  editor.open = true;
  type(textarea(), input + " ");
  expect(host.querySelector(".ep-pick bdi")).toBeNull();
  expect(editor.open).toBe(true);
  expect(close).not.toHaveBeenCalled();
  button("Review changes").click();
  button("Apply").click();
  await vi.waitFor(() => expect(status()).toBe("Profile applied."));
  expect(flag(tokens)).toBe(false);
  expect(manager.savedProfiles()).toEqual([]);
});

it("requires fresh review if settings change and rejects a stale removal of a replaced profile", async () => {
  const draft = imported();
  await setSetting(library, encodeProfiles([draft])!);
  mount();
  button("Review…").click();
  expect(button("Apply").disabled).toBe(false);
  await setSetting("client/launcher/grok", false, { persist: false });
  expect(alert()).toContain("Settings changed.");
  expect(button("Apply").disabled).toBe(true);
  button("Apply").click();
  expect(flag(tokens)).toBe(true);
  button("Back").click();
  button("Remove…").click();
  const replacement = captureProfile(draft.name)!;
  await setSetting(library, encodeProfiles([replacement])!);
  expect(button("Remove").disabled).toBe(true);
  button("Remove").click();
  expect(manager.savedProfiles()).toEqual([replacement]);
});

it("blocks writes to damaged storage and keeps a failed draft for a deliberate retry", async () => {
  await setSetting(library, "invalid", { persist: false });
  mount();
  expect(alert()).toContain("Could not read the saved profiles");
  expect(button("Import JSON…").disabled).toBe(true);
  expect(button("Save current").disabled).toBe(true);
  restoreSettings();
  type(field(), "Personal");
  const save = vi.spyOn(manager, "saveProfile").mockResolvedValueOnce(false);
  button("Save current").click();
  cancel();
  expect(button("Close").disabled).toBe(true);
  await vi.waitFor(() => expect(alert()).toContain("Could not save this change."));
  expect(field().value).toBe("Personal");
  expect(save).toHaveBeenCalledOnce();
  expect(manager.savedProfiles()).toEqual([]);
  expect(localStorage.getItem(STORAGE_KEY)).toBeNull();
  button("Import JSON…").click();
  type(textarea(), JSON.stringify(imported()));
  button("Review changes").click();
  localStorage.setItem(STORAGE_KEY, "damaged");
  button("Apply").click();
  await vi.waitFor(() => expect(alert()).toContain("Could not save this change."));
  expect(host.querySelector(".ep-diff")).toBeTruthy();
  expect(flag(tokens)).toBe(true);
  expect(localStorage.getItem(STORAGE_KEY)).toBe("damaged");
  localStorage.removeItem(STORAGE_KEY);
});

it("respects the device limit and reports copy and export failures without touching saved entries", async () => {
  const list = Array.from({ length: MAX_PROFILES }, (_, i) => captureProfile("Style " + i)!);
  await setSetting(library, encodeProfiles(list)!);
  mount();
  type(field(), "Spare");
  expect(host.querySelectorAll(".ep-saved li")).toHaveLength(12);
  expect(button("Save current").disabled).toBe(true);
  vi.spyOn(bridge, "copyVerbatim").mockRejectedValue(new Error("sensitive detail"));
  button("Copy JSON").click();
  await vi.waitFor(() => expect(alert()).toBe("Could not copy the profile."));
  vi.spyOn(manager, "exportProfileFile").mockRejectedValue(new Error("sensitive detail"));
  button("Export JSON…").click();
  await vi.waitFor(() => expect(alert()).toBe("Could not export the profile."));
  button("Import JSON…").click();
  type(textarea(), JSON.stringify(imported()));
  button("Review changes").click();
  expect(button("Save profile").disabled).toBe(true);
  expect(button("Apply").disabled).toBe(false);
  expect(manager.savedProfiles()).toEqual(list);
});
