// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as catalog from "../../../extensions/extensionCatalog";
import { packages, type InstalledPackage, type PackagePreview, type PackageSnapshot } from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { CatalogPackageAction } from "./ExtensionPackages";

const entry = catalog.extensionCatalog.find((item): item is catalog.CatalogPackage =>
  item.kind === "package" && item.id === "studio.groups")!;
const preview = { manifest: entry.manifest, digest: entry.reference.digest };
const text = JSON.stringify(entry.manifest);
const disabled: InstalledPackage = { ...preview, source: "local", enabled: false, previous: null };
const older = { ...disabled, enabled: true, digest: "b".repeat(64), manifest: { ...preview.manifest, version: "0.0.9" } };
const host = document.createElement("div");
let dispose: (() => void) | undefined;

function mount(initial: InstalledPackage[] = [], claimReview?: () => () => boolean) {
  const [snapshot, publish] = createSignal<PackageSnapshot | undefined>({ revision: 1, packages: initial });
  const [source, setSource] = createSignal(entry);
  vi.spyOn(packages, "snapshot").mockImplementation(snapshot);
  const verify = vi.spyOn(catalog, "verifyCatalogPackage");
  const read = vi.spyOn(packages, "preview").mockResolvedValue(preview);
  const change = vi.spyOn(packages, "change").mockImplementation(async input => {
    const revision = input.revision + 1;
    publish({ revision, packages: [{ ...disabled, enabled: input.action === "enable" }] });
    return revision;
  });
  const before = packages.diagnostics();
  document.body.append(host);
  dispose = render(() => createComponent(CatalogPackageAction, { get entry() { return source(); }, claimReview }), host);
  function pending() {
    let resolve!: (p: PackagePreview) => void, reject!: (e: unknown) => void;
    read.mockReturnValueOnce(new Promise((ok, failed) => { resolve = ok; reject = failed; }));
    return { resolve, reject };
  }
  return { before, publish, setSource, verify, read, change, pending };
}

const dialog = () => document.querySelector<HTMLDialogElement>(".pkg-dialog")!;
const error = () => host.querySelector("[role=alert]")?.textContent;
function button(label: string, root: Element = host) {
  const control = [...root.querySelectorAll("button")].find(el => el.textContent === label);
  if (!control) throw new Error("Missing action " + label);
  return control;
}

afterEach(() => {
  dispose?.();
  host.remove();
  bus.clearNotice("extension-package-change");
  vi.restoreAllMocks();
});

it("verifies on demand, confirms the exact bytes without editing and requires a separate Enable", async () => {
  const claim = vi.fn(() => () => true);
  const { before, read, verify, change, pending } = mount([], claim);
  expect(packages.diagnostics()).toEqual(before);
  expect(verify).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
  expect(claim).not.toHaveBeenCalled();
  const waiting = pending();
  button("Review installation…").click();
  expect(button("Checking…").disabled).toBe(true);
  button("Checking…").click();
  expect(claim).toHaveBeenCalledOnce();
  expect(verify).toHaveBeenCalledExactlyOnceWith(entry);
  expect(read).toHaveBeenCalledExactlyOnceWith(text);
  expect(dialog()).toBeNull();
  waiting.resolve(preview);
  await vi.waitFor(() => expect(dialog()).toBeTruthy());
  expect(document.activeElement).toBe(dialog().querySelector("h2"));
  expect(dialog().textContent).not.toContain("profile");
  expect(dialog().textContent).toContain(entry.id);
  expect(dialog().textContent).toContain("SHA-256 " + preview.digest);
  expect(dialog().textContent).toContain("activity.groups.render/1");
  expect(dialog().textContent).toContain("Starts disabled.");
  expect(dialog().querySelector("textarea, input")).toBeNull();
  expect([...dialog().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Cancel", "Install"]);
  expect(change).not.toHaveBeenCalled();
  button("Install", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenCalledExactlyOnceWith({
    action: "install", id: entry.id, digest: preview.digest, text, revision: 1,
  });
  button("Review and enable…").click();
  expect(claim).toHaveBeenCalledTimes(2);
  expect(dialog().textContent).not.toContain("profile");
  expect(dialog().textContent).toContain("This enables the installed package on this device.");
  expect(change).toHaveBeenCalledOnce();
  button("Enable", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenLastCalledWith({ action: "enable", id: entry.id, current: preview.digest, revision: 2 });
  expect(host.querySelector("button")).toBeNull();
  expect(read).toHaveBeenCalledOnce();
  expect(packages.diagnostics()).toEqual(before);
});

it("pins the existing digest for updates, refuses changed revisions before and after review, and permits a fresh retry", async () => {
  const { publish, change, pending } = mount([older]);
  const waiting = pending();
  button("Review update…").click();
  const replaced = { ...older, digest: "c".repeat(64) };
  publish({ revision: 2, packages: [replaced] });
  waiting.resolve(preview);
  await vi.waitFor(() => expect(error()).toContain("installed packages changed"));
  expect(dialog()).toBeNull();
  button("Review update…").click();
  await vi.waitFor(() => expect(dialog()).toBeTruthy());
  expect(error()).toBeUndefined();
  expect(dialog().textContent).toContain("Replacing installed version 0.0.9");
  expect([...dialog().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Cancel", "Update"]);
  publish({ revision: 3, packages: [replaced] });
  expect(button("Update", dialog()).disabled).toBe(true);
  button("Update", dialog()).click();
  expect(change).not.toHaveBeenCalled();
  button("Cancel", dialog()).click();
  button("Review update…").click();
  await vi.waitFor(() => expect(dialog()).toBeTruthy());
  button("Update", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenCalledExactlyOnceWith({
    action: "update", current: replaced.digest, id: entry.id, text, digest: preview.digest, revision: 3,
  });
  expect(button("Review and enable…")).toBeTruthy();
});

it("checks the verified item's identity, permissions and fingerprint again and never exposes a raw error", async () => {
  const { change, verify } = mount();
  const mismatches = [
    { ...preview, digest: "0".repeat(64) },
    { ...preview, manifest: { ...preview.manifest, id: "another.id" } },
    { ...preview, manifest: { ...preview.manifest, version: "0.0.9" } },
    { ...preview, manifest: { ...preview.manifest, permissions: ["activity.breakdown.render/1"] } },
  ];
  for (const item of mismatches) {
    verify.mockResolvedValueOnce({ text, item });
    button("Review installation…").click();
    await vi.waitFor(() => expect(error()).toBe("Could not verify the catalog package. Try again."));
    expect(dialog()).toBeNull();
  }
  verify.mockRejectedValueOnce(new Error("internal native detail"));
  button("Review installation…").click();
  await vi.waitFor(() => expect(error()).toBe("Could not verify the catalog package. Try again."));
  button("Review installation…").click();
  await vi.waitFor(() => expect(dialog()).toBeTruthy());
  expect(error()).toBeUndefined();
  button("Cancel", dialog()).click();
  expect(change).not.toHaveBeenCalled();
});

it("offers no replacement, rollback or activation for conflicting, newer, ready or unavailable packages", () => {
  const { publish, read, change } = mount([{ ...disabled, digest: "0".repeat(64) }]);
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 2, packages: [{ ...disabled, manifest: { ...preview.manifest, permissions: ["sessions.view.render/1"] } }] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 3, packages: [{ ...older, manifest: { ...older.manifest, version: "1.0.0" }, previous: preview }] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 4, packages: [{ ...disabled, enabled: true }] });
  expect(host.querySelector("button")).toBeNull();
  publish(undefined);
  expect(host.querySelector("button")).toBeNull();
  expect(read).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});

it("discards verification results and errors when another catalog selection owns the review", async () => {
  let ticket = 0;
  const { pending, change } = mount([], () => {
    const claimed = ++ticket;
    return () => ticket === claimed;
  });
  for (const fail of [false, true]) {
    const waiting = pending();
    button("Review installation…").click();
    ticket++;
    if (fail) waiting.reject("late failure");
    else waiting.resolve(preview);
    await vi.waitFor(() => expect(button("Review installation…").disabled).toBe(false));
    expect(dialog()).toBeNull();
    expect(error()).toBeUndefined();
  }
  expect(change).not.toHaveBeenCalled();
});

it("drops a pending review if the source changes or the catalog closes", async () => {
  const { pending, setSource, change } = mount();
  const waiting = pending();
  button("Review installation…").click();
  setSource({ ...entry });
  waiting.resolve(preview);
  await vi.waitFor(() => expect(button("Review installation…").disabled).toBe(false));
  expect(dialog()).toBeNull();
  setSource(entry);
  const late = pending();
  button("Review installation…").click();
  dispose!();
  dispose = undefined;
  late.resolve(preview);
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(dialog()).toBeNull();
  expect(change).not.toHaveBeenCalled();
});

it("rechecks the active review before enabling, even if a different catalog item took focus", () => {
  let current = true;
  const { read, change } = mount([disabled], () => () => current);
  button("Review and enable…").click();
  current = false;
  button("Enable", dialog()).click();
  expect(read).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});
