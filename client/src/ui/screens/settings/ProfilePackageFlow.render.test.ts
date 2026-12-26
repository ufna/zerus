// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import groups from "../../../extensions/examples/activity-groups.json";
import studio from "../../../extensions/examples/profiles/studio.json";
import kit from "../../../extensions/examples/profiles/studio-kit.json";
import * as kits from "../../../extensions/extensionKits";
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
  expect(host.querySelector(".ep-include label")?.textContent).toContain("Activity groups");
  expect(host.querySelector(".ep-include label")?.textContent).toContain(pin.id);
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
  expect(row().querySelector(".pp-head strong")?.textContent).toBe(pin.id);
  button("Save profile").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([studio]));
  button("Review…").click();
  expect(host.querySelectorAll(".pp-row[data-status=missing]")).toHaveLength(2);
  expect(packages.change).not.toHaveBeenCalled();
  expect(packages.preview).not.toHaveBeenCalled();
});

const inspector: InstalledPackage = {
  ...installed, manifest: kit.packages[1] as PackageManifest, digest: studio.packages[1].digest,
};

it("checks a whole kit before offering any installs and never persists package files in the profile", async () => {
  const before = captureProfile("Before");
  const input = " ".repeat(16384) + JSON.stringify(kit);
  button("Import JSON…").click();
  const picker = host.querySelector<HTMLInputElement>("[type=file]")!;
  Object.defineProperty(picker, "files", { configurable: true, value: [new File([input], "kit.json")] });
  picker.dispatchEvent(new Event("change", { bubbles: true }));
  await vi.waitFor(() => expect(host.querySelector("textarea")?.value).toBe(input));
  // The first file passes. The second returns an unexpected fingerprint.
  button("Review changes").click();
  await vi.waitFor(() => expect(host.querySelector("[role=alert]")?.textContent).toContain(inspector.manifest.id));
  expect(packages.preview).toHaveBeenCalledTimes(2);
  expect(row()).toBeNull();
  expect(savedProfiles()).toEqual([]);
  expect(packages.change).not.toHaveBeenCalled();

  vi.mocked(packages.preview).mockResolvedValueOnce(preview).mockResolvedValueOnce(inspector);
  button("Review changes").click();
  await vi.waitFor(() => expect(host.querySelector("h2")?.textContent).toBe("Review extension kit"));
  expect(row().querySelector(".pp-head strong")?.textContent).toBe("Activity groups");
  expect(row().querySelector(".pp-id")?.textContent).toBe(pin.id);
  const changes = host.querySelector<HTMLDetailsElement>(".ep-changes")!;
  expect(changes.open).toBe(true);
  changes.open = false;
  expect(row().closest(".ep-changes")).toBeNull();
  expect(host.querySelectorAll(".pp-row")).toHaveLength(2);
  expect(host.textContent).not.toContain("Check package file…");
  expect(packages.change).not.toHaveBeenCalled();
  button("Review installation…", row()).click();
  expect(dialog().querySelector("textarea")).toBeNull();
  expect(packages.change).not.toHaveBeenCalled();
  button("Install", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(packages.change).toHaveBeenCalledExactlyOnceWith({
    action: "install", id: pin.id, text: JSON.stringify(kit.packages[0]), digest: pin.digest, revision: 1,
  });
  expect(row().dataset.status).toBe("disabled");
  expect(host.querySelectorAll(".pp-row[data-status=missing]")).toHaveLength(1);
  button("Save profile").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([studio]));
  button("Review…").click();
  expect(host.querySelector("h2")?.textContent).toBe("Review profile");
  expect(host.textContent).toContain("Check package file…");
  expect(captureProfile("Before")).toEqual(before);
  expect(packages.change).toHaveBeenCalledTimes(1);
});

it("checks the live selection for export, including disabled exact copies, and handles cancellation", async () => {
  const output = vi.spyOn(kits, "exportKitFile").mockResolvedValueOnce(false).mockResolvedValue(true);
  review();
  button("Save profile").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([studio]));
  button("Export kit…").click();
  const save = () => button("Save kit file…");
  expect(save().disabled).toBe(true);
  expect(host.textContent).toContain("0 of 2 matched");
  publish({ revision: 2, packages: [inspector, installed] });
  expect(host.textContent).toContain("2 of 2 matched");
  expect(row().querySelector(".pp-head strong")?.textContent).toBe("Activity groups");
  expect(save().disabled).toBe(false);
  publish({ revision: 3, packages: [inspector, { ...installed, digest: "0".repeat(64) }] });
  expect(row().querySelector(".pp-head strong")?.textContent).toBe(pin.id);
  expect(save().disabled).toBe(true);
  expect(output).not.toHaveBeenCalled();
  publish({ revision: 4, packages: [inspector, installed] });
  save().click();
  await vi.waitFor(() => expect(save().disabled).toBe(false));
  expect(output).toHaveBeenCalledExactlyOnceWith(studio);
  expect(host.textContent).not.toContain("Kit exported.");
  save().click();
  await vi.waitFor(() => expect(host.textContent).toContain("Kit exported."));
  expect(packages.change).not.toHaveBeenCalled();
});

it("blocks a stale kit export when the saved profile disappears", async () => {
  publish({ revision: 2, packages: [inspector, installed] });
  review();
  button("Save profile").click();
  await vi.waitFor(() => expect(savedProfiles()).toEqual([studio]));
  button("Export kit…").click();
  expect(button("Save kit file…").disabled).toBe(false);
  await setSetting("client/extensionProfilesWithPackages", null);
  expect(button("Save kit file…").disabled).toBe(true);
  expect(host.querySelector("[role=alert]")?.textContent).toContain("Settings changed.");
});
