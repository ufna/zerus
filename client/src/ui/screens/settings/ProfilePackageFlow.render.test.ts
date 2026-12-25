// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import groups from "../../../extensions/examples/activity-groups.json";
import studio from "../../../extensions/examples/profiles/studio.json";
import { packages, type InstalledPackage, type PackageManifest, type PackageSnapshot } from "../../../extensions/packages";
import { savedProfiles, reviewProfile } from "../../../extensions/profileManager";
import { captureProfile, type ExtensionProfile } from "../../../extensions/profiles";
import { restoreSettings, setSetting, settingsReady } from "../../../store/settings";
import { ExtensionProfiles } from "./ExtensionProfiles";

const host = document.createElement("div");
const [pin] = studio.packages;
const preview = { manifest: groups as PackageManifest, digest: pin.digest };
const installed: InstalledPackage = { ...preview, enabled: false, previous: null, source: "local" };
const [snapshot, publish] = createSignal<PackageSnapshot>({ revision: 1, packages: [] });
const dialog = () => document.querySelector<HTMLDialogElement>(".pkg-dialog")!;
const row = () => host.querySelector<HTMLElement>(".pp-row")!;
let dispose: () => void;
let original: ExtensionProfile;

function button(label: string, root: Element = host) {
  const control = [...root.querySelectorAll("button")].find(el => (el.getAttribute("aria-label") || el.textContent) === label);
  if (!control) throw new Error("Missing action " + label);
  return control;
}
function type(field: HTMLInputElement | HTMLTextAreaElement, value: string) {
  field.value = value;
  field.dispatchEvent(new Event("input", { bubbles: true }));
}
function review() {
  button("Import JSON…").click();
  type(host.querySelector("textarea")!, JSON.stringify(studio));
  button("Review changes").click();
}

beforeEach(async () => {
  await settingsReady;
  original = captureProfile("Original")!;
  publish({ revision: 1, packages: [] });
  vi.spyOn(packages, "snapshot").mockImplementation(snapshot);
  vi.spyOn(packages, "preview").mockResolvedValue(preview);
  vi.spyOn(packages, "change").mockImplementation(async change => {
    const revision = change.revision + 1;
    publish({ revision, packages: [{ ...installed, enabled: change.action === "enable" }] });
    return revision;
  });
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionProfiles, { close: vi.fn() }), host);
});
afterEach(async () => {
  dispose();
  host.remove();
  vi.restoreAllMocks();
  restoreSettings();
  const reset = reviewProfile(original);
  if (reset?.changes.length) expect(await reset.apply()).toBe(true);
  await setSetting("client/extensionProfilesWithPackages", null);
});

it("checks a local file, installs disabled, enables separately and applies only reviewed settings", async () => {
  const before = captureProfile("Before");
  review();
  expect(row().dataset.status).toBe("missing");
  expect(packages.preview).not.toHaveBeenCalled();
  button("Check package file…", row()).click();
  expect(dialog().textContent).not.toContain("Load example");
  vi.mocked(packages.preview).mockResolvedValueOnce({ ...preview, digest: "0".repeat(64) });
  const input = JSON.stringify(groups);
  type(dialog().querySelector("textarea")!, input);
  button("Review package", dialog()).click();
  await vi.waitFor(() => expect(dialog().textContent).toContain("does not match the profile"));
  expect(dialog().querySelector("textarea")).toBeTruthy();
  expect(packages.change).not.toHaveBeenCalled();
  button("Review package", dialog()).click();
  await vi.waitFor(() => expect(button("Install", dialog()).disabled).toBe(false));
  expect(dialog().textContent).not.toContain("Edit groups…");
  expect(packages.change).not.toHaveBeenCalled();
  button("Install", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(packages.change).toHaveBeenCalledExactlyOnceWith({
    action: "install", id: pin.id, digest: pin.digest, text: input, revision: 1,
  });
  expect(row().dataset.status).toBe("disabled");
  button("Review and enable…", row()).click();
  expect(packages.change).toHaveBeenCalledTimes(1);
  button("Enable", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(packages.change).toHaveBeenLastCalledWith({ action: "enable", id: pin.id, current: pin.digest, revision: 2 });
  expect(row().dataset.status).toBe("ready");
  expect(host.querySelectorAll(".pp-row[data-status=missing]")).toHaveLength(1);
  expect(captureProfile("Before")).toEqual(before);
  button("Apply settings only").click();
  await vi.waitFor(() => expect(captureProfile("Studio")?.launchers.grok).toBe(false));
  expect(packages.change).toHaveBeenCalledTimes(2);
  expect(savedProfiles()).toEqual([]);
});

it("offers only an exact rollback and invalidates an open review on a concurrent change", async () => {
  const newer = { ...installed, digest: "b".repeat(64), manifest: { ...installed.manifest, version: "0.2.0" } };
  publish({ revision: 2, packages: [newer] });
  review();
  expect(row().dataset.status).toBe("newer");
  expect(row().querySelector("button")).toBeNull();
  publish({ revision: 3, packages: [{ ...newer, previous: preview }] });
  button("Review rollback…", row()).click();
  expect(button("Roll back", dialog()).disabled).toBe(false);
  publish({ revision: 4, packages: [newer] });
  expect(button("Roll back", dialog()).disabled).toBe(true);
  dialog().dispatchEvent(new Event("cancel", { cancelable: true }));
  expect(dialog()).toBeNull();
  expect(row().dataset.status).toBe("newer");
  expect(packages.change).not.toHaveBeenCalled();
});

it("offers enabled packages by opt-in and blocks stale selections until reviewed", async () => {
  const enabled = { ...installed, enabled: true };
  publish({ revision: 2, packages: [installed] });
  expect(host.querySelector(".ep-include input")).toBeNull();
  publish({ revision: 3, packages: [enabled] });
  const choice = () => host.querySelector<HTMLInputElement>(".ep-include input")!;
  type(host.querySelector<HTMLInputElement>(".ep-save input")!, "Test");
  expect(choice().checked).toBe(false);
  choice().click();
  publish({ revision: 4, packages: [installed] });
  expect(button("Save current").disabled).toBe(true);
  button("Clear selection").click();
  publish({ revision: 5, packages: [enabled] });
  expect(choice().checked).toBe(false);
  choice().click();
  expect(button("Save current").disabled).toBe(false);
  button("Save current").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([captureProfile("Test", [pin])]));
  expect(packages.change).not.toHaveBeenCalled();
});

it("can keep a profile while every dependency is missing", async () => {
  review();
  button("Save profile").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([studio]));
  button("Review…").click();
  expect(host.querySelectorAll(".pp-row[data-status=missing]")).toHaveLength(2);
  expect(packages.change).not.toHaveBeenCalled();
  expect(packages.preview).not.toHaveBeenCalled();
});
