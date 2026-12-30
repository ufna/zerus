// @vitest-environment happy-dom
import { createComponent, createRoot, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { readRepositoryCatalog } from "../../../extensions/catalogFile";
import { extensionsPaused, packageAttempt, setExtensionsPaused, sourceAttempt } from "../../../extensions/diagnostics";
import groups from "../../../extensions/examples/activity-groups.json";
import { inspectorEditor } from "../../../extensions/inspectorPackages";
import { managedStatus } from "../../../extensions/managedSource";
import { overviewLayout } from "../../../extensions/overviewLayout";
import {
  activePackages, packages, usePackages, type InstalledPackage, type PackageManifest,
} from "../../../extensions/packages";
import { packageReference } from "../../../extensions/profilePackages";
import { captureProfile } from "../../../extensions/profiles";
import { launcherVisible } from "../../../extensions/providerVisibility";
import { extensionConfigured, extensionEnabled, extensionIds, TASKS_ID } from "../../../extensions/registry";
import { createRetainedReport } from "../../../extensions/retainedActivity";
import { restoreSettings, setSetting, settingsReady } from "../../../store/settings";
import { ExtensionDiagnostics } from "./ExtensionDiagnostics";
import { ExtensionsSection } from "./Extensions";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: ipc.listen }));
const item: InstalledPackage = {
  source: "local", digest: "ab".repeat(32), enabled: true, previous: null, manifest: groups as PackageManifest,
};
const snapshot = { packages: [item], revision: 1 };
const host = document.createElement("section");
const release: (() => void)[] = [];
function mount() {
  document.body.append(host);
  const dispose = render(() => createComponent(ExtensionDiagnostics, {}), host);
  release.push(dispose);
  return dispose;
}
function click(label: string) {
  const button = [...host.querySelectorAll("button")].find(b => b.textContent === label);
  if (!button) throw new Error("Missing button " + label);
  button.click();
}

afterEach(() => {
  release.splice(0).forEach(stop => stop());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.resetAllMocks();
  setExtensionsPaused(false);
  packageAttempt.begin().succeeded();
  sourceAttempt.begin().succeeded();
  restoreSettings();
});

it("temporarily suppresses every optional display slot without overwriting profile choices or grants", async () => {
  await settingsReady;
  await setSetting("extensions/session.goal", false, { persist: false });
  await setSetting("client/launcher/codex", false, { persist: false });
  vi.spyOn(packages, "snapshot").mockReturnValue(snapshot);
  const capture = () => captureProfile("Trial", [packageReference(item)]);
  const original = capture();
  expect(original?.schema).toBe(2);
  const [layout, editor] = createRoot(dispose => {
    release.push(dispose);
    return [overviewLayout(), inspectorEditor()] as const;
  });
  const dispose = mount();
  expect(activePackages()).toEqual([groups]);
  expect(extensionEnabled("overview.machines")).toBe(true);
  expect(extensionEnabled("session.goal")).toBe(false);
  click("Troubleshoot extensions");
  click("Pause in this window");
  expect(extensionsPaused()).toBe(true);
  expect(extensionIds.filter(extensionEnabled)).toEqual([TASKS_ID]);
  expect(extensionConfigured("overview.machines")).toBe(true);
  expect(layout.visible("machines")).toBe(true);
  expect(launcherVisible("codex")).toBe(false);
  expect(launcherVisible("claude")).toBe(true);
  expect(packages.snapshot()).toBe(snapshot);
  expect(activePackages()).toEqual([]);
  expect(editor.items()).toContain("package-groups");
  expect(capture()).toEqual(original);
  dispose();
  mount();
  expect(host.querySelector("[role=status]")?.textContent).toContain("Paused");
  click("Resume extensions");
  expect(extensionEnabled("overview.machines")).toBe(true);
  expect(extensionEnabled("session.goal")).toBe(false);
  expect(activePackages()).toEqual([groups]);
  expect(capture()).toEqual(original);
  expect(ipc.invoke).not.toHaveBeenCalled();
  expect(ipc.listen).not.toHaveBeenCalled();
});

it("resumes only current choices and never starts, pauses or resumes native activity work", async () => {
  await settingsReady;
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  const [current, update] = createSignal(snapshot);
  vi.spyOn(packages, "snapshot").mockImplementation(current);
  const report = createRoot(dispose => {
    release.push(dispose);
    return createRetainedReport(
      () => ({ name: "codex/example", session_id: "s", run_id: "r", conversation_id: "c" }),
      () => groups.id,
    );
  });
  expect(report.available()).toBe(true);
  setExtensionsPaused(true);
  expect(report.available()).toBe(false);
  await report.read();
  await setSetting("extensions/session.plan", false, { persist: false });
  update({ revision: 2, packages: [{ ...item, enabled: false }] });
  setExtensionsPaused(false);
  expect(activePackages()).toEqual([]);
  expect(extensionEnabled("session.plan")).toBe(false);
  expect(report.available()).toBe(false);
  expect(ipc.invoke).not.toHaveBeenCalled();
});

it("labels the pause across manager tabs while preserving switches, filters and provider rows", async () => {
  await settingsReady;
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  ipc.listen.mockResolvedValue(() => {});
  ipc.invoke.mockImplementation(async name => name === "local_provider" ? { available: true, providers: [] } : snapshot);
  document.body.append(host);
  release.push(render(() => createComponent(ExtensionsSection, {}), host));
  const plan = '[data-setting="session.plan"]';
  const installed = '[data-package-id="studio.groups"]';
  const statuses = () => [plan, installed].map(row => host.querySelector(row + " .extension-status")?.textContent);
  const saved = () => ({
    switches: [...host.querySelectorAll('[role="switch"]')].map(button => button.getAttribute("aria-checked")),
    disabled: host.querySelector('[data-filter="disabled"]')?.textContent,
    providerStates: [...host.querySelectorAll('.adapter-row .extension-status')].map(row => row.textContent),
  });
  await vi.waitFor(() => expect(host.querySelector(installed)).toBeTruthy());
  const before = saved();
  expect(before.providerStates.length).toBeGreaterThan(0);
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  click("Customize order");
  click("Plan & agents");
  const order = () => [...host.querySelectorAll(".extension-order li")].map(li => li.textContent);
  const items = order();
  expect(items.length).toBeGreaterThan(0);
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  click("Troubleshoot extensions");
  click("Pause in this window");
  expect(statuses()).toEqual(["Paused for diagnostics", "Paused for diagnostics"]);
  expect(order()).toEqual(items);
  click("Close order editor");
  expect(saved()).toEqual(before);
  host.querySelector<HTMLButtonElement>('[data-filter="catalog"]')!.click();
  click("Troubleshoot extensions");
  click("Resume extensions");
  host.querySelector<HTMLButtonElement>('[data-area="manage"]')!.click();
  expect(statuses()).toEqual(["Enabled", "Enabled"]);
  expect(saved()).toEqual(before);
  expect(ipc.invoke.mock.calls).toEqual([["local_provider", { request: { op: "list" } }], ["extension_packages_list"]]);
  expect(ipc.listen).toHaveBeenCalledOnce();
});

it("explains incompatible and withdrawn packages without making a new reader or connecting", () => {
  vi.spyOn(packages, "snapshot").mockReturnValue({ revision: 2, packages: [
    { ...item, advisories: [{ digest: item.digest, sequence: 4 }] },
    { ...item, manifest: { ...item.manifest, id: "sample.other" }, enabled: false,
      incompatible: { slot: "session.inspector/1", required: 2, supported: 1, wasEnabled: true } },
  ] });
  mount();
  click("Troubleshoot extensions");
  expect(host.textContent).toContain("studio.groups");
  expect(host.textContent).toContain("This version was withdrawn");
  expect(host.textContent).toContain("sample.other");
  expect(host.textContent).toContain("The required API is unavailable");
  expect(ipc.invoke).not.toHaveBeenCalled();
  expect(ipc.listen).not.toHaveBeenCalled();
});

it("retains only fixed rejection categories, ignores superseded failures and does not retry", async () => {
  await settingsReady;
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  ipc.listen.mockResolvedValue(() => {});
  ipc.invoke.mockResolvedValueOnce(snapshot);
  createRoot(dispose => { release.push(dispose); usePackages(); });
  await vi.waitFor(() => expect(packages.snapshot()).toEqual(snapshot));
  mount();
  const previous = sourceAttempt.begin();
  ipc.invoke.mockRejectedValueOnce("expired");
  await expect(readRepositoryCatalog()).rejects.toBe("expired");
  previous.failed("download");
  ipc.invoke.mockResolvedValueOnce({ config: null, saved: null, checked: null, cached: false, issue: null });
  await managedStatus();
  expect(sourceAttempt.issue()).toBe("clock");
  ipc.invoke.mockRejectedValueOnce("publisher");
  await expect(packages.change({ action: "disable", revision: 1, current: item.digest, id: item.manifest.id }))
    .rejects.toBe("publisher");
  click("Troubleshoot extensions");
  expect(host.textContent).toContain("Check the computer clock");
  expect(host.textContent).toContain("signature or publisher history");
  expect(ipc.invoke).toHaveBeenCalledTimes(4);
  sourceAttempt.begin().failed("https://mirror.example.org/private");
  expect(sourceAttempt.issue()).toBe("unknown");
  expect(host.textContent).not.toContain("mirror.example.org");
  sourceAttempt.begin().succeeded();
  packageAttempt.begin().succeeded();
  expect(host.textContent).not.toContain("Last repository check");
  expect(host.textContent).not.toContain("Last package change");
});
