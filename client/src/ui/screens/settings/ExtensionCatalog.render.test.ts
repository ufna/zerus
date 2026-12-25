// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as bridge from "../../../bridge";
import { extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { packages, type InstalledPackage, type PackageChange, type PackageSnapshot } from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { settingsReady } from "../../../store/settings";
import { ExtensionsSection } from "./Extensions";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), unsubscribe: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", async original => ({ ...await original<object>(), listen: ipc.listen }));
const host = document.createElement("div");
let dispose: () => void;
const entry = (id: string) => extensionCatalog.find((e): e is CatalogPackage => e.kind === "package" && e.id === id)!;
function sample(version: string) {
  const manifest = { ...entry("studio.groups").manifest, id: "orbit.sample", version };
  return { manifest, digest: createHash("sha256").update(JSON.stringify(manifest)).digest("hex") };
}
const external = sample("1.0.0");
const catalog = { schema: 1, kind: "zerus-extension-catalog", namespace: "orbit", packages: [external], withdrawn: [] };
const preview = (id: string) => id === external.manifest.id ? external :
  { manifest: entry(id).manifest, digest: entry(id).reference.digest };
const installed = (id: string): InstalledPackage => ({ ...preview(id), enabled: false, previous: null, source: "local" });
const filter = (key: string) => host.querySelector<HTMLButtonElement>('[data-filter="' + key + '"]')!;
const count = (key: string) => Number(filter(key).querySelector("span")!.textContent);
const card = (id: string) => host.querySelector<HTMLElement>('[data-setting="catalog-' + id + '"]')!;
const listing = () => host.querySelector<HTMLElement>('[data-file-package="orbit.sample"]')!;
const dialog = () => document.querySelector<HTMLDialogElement>("dialog[open]")!;
const search = () => host.querySelector<HTMLInputElement>(".extension-tools input")!;
function type(value: string) {
  search().value = value;
  search().dispatchEvent(new Event("input", { bubbles: true }));
}
function click(root: Element, label: string) {
  const button = [...root.querySelectorAll("button")].find(b => b.textContent === label);
  if (!button || button.disabled) throw new Error("Missing action " + label);
  button.click();
}
function paste(text: string) {
  click(host, "Paste catalog JSON…");
  const area = host.querySelector<HTMLTextAreaElement>(".ec-picker textarea")!;
  area.value = text;
  area.dispatchEvent(new Event("input", { bubbles: true }));
  click(host, "Review catalog");
}
function choose(file: File) {
  const input = host.querySelector<HTMLInputElement>(".ec-picker input[type=file]")!;
  Object.defineProperty(input, "files", { configurable: true, value: [file] });
  input.dispatchEvent(new Event("change", { bubbles: true }));
}

async function mount(initial: InstalledPackage[] = []) {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  let snapshot: PackageSnapshot = { packages: initial, revision: 1 };
  const writes: PackageChange[] = [];
  ipc.listen.mockResolvedValue(ipc.unsubscribe);
  ipc.invoke.mockImplementation(async (name, payload) => {
    if (name === "extension_packages_list") return snapshot;
    if (name === "extension_package_preview") return preview(JSON.parse(payload.text).id);
    if (name !== "extension_package_change") throw new Error(name);
    const change: PackageChange = payload.change;
    writes.push(change);
    snapshot = { packages: [{ ...installed(change.id), enabled: change.action === "enable" }], revision: snapshot.revision + 1 };
    return snapshot;
  });
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionsSection, {}), host);
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  return writes;
}

afterEach(() => {
  dispose?.();
  bus.clearNotice("extension-package-change");
  host.remove();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("keeps discovery out of installed counts and browses without any extra reads", async () => {
  await mount();
  expect(count("all")).toBe(28);
  expect(count("packages")).toBe(0);
  expect(count("catalog")).toBe(6);
  type("studio.fleet-review");
  expect(count("all")).toBe(0);
  expect(host.querySelector(".catalog-empty")).toBeNull();
  host.querySelector<HTMLButtonElement>(".ec-discover")!.click();
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(1);
  search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(document.activeElement).toBe(card("studio.fleet-review").querySelector("summary"));
  type("session.progress.render/1");
  expect(count("catalog")).toBe(2);
  expect(card("studio-kit")).toBeTruthy();
  expect(card("studio.inspector").textContent).toContain("Show plan progress");
  expect(card("studio.inspector").textContent).toContain(entry("studio.inspector").reference.digest);
  type("missing-in-catalog");
  click(host, "Clear filters");
  expect(filter("catalog").getAttribute("aria-pressed")).toBe("true");
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(6);
  filter("providers").click();
  filter("catalog").click();
  expect(packages.diagnostics().viewers).toBe(1);
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list"]);
  dispose();
  expect(ipc.unsubscribe).toHaveBeenCalledOnce();
});

it("keeps a full package ID together while still finding its kit and supporting capability searches", async () => {
  const id = "studio.inspector";
  await mount([installed("studio.groups"), installed("studio.activity"), installed(id)]);
  filter("catalog").click();
  type(" STUDIO.INSPECTOR ");
  expect(count("catalog")).toBe(2);
  expect(card(id)).toBeTruthy();
  expect(card("studio-kit")).toBeTruthy();
  type("session.inspector/1");
  expect(count("catalog")).toBe(4);
  type("studio activity");
  expect(count("catalog")).toBeGreaterThan(1);
  type("studio.activity");
  expect(count("catalog")).toBe(1);
  expect(count("packages")).toBe(1);
  click(card("studio.activity"), "Manage");
  expect(host.querySelectorAll(".pkg-installed")).toHaveLength(1);
  expect(host.querySelector(".pkg-installed")?.getAttribute("data-package-id")).toBe("studio.activity");
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list"]);
});

it("recognizes installed IDs outside the catalog without taking over partial searches", async () => {
  const custom = structuredClone(installed("studio.groups"));
  custom.manifest.id = "studio.act";
  await mount([custom, installed("studio.activity")]);
  type("studio.ac");
  expect(count("packages")).toBe(2);
  type(custom.manifest.id);
  expect(count("packages")).toBe(1);
  expect(count("catalog")).toBe(0);
  expect(host.querySelector(".pkg-installed")?.getAttribute("data-package-id")).toBe(custom.manifest.id);
});

it("checks both kit files only on request and returns to the filtered catalog on Back", async () => {
  const writes = await mount();
  filter("catalog").click();
  type("studio kit");
  click(card("studio-kit"), "Review kit…");
  await vi.waitFor(() => expect(dialog()?.querySelector("h2")?.textContent).toBe("Review extension kit"));
  expect(dialog().querySelectorAll(".pp-row")).toHaveLength(2);
  expect(dialog().querySelector("textarea")).toBeNull();
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual([
    "extension_packages_list", "extension_package_preview", "extension_package_preview",
  ]);
  click(dialog(), "Back");
  expect(dialog()).toBeNull();
  expect(search().value).toBe("studio kit");
  expect(writes).toEqual([]);
});

it("installs a verified package disabled, updates live counts and takes Manage to the installed copy", async () => {
  const writes = await mount();
  filter("catalog").click();
  const id = "studio.inspector";
  click(card(id), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Install"));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(card(id).textContent).toContain("Installed, disabled"));
  expect(count("packages")).toBe(1);
  expect(count("all")).toBe(29);
  expect(count("catalog")).toBe(6);
  click(card(id), "Review and enable…");
  expect(writes).toHaveLength(1);
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(card("studio-kit").textContent).toContain("1 of 2 ready"));
  expect(writes.map(w => w.action)).toEqual(["install", "enable"]);
  click(card(id), "Manage");
  await vi.waitFor(() => expect(document.activeElement?.closest(".pkg-installed")?.getAttribute("data-package-id")).toBe(id));
  expect(search().value).toBe(id);
  expect(filter("packages").getAttribute("aria-pressed")).toBe("true");
  expect(ipc.listen).toHaveBeenCalledOnce();
});

it("routes personal files through the existing importers and prevents a late kit from covering them", async () => {
  const writes = await mount();
  filter("catalog").click();
  let resolve!: (p: ReturnType<typeof preview>) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  click(card("studio-kit"), "Review kit…");
  click(host, "Import profile or kit…");
  expect(dialog().querySelector("textarea")).toBe(document.activeElement);
  resolve(preview("studio.groups"));
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledTimes(3));
  expect(document.querySelectorAll("dialog[open]")).toHaveLength(1);
  click(dialog(), "Back");
  expect(dialog()).toBeNull();
  click(host, "Import package…");
  click(dialog(), "Load example");
  click(dialog(), "Review package");
  await vi.waitFor(() => expect(dialog().textContent).toContain("Install"));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(search().value).toBe("studio.fleet-review"));
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("Disabled");
  expect(writes.map(w => w.action)).toEqual(["install"]);
});

it("reviews a pasted catalog once, searches locally and confirms an exact disabled install before enabling", async () => {
  const writes = await mount();
  filter("catalog").click();
  const raw = JSON.stringify(catalog, null, 2);
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(raw);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-file")!.textContent).toContain("Publisher unverified");
  expect(listing().querySelector("h4")!.textContent).toBe("orbit.sample");
  expect(listing().textContent).toContain(external.digest);
  expect(count("catalog")).toBe(7);
  expect(count("packages")).toBe(0);
  expect(count("all")).toBe(28);
  type("orbit AgentMessage");
  expect(count("catalog")).toBe(1);
  expect(listing()).toBeTruthy();
  type("studio.groups");
  expect(listing()).toBeNull();
  type(" ORBIT.SAMPLE ");
  expect(count("catalog")).toBe(1);
  expect(listing()).toBeTruthy();
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_catalog_preview", { text: raw }],
  ]);
  const { manifest, digest } = external;
  const text = JSON.stringify(manifest);
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("SHA-256 " + digest));
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_preview", { text });
  expect(dialog().textContent).toContain("activity.groups.render/1");
  expect(dialog().textContent).toContain("Starts disabled.");
  expect(dialog().querySelector("textarea")).toBeNull();
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(listing().textContent).toContain("Installed, disabled"));
  expect(writes).toEqual([{ action: "install", id: manifest.id, text, digest, revision: 1 }]);
  expect(count("packages")).toBe(1);
  click(listing(), "Review and enable…");
  expect(writes).toHaveLength(1);
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(listing().querySelector("[data-status=ready]")).toBeTruthy());
  expect(writes[1]).toEqual({ action: "enable", id: manifest.id, current: digest, revision: 2 });
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual([
    "extension_packages_list", "extension_catalog_preview", "extension_package_preview",
    "extension_package_change", "extension_package_change",
  ]);
  expect(ipc.listen).toHaveBeenCalledOnce();
});

it("shows exact withdrawn current and rollback versions without taking action, including a withdrawal-only file", async () => {
  const current = sample("0.3.0"), previous = sample("0.2.0"), absent = sample("0.1.0");
  const writes = await mount([{ ...current, previous, enabled: true, source: "local" }]);
  filter("catalog").click();
  const withdrawn = [current, previous, absent].map(({ manifest, digest }) =>
    ({ id: manifest.id, version: manifest.version, digest }));
  const file = { ...catalog, packages: [], withdrawn };
  ipc.invoke.mockResolvedValueOnce(file);
  choose(new File([JSON.stringify(file)], "withdrawals.json"));
  const matches = () => [...host.querySelectorAll<HTMLElement>(".ec-withdrawals [data-match]")];
  await vi.waitFor(() => expect(matches().map(el => el.dataset.match)).toEqual(["current", "previous", "absent"]));
  expect(count("catalog")).toBe(6);
  expect(matches().map(row => row.querySelector("[role=status]")!.textContent))
    .toEqual(["Installed version", "Rollback copy", "No exact local match"]);
  for (const [i, row] of matches().entries()) expect(row.textContent).toContain(withdrawn[i].digest);
  expect(matches()[2].querySelector("button")).toBeNull();
  click(matches()[1], "Manage");
  expect(search().value).toBe(current.manifest.id);
  expect(host.querySelector(".pkg-installed")?.getAttribute("data-package-id")).toBe(current.manifest.id);
  const warnings = () => [...host.querySelectorAll(".pkg-installed .ec-warning")].map(el => el.textContent);
  expect(warnings()).toEqual([
    "The open catalog marks version 0.3.0 as withdrawn.",
    "The open catalog marks rollback copy 0.2.0 as withdrawn.",
  ]);
  click(host, "Roll back…");
  expect(dialog().textContent).toContain("The open catalog marks version 0.2.0 as withdrawn.");
  click(dialog(), "Cancel");
  expect(packages.snapshot()?.packages[0].enabled).toBe(true);
  filter("catalog").click();
  expect(matches()).toHaveLength(3);
  type("");
  click(host, "Close catalog");
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(matches()).toHaveLength(0);
  filter("packages").click();
  expect(warnings()).toEqual([]);
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list", "extension_catalog_preview"]);
  expect(writes).toEqual([]);
});

it("blocks a changed package digest and discards a late package review when closing and reopening a catalog", async () => {
  const writes = await mount();
  filter("catalog").click();
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(JSON.stringify(catalog));
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  ipc.invoke.mockResolvedValueOnce({ ...external, digest: "a".repeat(64) });
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(listing().querySelector("[role=alert]")?.textContent).toContain("Could not verify"));
  expect(dialog()).toBeNull();
  let resolve!: (p: typeof external) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  click(listing(), "Review installation…");
  expect(listing().querySelector("[aria-busy=true]")).toBeTruthy();
  click(host, "Close catalog");
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(count("catalog")).toBe(6);
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(JSON.stringify(catalog));
  resolve(external);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(dialog()).toBeNull();
  expect(listing().querySelector("[role=alert]")).toBeNull();
  expect(writes).toEqual([]);
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual([
    "extension_packages_list", "extension_catalog_preview", "extension_package_preview",
    "extension_package_preview", "extension_catalog_preview",
  ]);
});

it("rejects malformed UTF-8 before IPC and never opens a superseded catalog over a newer review", async () => {
  const writes = await mount();
  filter("catalog").click();
  choose(new File([new Uint8Array([0xc3, 0x28])], "invalid.json"));
  await vi.waitFor(() => expect(host.querySelector(".ec-picker [role=alert]")?.textContent).toContain("UTF-8"));
  expect(ipc.invoke).toHaveBeenCalledOnce();
  let resolve!: (file: typeof catalog) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  paste(JSON.stringify(catalog));
  expect(host.querySelector(".ec-picker [role=status]")).toBeTruthy();
  click(host, "Import package…");
  resolve(catalog);
  await vi.waitFor(() => expect(host.querySelector(".ec-picker [role=status]")).toBeNull());
  expect(dialog()?.querySelector("textarea")).toBeTruthy();
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(ipc.invoke).toHaveBeenCalledTimes(2);
  expect(writes).toEqual([]);
});
