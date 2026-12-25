// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import groups from "../../../extensions/examples/activity-groups.json";
import studio from "../../../extensions/examples/profiles/studio.json";
import {
  packages, type InstalledPackage, type PackageManifest, type PackagePreview, type PackageSnapshot,
} from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { ProfilePackageAction } from "./ExtensionPackages";

const [reference] = studio.packages;
const preview: PackagePreview = { manifest: groups as PackageManifest, digest: reference.digest };
const bundle = { item: preview, text: "\n" + JSON.stringify(groups, null, 2) + "\n" };
const disabled: InstalledPackage = { ...preview, source: "local", enabled: false, previous: null };
const older = { ...disabled, enabled: true, digest: "b".repeat(64), manifest: { ...preview.manifest, version: "0.0.9" } };
const newer = { ...older, manifest: { ...preview.manifest, version: "0.2.0" } };
const host = document.createElement("div");
let dispose: () => void;

function mount(initial: InstalledPackage[] = []) {
  const [snapshot, publish] = createSignal<PackageSnapshot>({ revision: 1, packages: initial });
  const [source, setSource] = createSignal(bundle);
  vi.spyOn(packages, "snapshot").mockImplementation(snapshot);
  vi.spyOn(packages, "preview");
  const change = vi.spyOn(packages, "change").mockImplementation(async input => {
    const revision = input.revision + 1;
    publish({ revision, packages: [{ ...disabled, enabled: input.action === "enable" }] });
    return revision;
  });
  document.body.append(host);
  dispose = render(() => createComponent(ProfilePackageAction, { reference, get bundled() { return source(); } }), host);
  return { change, publish, setSource };
}
const dialog = () => document.querySelector<HTMLDialogElement>(".pkg-dialog")!;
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

it("reviews exactly the verified kit item, installs disabled on confirmation and enables only on a second review", async () => {
  const { change } = mount();
  expect(dialog()).toBeNull();
  button("Review installation…").click();
  expect(document.activeElement).toBe(dialog().querySelector("h2"));
  expect(dialog().querySelector(".pkg-required bdi")?.textContent).toBe(reference.id);
  expect(dialog().querySelector(".pkg-details .chip")?.textContent).toBe(reference.version);
  expect(dialog().textContent).toContain("SHA-256 " + reference.digest);
  expect(dialog().textContent).toContain("activity.groups.render/1");
  expect(dialog().textContent).toContain("Starts disabled.");
  expect(dialog().querySelector("textarea, input")).toBeNull();
  expect([...dialog().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Cancel", "Install"]);
  button("Cancel", dialog()).click();
  expect(dialog()).toBeNull();
  expect(change).not.toHaveBeenCalled();
  button("Review installation…").click();
  button("Install", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenCalledExactlyOnceWith({
    action: "install", id: reference.id, text: bundle.text, digest: reference.digest, revision: 1,
  });
  button("Review and enable…").click();
  expect(change).toHaveBeenCalledOnce();
  button("Enable", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenLastCalledWith({ action: "enable", id: reference.id, current: reference.digest, revision: 2 });
  expect(host.querySelector("button")).toBeNull();
  expect(packages.preview).not.toHaveBeenCalled();
});

it("pins the installed digest and proposed bytes, invalidates a stale update and starts the next revision disabled", async () => {
  const { change, publish } = mount([older]);
  button("Review update…").click();
  expect(dialog().textContent).toContain("Replacing installed version 0.0.9");
  expect([...dialog().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Cancel", "Update"]);
  const replaced = { ...older, digest: "c".repeat(64) };
  publish({ revision: 2, packages: [replaced] });
  expect(dialog().querySelector("[role=alert]")?.textContent).toContain("installed packages changed");
  expect(button("Update", dialog()).disabled).toBe(true);
  button("Update", dialog()).click();
  expect(change).not.toHaveBeenCalled();
  button("Cancel", dialog()).click();
  button("Review update…").click();
  button("Update", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenCalledExactlyOnceWith({
    action: "update", current: replaced.digest, id: reference.id,
    text: bundle.text, digest: reference.digest, revision: 2,
  });
  expect(button("Review and enable…")).toBeTruthy();
  expect(packages.preview).not.toHaveBeenCalled();
});

it("blocks a mismatched bundle instead of falling back to editable JSON or any other package action", () => {
  const { setSource, publish, change } = mount();
  const wrong = [
    { ...preview, digest: "0".repeat(64) },
    { ...preview, manifest: { ...preview.manifest, id: "another.id" } },
    { ...preview, manifest: { ...preview.manifest, version: "0.0.9" } },
    { ...preview, manifest: { ...preview.manifest, permissions: ["activity.breakdown.render/1"] } },
  ];
  for (const item of wrong) {
    setSource({ ...bundle, item });
    expect(host.querySelector("button")).toBeNull();
  }
  publish({ revision: 2, packages: [disabled] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 3, packages: [{ ...newer, previous: preview }] });
  expect(host.querySelector("button")).toBeNull();
  expect(dialog()).toBeNull();
  expect(packages.preview).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});

it("never substitutes new source text in an open confirmation", () => {
  const { setSource, change } = mount();
  button("Review installation…").click();
  setSource({ ...bundle, text: JSON.stringify(groups) });
  expect(button("Install", dialog()).disabled).toBe(true);
  button("Install", dialog()).click();
  expect(change).not.toHaveBeenCalled();
  setSource({ ...bundle, item: { ...preview, digest: "0".repeat(64) } });
  expect(button("Install", dialog()).disabled).toBe(true);
  expect(host.querySelector("button")).toBeNull();
});

it("never replaces a conflicting version and permits a newer package only through an exact rollback", async () => {
  const other = { ...disabled, digest: "0".repeat(64) };
  const { change, publish } = mount([other]);
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 2, packages: [{ ...disabled, manifest: { ...preview.manifest, permissions: ["sessions.view.render/1"] } }] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 3, packages: [newer] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 4, packages: [{ ...newer, previous: other }] });
  expect(host.querySelector("button")).toBeNull();
  publish({ revision: 5, packages: [{ ...newer, previous: preview }] });
  button("Review rollback…").click();
  expect(change).not.toHaveBeenCalled();
  button("Roll back", dialog()).click();
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(change).toHaveBeenCalledExactlyOnceWith({
    action: "rollback", current: newer.digest, id: reference.id, revision: 5,
  });
  expect(button("Review and enable…")).toBeTruthy();
});

it("keeps a native validation failure in the locked review and never retries automatically", async () => {
  const { change } = mount();
  change.mockRejectedValueOnce("invalid");
  button("Review installation…").click();
  button("Install", dialog()).click();
  await vi.waitFor(() => expect(dialog().querySelector("[role=alert]")?.textContent).toContain("Check the JSON"));
  expect(dialog().querySelector("textarea, input")).toBeNull();
  expect(change).toHaveBeenCalledOnce();
  expect(packages.preview).not.toHaveBeenCalled();
  expect(button("Review installation…")).toBeTruthy();
});
