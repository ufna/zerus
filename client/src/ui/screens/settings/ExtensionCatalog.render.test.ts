// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import exampleText from "../../../extensions/examples/catalogs/kiln.json?raw";
import * as bridge from "../../../bridge";
import * as i18n from "../../../i18n";
import ru from "../../../i18n.ru.json";
import { extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { packages, type InstalledPackage, type PackageChange, type PackagePreview, type PackageSnapshot } from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { settingsReady } from "../../../store/settings";
import { ExtensionsSection } from "./Extensions";

const ipc = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), unsubscribe: vi.fn(), platform: "linux" }));
vi.mock("../../../store/shortcuts", async original => ({
  ...await original<object>(), get platform() { return ipc.platform; },
}));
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
const release = {
  commit: "a1".repeat(20), digest: createHash("sha256").update(exampleText).digest("hex"),
  catalog: JSON.parse(exampleText),
};
const batchWatch: PackagePreview = release.catalog.packages[0];
const catalog = { schema: 1, kind: "zerus-extension-catalog", namespace: "orbit", packages: [external], withdrawn: [] };
const publisherKey = "ab12".repeat(16);
const nextKey = "cd34".repeat(16);
const signed = (file: object) => JSON.stringify({
  schema: 1, kind: "zerus-signed-catalog", catalog: file, signature: "c".repeat(128),
}, null, 2);
function numbered(sequence: number, file: object = catalog, rotate = false) {
  const now = Math.floor(Date.now() / 1000);
  const edition = { sequence, issuedAt: now - 60, expiresAt: now + 60, ...(rotate && { nextKey }) };
  const text = JSON.stringify({ schema: 2, kind: "zerus-signed-catalog", catalog: file, ...edition,
    signature: "c".repeat(128), ...(rotate && { nextSignature: "d".repeat(128) }) }, null, 2);
  return { text, response: { ...file, edition } };
}
const preview = (id: string) => id === external.manifest.id ? external :
  id === batchWatch.manifest.id ? batchWatch :
  { manifest: entry(id).manifest, digest: entry(id).reference.digest };
const installed = (id: string): InstalledPackage => ({ ...preview(id), enabled: false, previous: null, source: "local" });
const filter = (key: string) => host.querySelector<HTMLButtonElement>('[data-filter="' + key + '"]')!;
const manageTab = () => host.querySelector<HTMLButtonElement>('[data-area="manage"]')!;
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
function field(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}
function signedPicker() {
  const picker = host.querySelector<HTMLElement>(".ec-picker")!;
  click(picker, "Signed catalog");
  expect(picker.querySelector("button[aria-pressed=true]")?.textContent).toBe("Signed catalog");
  return picker.querySelector<HTMLInputElement>('input[type=text][aria-label="Publisher public key"]')!;
}
function paste(text: string) {
  click(host, "Paste catalog JSON…");
  field(host.querySelector<HTMLTextAreaElement>(".ec-picker textarea")!, text);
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
    if (name === "extension_repository_status") return null;
    if (name === "extension_package_preview") return preview(JSON.parse(payload.text).id);
    if (name !== "extension_package_change") throw new Error(name);
    const change: PackageChange = payload.change;
    writes.push(change);
    const prior = snapshot.packages.find(p => p.manifest.id === change.id);
    if (change.action === "remember" && prior && change.proof) {
      const sequence = JSON.parse(change.proof.text).sequence;
      snapshot = { packages: [{ ...prior, advisories: [{ digest: change.digest, sequence }] }],
        revision: snapshot.revision + 1 };
      return snapshot;
    }
    const key = (change.action === "update" ? change.acceptNextKey : undefined)
      ?? change.proof?.publicKey ?? prior?.publisherKey;
    const sequence = change.proof ? JSON.parse(change.proof.text).sequence : prior?.publisherSequence;
    const item = installed(change.id);
    if (key) item.publisherKey = key;
    if (sequence) item.publisherSequence = sequence;
    if (prior && change.action === "update") item.previous = { manifest: prior.manifest, digest: prior.digest };
    item.enabled = change.action === "enable";
    snapshot = { packages: [item], revision: snapshot.revision + 1 };
    return snapshot;
  });
  document.body.append(host);
  dispose = render(() => createComponent(ExtensionsSection, {}), host);
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  return writes;
}

afterEach(() => {
  ipc.platform = "linux";
  dispose?.();
  bus.clearNotice("extension-package-change");
  host.remove();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

it("separates management from browsing and keeps developer tools and file actions opt-in", async () => {
  const writes = await mount();
  const categories = host.querySelector<HTMLElement>(".extension-filters")!;
  expect(manageTab().getAttribute("aria-pressed")).toBe("true");
  expect(categories.hidden).toBe(false);
  filter("catalog").click();
  expect(categories.hidden).toBe(true);
  const importer = host.querySelector<HTMLDetailsElement>(".ec-import")!;
  const developer = host.querySelector<HTMLDetailsElement>(".pc-developers")!;
  const grid = host.querySelector(".extension-catalog > .ec-grid")!;
  expect(grid.nextElementSibling).toBe(developer);
  expect(developer.open).toBe(false);
  expect(importer.open).toBe(false);
  expect(grid.querySelectorAll("article")).toHaveLength(6);
  for (const article of grid.querySelectorAll("article")) {
    expect(article.querySelector("header")?.textContent).not.toContain("studio.");
    expect(article.querySelector("details")?.open).toBe(false);
    expect(article.querySelector("details")?.textContent).toContain("SHA-256");
  }
  importer.querySelector("summary")!.click();
  expect(importer.open).toBe(true);
  expect(importer.querySelector("details.ec-extras")?.hasAttribute("open")).toBe(false);
  importer.querySelector("summary")!.click();
  expect(importer.open).toBe(false);
  manageTab().click();
  expect(categories.hidden).toBe(false);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
});

it("finds provider names and catalog tools in Russian and English without reading any contracts", async () => {
  vi.spyOn(i18n, "tr").mockImplementation((source, ...args) => i18n.translateWithCatalog(ru, "ru", source, ...args));
  const writes = await mount();
  const providers = count("providers");
  expect(providers).toBeGreaterThan(0);
  for (const q of ["Providers", "Провайдеры", "Provider adapters", "Адаптеры провайдеров"]) {
    type(q);
    expect(host.querySelectorAll(".adapter-row"), q).toHaveLength(providers);
  }
  for (const q of ["For developers", "Для разработчиков", "Features and versions", "Возможности и версии",
    "API versions", "Версии API"]) {
    type(q);
    const details = host.querySelector<HTMLDetailsElement>(".pc-developers")!;
    expect(details.open, q).toBe(false);
    expect(host.querySelector(".catalog-empty")).toBeNull();
    expect(count("catalog")).toBe(0);
    expect(count("all")).toBe(0);
    search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(document.activeElement).toBe(details.querySelector("summary"));
    filter("catalog").click();
    expect(host.querySelector(".extension-catalog .pc-developers")).toBeTruthy();
    expect(host.querySelector(".catalog-empty")).toBeNull();
    expect(host.querySelector<HTMLDetailsElement>(".ec-import")?.open).toBe(false);
    manageTab().click();
  }
  type("Open catalog file…");
  host.querySelector<HTMLButtonElement>(".ec-discover")!.click();
  for (const q of ["Open catalog file…", ru["Open catalog file…"], "Import…", "Импорт…"]) {
    type(q);
    expect(count("catalog")).toBe(0);
    expect(host.querySelector(".catalog-empty, .pc-developers")).toBeNull();
    expect(host.querySelector<HTMLDetailsElement>(".ec-import")?.open).toBe(false);
  }
  type("nothing matches here");
  expect(host.querySelector(".catalog-empty")).toBeTruthy();
  expect(host.querySelector(".pc-developers")).toBeNull();
  expect(host.querySelector<HTMLDetailsElement>(".ec-import")?.open).toBe(false);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
});

it("finds independent provider and built-in APIs without probing providers or package contracts", async () => {
  const writes = await mount();
  for (const [slot, id] of [["provider.catalog", "provider.claude"], ["builtin.session.inspector", "session.plan"]]) {
    type(slot);
    const row = host.querySelector<HTMLElement>('[data-setting="' + id + '"]')!;
    expect(row.querySelector(".pc-builtin")).toBeNull();
    row.querySelector<HTMLButtonElement>(".extension-disclosure")!.click();
    const versions = row.querySelector<HTMLDetailsElement>(".pc-builtin")!;
    expect(versions.open).toBe(false);
    expect(versions.querySelector("table")).toBeNull();
    versions.open = true;
    versions.dispatchEvent(new Event("toggle"));
    expect(versions.querySelector("tbody")?.textContent).toContain(slot);
    expect(versions.querySelector("tbody tr")?.getAttribute("data-supported")).toBe("true");
  }
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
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
  expect(document.activeElement).toBe(card("studio.fleet-review"));
  expect(document.activeElement?.getAttribute("aria-label")).toBe("Fleet review");
  type("session.progress.render/1");
  expect(count("catalog")).toBe(2);
  expect(card("studio-kit")).toBeTruthy();
  expect(card("studio.inspector").textContent).toContain("Show plan progress");
  expect(card("studio.inspector").textContent).toContain(entry("studio.inspector").reference.digest);
  type("missing-in-catalog");
  click(host, "Clear filters");
  expect(filter("catalog").getAttribute("aria-pressed")).toBe("true");
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(6);
  manageTab().click();
  filter("providers").click();
  filter("catalog").click();
  expect(packages.diagnostics().viewers).toBe(1);
  expect(ipc.listen).toHaveBeenCalledOnce();
  expect(ipc.invoke.mock.calls.map(([name]) => name)).toEqual(["extension_packages_list"]);
  dispose();
  expect(ipc.unsubscribe).toHaveBeenCalledOnce();
});

it("inspects supported extension APIs locally on demand and retries a failed read only by choice", async () => {
  const writes = await mount();
  filter("catalog").click();
  const details = host.querySelector<HTMLDetailsElement>(".extension-catalog .package-compatibility")!;
  expect(details.open).toBe(false);
  expect(details.textContent).toContain("For developers");
  expect(details.textContent).toContain("Features and versions");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  ipc.invoke.mockRejectedValueOnce("private details");
  details.open = true;
  details.dispatchEvent(new Event("toggle"));
  await vi.waitFor(() => expect(details.querySelector("[role=alert]")?.textContent).toContain("Could not read the supported APIs."));
  expect(details.textContent).not.toContain("private details");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_package_contracts"]]);
  ipc.invoke.mockResolvedValueOnce([
    { slot: "overview.metric/1", minor: 0,
      queries: [{ query: "overview.all/1", since: 0, permission: "overview.all.read/1" }] },
    { slot: "sessions.view/1", minor: 0,
      queries: [{ query: "sessions.background/1", since: 0, permission: "sessions.view.render/1" }] },
    { slot: "session.inspector/1", minor: 3, queries: [
      { query: "activity.groups/1", since: 2, permission: "activity.groups.render/1" },
      { query: "activity.breakdown/1", since: 1, permission: "activity.breakdown.render/1" },
    ] },
  ]);
  click(details, "Retry");
  await vi.waitFor(() => expect(details.querySelectorAll(".pc-slot")).toHaveLength(3));
  expect(details.textContent).toContain("Count sessions across all computers in this window.");
  expect([...details.querySelectorAll(".pc-slot")].map(slot => slot.getAttribute("aria-label"))).toEqual([
    "Overview metrics", "Session views", "Session side panel",
  ]);
  expect([...details.querySelectorAll(".pc-version")].map(badge => badge.getAttribute("title"))).toEqual([
    "Available here 1.0", "Available here 1.0", "Available here 1.3",
  ]);
  expect(details.querySelector("[role=alert]")).toBeNull();
  expect([...details.querySelectorAll("li")].map(el => [...el.children].map(c => c.textContent))).toEqual([
    ["All sessions", "since 1.0"], ["Background sessions", "since 1.0"],
    ["Activity groups", "since 1.2"], ["Tool failure rate", "since 1.3"], ["Activity breakdown", "since 1.1"],
  ]);
  expect(details.textContent).not.toContain("/1");
  const technical = details.querySelector<HTMLDetailsElement>("details")!;
  expect(technical.textContent).toContain("Technical identifiers");
  technical.open = true;
  technical.dispatchEvent(new Event("toggle"));
  expect(details.textContent).toContain("session.inspector/1");
  expect(details.textContent).toContain("activity.groups/1");
  technical.open = false;
  technical.dispatchEvent(new Event("toggle"));
  expect(details.querySelector("code")).toBeNull();
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_package_contracts"], ["extension_package_contracts"],
  ]);
  expect(writes).toEqual([]);
});

it("keeps an unavailable catalog sibling searchable but inert and reviews only the compatible package", async () => {
  const writes = await mount();
  filter("catalog").click();
  const manifest = { ...external.manifest, id: "orbit.sam", requires: { ...external.manifest.requires,
    minimum: [{ slot: "session.inspector/1", minor: 3 }] } };
  const digest = createHash("sha256").update(JSON.stringify(manifest)).digest("hex");
  const text = JSON.stringify({ ...catalog, packages: [{ manifest, digest }, external] });
  const skipped = { id: manifest.id, version: manifest.version, digest, slot: "session.inspector/1", required: 3, supported: 2 };
  ipc.invoke.mockResolvedValueOnce({ ...catalog, unavailable: [skipped] });
  paste(text);
  const unavailable = () => host.querySelector<HTMLElement>('[data-incompatible-package="orbit.sam"]')!;
  await vi.waitFor(() => expect(unavailable()).toBeTruthy());
  expect(count("catalog")).toBe(8);
  expect(host.querySelector(".ec-file")?.textContent).toContain("Packages in file (2)");
  expect(unavailable().textContent).toContain("Newer API required");
  expect(unavailable().textContent).toContain("Session side panel requires API 1.3. This computer supports 1.2.");
  expect(unavailable().textContent).toContain("SHA-256 " + digest);
  expect(unavailable().querySelector("button, a, input")).toBeNull();
  expect(listing()).toBeTruthy();
  type("orbit.sam");
  expect(count("catalog")).toBe(1);
  expect(unavailable()).toBeTruthy();
  expect(listing()).toBeNull();
  type("orbit.sample");
  expect(unavailable()).toBeNull();
  expect(listing()).toBeTruthy();
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_catalog_preview", { text }]]);
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(external.digest));
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_preview", { text: JSON.stringify(external.manifest) });
  expect(writes).toEqual([]);
  click(dialog(), "Cancel");
});

it("never offers enabling an exact installed copy paused by the host API", async () => {
  const paused = { ...installed("studio.groups"),
    incompatible: { slot: "session.inspector/1", required: 2, supported: 1, wasEnabled: true } };
  const writes = await mount([paused]);
  filter("catalog").click();
  const installedCard = card("studio.groups");
  expect(installedCard.querySelector("[data-status=incompatible]")?.textContent).toContain("Newer API required");
  expect([...installedCard.querySelectorAll("button")].map(node => node.textContent)).toEqual(["Manage"]);
  click(installedCard, "Manage");
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("Paused here.");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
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
  await Promise.resolve();
  expect(document.activeElement).toBe(card("studio-kit").querySelector("button"));
  expect(dialog()).toBeNull();
  expect(search().value).toBe("studio kit");
  expect(writes).toEqual([]);
});

it("returns focus to the selected catalog action after cancelling a review", async () => {
  const writes = await mount();
  filter("catalog").click();
  const origin = card("studio.inspector").querySelector("button")!;
  origin.focus();
  origin.click();
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Install"));
  click(dialog(), "Cancel");
  await Promise.resolve();
  expect(document.activeElement).toBe(origin);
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

it("checks the bundled author trial on demand and never labels an imported copy as bundled", async () => {
  const writes = await mount();
  filter("catalog").click();
  expect(ipc.invoke.mock.calls.some(([name]) => name === "extension_catalog_preview")).toBe(false);
  ipc.invoke.mockResolvedValueOnce(JSON.parse(exampleText));
  click(host, "Open example catalog");
  await vi.waitFor(() => expect(host.querySelector('[data-file-package="kiln.batch-watch"]')).toBeTruthy());
  expect(ipc.invoke).toHaveBeenCalledWith("extension_catalog_preview", { text: exampleText });
  const panel = host.querySelector(".ec-file")!;
  expect(document.activeElement).toBe(panel);
  expect(panel.getAttribute("aria-label")).toBe("Example catalog");
  expect(panel.textContent).toContain("Publisher unverified");
  expect(panel.textContent).toContain("Batch Watch");
  expect(panel.textContent).toContain("1.0.0");
  expect(panel.textContent).toContain("1.1.0");
  click(host, "Close catalog");
  await Promise.resolve();
  expect(document.activeElement).toBe(host.querySelector(".ec-import > summary"));
  ipc.invoke.mockResolvedValueOnce(JSON.parse(exampleText));
  paste(exampleText);
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.getAttribute("aria-label")).toBe("Catalog from file"));
  expect(host.querySelector(".ec-file")!.textContent).not.toContain("Batch Watch");
  expect(host.querySelector(".ec-file")!.textContent).not.toContain("Verified against this build");
  expect(ipc.invoke.mock.calls.some(([name]) => name === "extension_release_catalog_preview")).toBe(false);
  expect(writes).toEqual([]);
});

it("fetches only on explicit GitHub choice, shows the build pins and requires a separate unsigned install", async () => {
  const writes = await mount();
  filter("catalog").click();
  const example = host.querySelector(".ec-example")!;
  expect(example.textContent).toContain("same Batch Watch catalog");
  expect(example.textContent).toContain("Open example catalog");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  ipc.invoke.mockResolvedValueOnce(release);
  click(example, "Open from GitHub");
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.getAttribute("aria-label")).toBe("GitHub example catalog"));
  const panel = host.querySelector(".ec-file")!;
  expect(panel.textContent).toContain("Verified against this build");
  expect(panel.textContent).toContain("no publisher signature");
  expect(panel.textContent).not.toContain("Signature verified");
  expect([...panel.querySelectorAll(".ec-key code")].map(node => node.textContent)).toEqual([release.commit, release.digest]);
  const listing = panel.querySelector('[data-file-package="kiln.batch-watch"]')!;
  expect(listing.textContent).toContain(batchWatch.digest);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_release_catalog_preview"]]);
  click(listing, "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(batchWatch.digest));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(listing.textContent).toContain("Installed, disabled"));
  expect(writes).toEqual([{ action: "install", id: batchWatch.manifest.id, text: JSON.stringify(batchWatch.manifest),
    digest: batchWatch.digest, revision: 1 }]);
  expect(writes[0]).not.toHaveProperty("proof");
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_release_catalog_preview", "extension_package_preview", "extension_package_change",
  ]);
});

it("keeps the offline option manual after a release refusal and hides example controls while importing", async () => {
  const writes = await mount();
  filter("catalog").click();
  click(host, "Paste catalog JSON…");
  expect(host.querySelector(".ec-example")).toBeNull();
  click(host, "Cancel");
  click(host, "Signed catalog");
  expect(host.querySelector(".ec-example")).toBeNull();
  click(host, "Signed catalog");
  ipc.invoke.mockRejectedValueOnce("private network error");
  click(host, "Open from GitHub");
  await vi.waitFor(() => expect(host.querySelector(".ec-picker [role=alert]")?.textContent).toContain("bundled example offline"));
  expect(host.textContent).not.toContain("private network error");
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_release_catalog_preview"]]);
  ipc.invoke.mockResolvedValueOnce(release.catalog);
  click(host, "Open example catalog");
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.getAttribute("aria-label")).toBe("Example catalog"));
  expect(host.querySelector(".ec-file")?.textContent).not.toContain("Verified against this build");
  expect(writes).toEqual([]);
});

it("blocks duplicate release reads and discards late results after leaving the picker", async () => {
  const writes = await mount();
  filter("catalog").click();
  let finish!: (result: typeof release) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<typeof release>(resolve => { finish = resolve; }));
  const button = [...host.querySelectorAll(".ec-example button")].find(node => node.textContent === "Open from GitHub") as HTMLButtonElement;
  button.click();
  button.click();
  expect([...host.querySelectorAll<HTMLButtonElement>(".ec-picker button")].every(node => node.disabled)).toBe(true);
  manageTab().click();
  filter("providers").click();
  filter("catalog").click();
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(JSON.stringify(catalog));
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  finish(release);
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(listing()).toBeTruthy();
  expect(host.querySelector(".ec-file")?.getAttribute("aria-label")).toBe("Catalog from file");
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_release_catalog_preview", "extension_catalog_preview",
  ]);
  expect(writes).toEqual([]);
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
  manageTab().click();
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

it("pins the signed file and separate key through confirmation, then enables without resending the proof", async () => {
  const writes = await mount();
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const proof = { text: signed(catalog), publicKey: publisherKey };
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(proof.text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_signed_catalog_preview", proof],
  ]);
  const file = host.querySelector(".ec-file")!;
  expect(file.textContent).toContain("Signature verified");
  expect(file.textContent).toContain(publisherKey);
  expect(file.textContent).not.toContain("Publisher unverified");
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(publisherKey));
  const { manifest, digest } = external;
  const text = JSON.stringify(manifest);
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_preview", { text });
  expect(dialog().textContent).toContain(digest);
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(listing().textContent).toContain("Installed, disabled"));
  expect(writes).toStrictEqual([{ action: "install", id: manifest.id, text, digest, revision: 1, proof }]);
  click(listing(), "Review and enable…");
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(listing().querySelector("[data-status=ready]")).toBeTruthy());
  expect(writes[1]).toStrictEqual({ action: "enable", id: manifest.id, current: digest, revision: 2 });
  expect(packages.snapshot()?.packages[0].publisherKey).toBe(publisherKey);
  click(listing(), "Manage");
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("Signed package");
  expect(host.querySelector(".pkg-installed")?.textContent).toContain(publisherKey);
});

it("requires a well-formed key before preview and never retries a signature failure as an ordinary catalog", async () => {
  const writes = await mount();
  filter("catalog").click();
  const key = signedPicker();
  const text = signed(catalog);
  click(host, "Paste catalog JSON…");
  field(host.querySelector<HTMLTextAreaElement>(".ec-picker textarea")!, text);
  const review = host.querySelector<HTMLButtonElement>(".ec-picker .primary")!;
  expect(review.disabled).toBe(true);
  field(key, publisherKey.toUpperCase());
  expect(review.disabled).toBe(true);
  expect(host.querySelector<HTMLInputElement>(".ec-picker input[type=file]")?.disabled).toBe(true);
  expect(ipc.invoke).toHaveBeenCalledOnce();
  field(key, publisherKey);
  expect(review.disabled).toBe(false);
  ipc.invoke.mockRejectedValueOnce("private parser details");
  review.click();
  await vi.waitFor(() => expect(host.querySelector(".ec-picker [role=alert]")?.textContent)
    .toContain("Could not verify the signed catalog"));
  expect(host.textContent).not.toContain("private parser details");
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(key.value).toBe(publisherKey);
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_signed_catalog_preview", { text, publicKey: publisherKey }],
  ]);
  expect(writes).toEqual([]);
});

it("reuses a saved key for an update and shows matching signed withdrawals on current and rollback copies", async () => {
  const current = sample("0.3.0"), previous = sample("0.2.0");
  const writes = await mount([{ ...current, previous, enabled: true, source: "local", publisherKey }]);
  filter("catalog").click();
  const key = signedPicker();
  expect(key.value).toBe("");
  host.querySelector<HTMLButtonElement>('[data-publisher-package="orbit.sample"]')!.click();
  expect(key.value).toBe(publisherKey);
  const withdrawn = [current, previous].map(({ manifest, digest }) => ({ id: manifest.id, version: manifest.version, digest }));
  const file = { ...catalog, withdrawn };
  const proof = { text: signed(file), publicKey: publisherKey };
  ipc.invoke.mockResolvedValueOnce(file);
  choose(new File([proof.text], "signed.json"));
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_signed_catalog_preview", proof);
  const matches = [...host.querySelectorAll<HTMLElement>(".ec-withdrawals [data-match]")];
  expect(matches.map(el => el.dataset.match)).toEqual(["current", "previous"]);
  click(matches[0], "Manage");
  expect([...host.querySelectorAll(".pkg-installed .ec-warning")].map(el => el.textContent)).toEqual([
    "The open catalog marks version 0.3.0 as withdrawn.",
    "The open catalog marks rollback copy 0.2.0 as withdrawn.",
  ]);
  click(host, "Roll back…");
  expect(dialog().textContent).toContain("The open catalog marks version 0.2.0 as withdrawn.");
  click(dialog(), "Cancel");
  filter("catalog").click();
  click(listing(), "Review update…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(publisherKey));
  expect(writes).toEqual([]);
  click(dialog(), "Update");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes).toStrictEqual([{ action: "update", id: external.manifest.id, text: JSON.stringify(external.manifest),
    current: current.digest, digest: external.digest, revision: 1, proof }]);
});

it("keeps Import reachable after Manage leaves an exact-ID filter and the catalog is closed", async () => {
  const writes = await mount([installed(external.manifest.id)]);
  filter("catalog").click();
  const first = numbered(1);
  field(signedPicker(), publisherKey);
  ipc.invoke.mockResolvedValueOnce(first.response);
  paste(first.text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(listing().textContent).toContain("Unsigned local copy");
  expect(listing().textContent).toContain("confirm the key with the publisher through a separate channel");
  expect(listing().textContent).toContain("copy the JSON and note your settings");
  expect(listing().textContent).not.toContain("Different publisher key");
  expect([...listing().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Manage"]);
  click(listing(), "Manage");
  expect(search().value).toBe(external.manifest.id);
  expect(host.querySelector(".pkg-installed")?.textContent).toContain("Copy JSON");
  filter("catalog").click();
  click(host, "Close catalog");
  await vi.waitFor(() => expect(document.activeElement).toBe(host.querySelector(".ec-import > summary")));
  expect(count("catalog")).toBe(0);
  expect(host.querySelector(".catalog-empty")).toBeTruthy();
  expect(search().value).toBe(external.manifest.id);
  const importer = host.querySelector<HTMLDetailsElement>(".ec-import")!;
  expect(importer.open).toBe(false);
  importer.querySelector("summary")!.click();
  expect(importer.open).toBe(true);
  expect(ipc.invoke).toHaveBeenCalledTimes(2);
  const next = numbered(2, catalog, true);
  field(signedPicker(), publisherKey);
  ipc.invoke.mockResolvedValueOnce(next.response);
  paste(next.text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(count("catalog")).toBe(1);
  expect(listing().textContent).toContain("Update only");
  expect(listing().textContent).toContain("signed with the original key");
  expect(listing().textContent).not.toContain("removing the local package");
  expect([...listing().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Manage"]);
  expect(writes).toEqual([]);
});

it.each(["unsigned", "another key"])("offers only Manage for a bound package from a catalog with %s", async kind => {
  const previous = sample("0.2.0");
  const writes = await mount([{ ...installed(external.manifest.id), previous, publisherKey }]);
  filter("catalog").click();
  const file = { ...catalog, withdrawn: [
    { id: previous.manifest.id, version: previous.manifest.version, digest: previous.digest },
  ] };
  if (kind === "another key") field(signedPicker(), "b".repeat(64));
  ipc.invoke.mockResolvedValueOnce(file);
  paste(kind === "unsigned" ? JSON.stringify(file) : signed(file));
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(listing().textContent).toContain(kind === "unsigned" ? "Signed catalog required" : "Different publisher key");
  expect(listing().textContent).not.toContain("removing the local package");
  expect([...listing().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Manage"]);
  expect(host.querySelector(".ec-withdrawals [data-match]")?.getAttribute("data-match")).toBe("absent");
  click(listing(), "Manage");
  expect(host.querySelector(".pkg-installed .ec-warning")).toBeNull();
  expect(ipc.invoke).toHaveBeenCalledTimes(2);
  expect(writes).toEqual([]);
});

it("keeps local group editing and manual package imports from updating a bound package", async () => {
  const writes = await mount([{ ...sample("0.9.0"), previous: null, enabled: true, source: "local", publisherKey }]);
  manageTab().click();
  filter("packages").click();
  const local = host.querySelector(".pkg-installed")!;
  expect(local.textContent).toContain("Signed package");
  expect(local.textContent).not.toContain("Edit groups…");
  click(host, "Import JSON…");
  field(dialog().querySelector("textarea")!, JSON.stringify(external.manifest));
  click(dialog(), "Review package");
  await vi.waitFor(() => expect(dialog().querySelector("[role=alert]")?.textContent).toMatch(/signed catalog/i));
  expect(dialog().textContent).not.toContain("Edit groups…");
  expect([...dialog().querySelectorAll("button")].map(b => b.textContent)).not.toContain("Update");
  expect(writes).toEqual([]);
});

it("reports an expired signed preview without falling back or opening the file", async () => {
  const writes = await mount();
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const { text } = numbered(4);
  ipc.invoke.mockRejectedValueOnce("expired");
  paste(text);
  await vi.waitFor(() => expect(host.querySelector(".ec-picker [role=alert]")?.textContent)
    .toContain("This catalog has expired or is not valid yet."));
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_signed_catalog_preview", { text, publicKey: publisherKey }],
  ]);
  expect(writes).toEqual([]);
});

it("closes a pending review exactly at expiration on window focus", async () => {
  const writes = await mount();
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const { text, response } = numbered(4);
  ipc.invoke.mockResolvedValueOnce(response);
  paste(text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-file")!.textContent).toContain("Edition 4");
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Edition 4"));
  const now = vi.spyOn(Date, "now").mockReturnValue(response.edition.expiresAt * 1000 - 1);
  window.dispatchEvent(new Event("focus"));
  expect(dialog()).toBeTruthy();
  now.mockReturnValue(response.edition.expiresAt * 1000);
  window.dispatchEvent(new Event("focus"));
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(dialog()).toBeNull();
  expect(host.textContent).toContain("Zerus closed the catalog because its validity period ended or the clock changed.");
  expect(writes).toEqual([]);
});

it("blocks replayed updates, including unnumbered files, and hides obsolete withdrawal notices", async () => {
  const current = sample("0.9.0");
  const writes = await mount([{ ...current, previous: null, enabled: true, source: "local", publisherKey, publisherSequence: 4 }]);
  const file = { ...catalog, withdrawn: [
    { id: current.manifest.id, version: current.manifest.version, digest: current.digest },
  ] };
  filter("catalog").click();
  for (const sequence of [undefined, 3, 4]) {
    field(signedPicker(), publisherKey);
    const { response, text } = sequence ? numbered(sequence, file) : { response: file, text: signed(file) };
    ipc.invoke.mockResolvedValueOnce(response);
    paste(text);
    await vi.waitFor(() => expect(listing()?.textContent).toContain("Newer edition required"));
    expect([...listing().querySelectorAll("button")].map(b => b.textContent)).toEqual(["Manage"]);
    expect(host.querySelector(".ec-withdrawals [data-match]")?.getAttribute("data-match"))
      .toBe(sequence === 4 ? "current" : "absent");
    click(host, "Close catalog");
  }
  expect(writes).toEqual([]);
  expect(ipc.invoke).toHaveBeenCalledTimes(4);
});

it("allows a separate enable for the exact copy just installed from this edition", async () => {
  const writes = await mount();
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const { text, response } = numbered(5);
  ipc.invoke.mockResolvedValueOnce(response);
  paste(text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Edition 5"));
  click(dialog(), "Install");
  await vi.waitFor(() => expect(packages.snapshot()?.packages[0].publisherSequence).toBe(5));
  expect(writes[0]).not.toHaveProperty("acceptNextKey");
  click(listing(), "Review and enable…");
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(listing().querySelector("[data-status=ready]")).toBeTruthy());
  expect(writes[1]).toStrictEqual({ action: "enable", id: external.manifest.id, current: external.digest, revision: 2 });
});

it("never offers a first install from a key handover", async () => {
  const writes = await mount();
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const { text, response } = numbered(5, catalog, true);
  ipc.invoke.mockResolvedValueOnce(response);
  paste(text);
  await vi.waitFor(() => expect(listing()?.textContent).toContain("Update only"));
  expect(host.querySelector(".ec-handover")?.textContent).toContain(nextKey);
  expect(listing().querySelector("button")).toBeNull();
  expect(ipc.invoke).toHaveBeenCalledTimes(2);
  expect(writes).toEqual([]);
});

it("shows both keys and binds explicit handover approval to the new key and original signed edition", async () => {
  const current = sample("0.9.0");
  const writes = await mount([{ ...current, previous: null, enabled: true, source: "local", publisherKey, publisherSequence: 4 }]);
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const file = { ...catalog, withdrawn: [
    { id: current.manifest.id, version: current.manifest.version, digest: current.digest },
  ] };
  const { text, response } = numbered(5, file, true);
  ipc.invoke.mockResolvedValueOnce(response);
  paste(text);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-withdrawals [data-match=current]")).toBeTruthy();
  click(listing(), "Review update…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Update and change key"));
  expect(dialog().textContent).toContain(publisherKey);
  expect(dialog().textContent).toContain(nextKey);
  expect(dialog().textContent).toContain("Edition 5");
  expect(writes).toEqual([]);
  click(dialog(), "Update and change key");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes).toStrictEqual([{ action: "update", revision: 1, id: external.manifest.id, current: current.digest,
    text: JSON.stringify(external.manifest), digest: external.digest, proof: { text, publicKey: publisherKey },
    acceptNextKey: nextKey }]);
  expect(packages.snapshot()?.packages[0]).toMatchObject({ publisherKey: nextKey, publisherSequence: 5, previous: current });
  expect(listing().textContent).toContain("Different publisher key");
  expect(host.querySelector(".ec-withdrawals [data-match=absent]")).toBeTruthy();
  click(listing(), "Manage");
  expect(host.querySelector(".pkg-installed .ec-warning")).toBeNull();
  expect(host.querySelector(".pkg-installed")?.textContent).toContain(nextKey);
});

const fingerprint = "ef56".repeat(16);
const revision = "cd67".repeat(16);
async function enterRepository() {
  filter("catalog").click();
  click(host, "Test repository…");
  await vi.waitFor(() => expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(false));
}
function repositoryResponse(sequence: number, file: object = catalog, saved = false, currentRevision = revision) {
  const { text, response } = numbered(sequence, file);
  const proof = { text, publicKey: publisherKey };
  ipc.invoke.mockResolvedValueOnce({ ...proof, source: fingerprint, revision: currentRevision, saved }).mockResolvedValueOnce(response);
  return proof;
}

it.each(["macos", "windows"])("offers the developer repository only on supported desktop hosts (%s)", async platform => {
  ipc.platform = platform;
  await mount();
  filter("catalog").click();
  expect(host.querySelector(".ec-picker")!.textContent?.includes("Test repository…")).toBe(platform === "macos");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
});

it("shows a saved source offline and forgets only the confirmed source and edition, keeping installed packages", async () => {
  const copy = installed("orbit.sample");
  const writes = await mount([copy]);
  const saved = { source: fingerprint, lastAccepted: 8, revision };
  ipc.invoke.mockResolvedValueOnce(saved);
  await enterRepository();
  const panel = host.querySelector(".ec-repository")!;
  expect(panel.querySelector(".ec-key code")?.textContent).toEqual(fingerprint);
  expect(panel.textContent).toContain("Last accepted edition 8");
  expect([...panel.querySelectorAll("details code")].map(node => node.textContent)).toEqual([
    "bash crates/extension-contract/repository-lab/run.sh serve",
    "bash crates/extension-contract/repository-lab/run.sh serve-saved",
    "bash crates/extension-contract/repository-lab/run.sh serve-recovery",
  ]);
  click(panel, "Forget source…");
  expect(panel.textContent).toContain("local verification history. Installed packages stay on this computer.");
  click(panel, "Cancel");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_repository_status"]]);
  click(panel, "Forget source…");
  let finish!: () => void;
  ipc.invoke.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  const confirm = panel.querySelector<HTMLButtonElement>(".ec-source .danger")!;
  confirm.click();
  confirm.click();
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  manageTab().click();
  filter("providers").click();
  filter("catalog").click();
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  finish();
  await vi.waitFor(() => expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(false));
  expect(host.querySelector(".ec-source")).toBeNull();
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_repository_status"], ["extension_repository_forget", saved],
  ]);
  expect(packages.snapshot()?.packages).toEqual([copy]);
  expect(writes).toEqual([]);
});

it("asks to compare the server fingerprint before saving and requires a new review bound to the saved source", async () => {
  const writes = await mount();
  await enterRepository();
  const { text } = repositoryResponse(8);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  const source = host.querySelector(".ec-file .ec-source")!;
  expect(source.querySelector("code")?.textContent).toBe(fingerprint);
  click(source, "Remember source…");
  expect(source.textContent).toContain("Compare the full fingerprint");
  expect(source.textContent).toContain("accept only this test source");
  click(source, "Cancel");
  expect(ipc.invoke).toHaveBeenCalledTimes(4);
  click(source, "Remember source…");
  const saved = { source: fingerprint, lastAccepted: 8, revision };
  let finish!: (value: typeof saved) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<typeof saved>(resolve => { finish = resolve; }));
  const confirm = source.querySelector<HTMLButtonElement>(".primary")!;
  confirm.click();
  confirm.click();
  expect(listing()).toBeNull();
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  finish(saved);
  await vi.waitFor(() => expect(host.querySelector(".ec-repository")?.textContent).toContain("Last accepted edition 8"));
  expect(ipc.invoke.mock.calls.slice(4)).toStrictEqual([["extension_repository_remember", { source: fingerprint, text }]]);
  expect(writes).toEqual([]);
  const proof = repositoryResponse(9, catalog, true);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-file .ec-source")?.textContent).toContain("Saved source");
  expect(host.querySelector(".ec-file .ec-source button")).toBeNull();
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(fingerprint));
  expect(dialog().textContent).toContain("Saved source");
  click(dialog(), "Install");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes[0].proof).toStrictEqual({ ...proof, repository: true, repositorySource: fingerprint, repositorySaved: true });
});

it("ignores late local status after cancel and requires a fresh status after an uncertain write", async () => {
  await mount();
  let deliver!: (value: null) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<null>(resolve => { deliver = resolve; }));
  filter("catalog").click();
  click(host, "Test repository…");
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  click(host, "Cancel");
  const saved = { source: fingerprint, lastAccepted: 8, revision };
  ipc.invoke.mockResolvedValueOnce(saved);
  await enterRepository();
  deliver(null);
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(host.querySelector(".ec-key code")?.textContent).toBe(fingerprint);
  click(host, "Forget source…");
  ipc.invoke.mockRejectedValueOnce("changed");
  click(host, "Forget source");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("source changed"));
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  expect(host.querySelector(".ec-source")).toBeNull();
  click(host, "Cancel");
  await enterRepository();
  expect(host.querySelector(".ec-source")).toBeNull();
  expect(ipc.invoke.mock.calls).toStrictEqual([
    ["extension_packages_list"], ["extension_repository_status"], ["extension_repository_status"],
    ["extension_repository_forget", saved], ["extension_repository_status"],
  ]);
});

it.each([
  { sequence: 7, saved: true, source: fingerprint },
  { sequence: 8, saved: false, source: fingerprint },
  { sequence: 9, saved: true, source: "efab".repeat(16) },
])("refuses a preview that conflicts with the saved source or edition (%#)", async ({ sequence, saved, source }) => {
  const writes = await mount();
  ipc.invoke.mockResolvedValueOnce({ source, lastAccepted: 8, revision });
  await enterRepository();
  repositoryResponse(sequence, catalog, saved);
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("source changed"));
  expect(listing()).toBeNull();
  expect(host.querySelector(".ec-repository .ec-key code")?.textContent).toBe(source);
  expect(writes).toEqual([]);
});

const remembered = { source: fingerprint, lastAccepted: 41, revision };
const replacement = "ac".repeat(32);
const digest = "bc".repeat(32);
const replacementPreview = { source: replacement, lastAccepted: 42, publicKey: nextKey, digest };
const replacementInput = () => host.querySelector<HTMLInputElement>('.ec-recovery input[aria-label="New source fingerprint"]')!;
async function beginRecovery() {
  ipc.invoke.mockResolvedValueOnce(remembered);
  await enterRepository();
  expect(host.querySelector(".ec-repository")?.textContent).not.toContain("Recover source…");
  ipc.invoke.mockRejectedValueOnce("changed");
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository")?.textContent).toContain("Recover source…"));
  click(host, "Recover source…");
}

it("offers recovery only for a changed remembered source, never for a missing server or an unbound preview", async () => {
  await mount();
  await enterRepository();
  ipc.invoke.mockRejectedValueOnce("changed");
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")).toBeTruthy());
  expect(host.querySelector(".ec-repository")?.textContent).not.toContain("Recover source…");
  click(host, "Cancel");
  ipc.invoke.mockResolvedValueOnce(remembered);
  await enterRepository();
  ipc.invoke.mockRejectedValueOnce("unavailable");
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")).toBeTruthy());
  expect(host.querySelector(".ec-repository")?.textContent).not.toContain("Recover source…");
  expect(host.querySelector(".ec-repository")?.textContent).toContain("Forget source…");
});

it("requires a manual fingerprint and distinct confirmations while preserving installed publisher bindings", async () => {
  const copy = { ...installed("orbit.sample"), publisherKey, publisherSequence: 41 };
  const writes = await mount([copy]);
  await beginRecovery();
  const input = replacementInput();
  expect(input.value).toBe("");
  expect(host.querySelector(".ec-recovery")?.textContent).toContain("original signing keys are lost");
  const check = host.querySelector<HTMLButtonElement>(".ec-recovery .primary")!;
  for (const bad of [fingerprint, "", replacement.toUpperCase(), replacement.slice(1), replacement + "0"]) {
    field(input, bad);
    expect(check.disabled).toBe(true);
  }
  field(input, replacement);
  expect(check.disabled).toBe(false);
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_repository_status"], ["extension_repository_preview"],
  ]);
  let present!: (result: typeof replacementPreview) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<typeof replacementPreview>(resolve => { present = resolve; }));
  check.click();
  check.click();
  expect(input.disabled).toBe(true);
  expect(host.querySelector(".ec-recovery")?.textContent).not.toContain("Replace saved source");
  present(replacementPreview);
  await vi.waitFor(() => expect(host.querySelector(".ec-recovery")?.textContent).toContain("Replace saved source"));
  const panel = host.querySelector(".ec-repository")!;
  expect([...panel.querySelectorAll(".ec-source code")].map(node => node.textContent)).toEqual([
    fingerprint, replacement, nextKey, digest,
  ]);
  expect(panel.textContent).toContain("Last accepted edition 41");
  expect(panel.textContent).toContain("Edition 42");
  expect(panel.textContent).toContain("A different publisher cannot update them.");
  expect(ipc.invoke.mock.calls.slice(3)).toStrictEqual([
    ["extension_repository_recovery_preview", { ...remembered, replacement }],
  ]);
  const accepted = { source: replacement, lastAccepted: 42, revision: "ae".repeat(32) };
  let finish!: (result: typeof accepted) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<typeof accepted>(resolve => { finish = resolve; }));
  const confirm = panel.querySelector<HTMLButtonElement>(".ec-recovery .danger")!;
  confirm.click();
  confirm.click();
  expect(panel.querySelector<HTMLButtonElement>("button.primary")?.disabled).toBe(true);
  expect(panel.querySelector(".ec-recovery")).toBeNull();
  finish(accepted);
  await vi.waitFor(() => expect(panel.querySelector(".ec-key code")?.textContent).toBe(replacement));
  expect(panel.textContent).toContain("Last accepted edition 42");
  expect(panel.textContent).not.toContain("Recover source…");
  expect(ipc.invoke.mock.calls.slice(4)).toStrictEqual([
    ["extension_repository_recover", { ...remembered, replacement, edition: 42, digest }],
  ]);
  expect(packages.snapshot()?.packages).toStrictEqual([copy]);
  expect(writes).toEqual([]);
});

it("drops a late replacement on cancel or navigation and never carries an old confirmation into the next check", async () => {
  await mount();
  await beginRecovery();
  for (const leave of [false, true]) {
    let present!: (result: typeof replacementPreview) => void;
    ipc.invoke.mockReturnValueOnce(new Promise<typeof replacementPreview>(resolve => { present = resolve; }));
    field(replacementInput(), replacement);
    click(host, "Check replacement");
    if (leave) {
      manageTab().click();
      filter("providers").click();
      filter("catalog").click();
      await beginRecovery();
    } else {
      click(host, "Cancel");
      click(host, "Recover source…");
    }
    present(replacementPreview);
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(replacementInput().value).toBe("");
    expect(host.querySelector(".ec-recovery")?.textContent).not.toContain("Replace saved source");
  }
  field(replacementInput(), replacement);
  ipc.invoke.mockResolvedValueOnce(replacementPreview);
  click(host, "Check replacement");
  await vi.waitFor(() => expect(host.querySelector(".ec-recovery .danger")).toBeTruthy());
  click(host, "Cancel");
  click(host, "Recover source…");
  expect(replacementInput().value).toBe("");
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_repository_recover")).toHaveLength(0);
});

it("refuses a replayed edition and blocks reuse of a rejected recovery confirmation", async () => {
  await mount();
  await beginRecovery();
  field(replacementInput(), replacement);
  ipc.invoke.mockResolvedValueOnce({ ...replacementPreview, lastAccepted: 41 });
  click(host, "Check replacement");
  await vi.waitFor(() => expect(host.querySelector(".ec-recovery [role=alert]")?.textContent).toContain("later edition"));
  expect(host.querySelector(".ec-recovery .danger")).toBeNull();
  ipc.invoke.mockResolvedValueOnce(replacementPreview);
  click(host, "Check replacement");
  await vi.waitFor(() => expect(host.querySelector(".ec-recovery .danger")).toBeTruthy());
  ipc.invoke.mockRejectedValueOnce("changed");
  click(host, "Replace saved source");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("source changed"));
  expect(host.querySelector(".ec-repository .ec-source")).toBeNull();
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_repository_status", "extension_repository_preview",
    "extension_repository_recovery_preview", "extension_repository_recovery_preview", "extension_repository_recover",
  ]);
});

it("reads the new local revision before offering Forget after revocation at the same edition", async () => {
  await mount();
  ipc.invoke.mockResolvedValueOnce(remembered);
  await enterRepository();
  const reviewedRevision = "ad".repeat(32);
  repositoryResponse(41, catalog, true, reviewedRevision);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  const revoked = { ...remembered, revision: "bd".repeat(32) };
  ipc.invoke.mockRejectedValueOnce("delegation").mockResolvedValueOnce(revoked);
  click(host, "Refresh repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")).toBeTruthy());
  expect(ipc.invoke.mock.calls.at(-1)).toStrictEqual(["extension_repository_status"]);
  click(host, "Forget source…");
  ipc.invoke.mockRejectedValueOnce("changed");
  click(host, "Forget source");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("source changed"));
  expect(ipc.invoke.mock.calls.at(-1)).toStrictEqual([
    "extension_repository_forget", revoked,
  ]);
});

it("opens the test repository only on request, preserves signed proof and confirms install and enable separately", async () => {
  const writes = await mount();
  await enterRepository();
  const panel = host.querySelector(".ec-repository")!;
  expect(panel.textContent).toContain("bash crates/extension-contract/repository-lab/run.sh serve");
  expect(panel.querySelector("input, textarea")).toBeNull();
  expect(host.querySelector(".ec-picker")).toBeNull();
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_repository_status"]]);
  const proof = repositoryResponse(8);
  click(panel, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  const file = host.querySelector(".ec-file")!;
  expect(file.textContent).toContain("Local test repository");
  expect(file.textContent).toContain("Installed packages stay on this computer when the test server stops.");
  expect(file.textContent).toContain("Edition 8");
  expect(file.textContent).toContain(publisherKey);
  type("orbit.sample");
  window.dispatchEvent(new Event("focus"));
  manageTab().click();
  filter("providers").click();
  filter("catalog").click();
  expect(ipc.invoke.mock.calls).toEqual([
    ["extension_packages_list"], ["extension_repository_status"], ["extension_repository_preview"], ["extension_signed_catalog_preview", proof],
  ]);
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Local test repository"));
  expect(dialog().textContent).toContain("Zerus will check the repository again");
  expect(dialog().textContent).toContain("Installed packages stay on this computer when the test server stops.");
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(listing().textContent).toContain("Installed, disabled"));
  expect(writes).toStrictEqual([{
    action: "install", id: external.manifest.id, digest: external.digest, text: JSON.stringify(external.manifest),
    proof: { ...proof, repository: true, repositorySource: fingerprint, repositorySaved: false }, revision: 1,
  }]);
  click(listing(), "Review and enable…");
  click(dialog(), "Enable");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes[1]).toStrictEqual({ action: "enable", id: external.manifest.id, current: external.digest, revision: 2 });
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_repository_preview")).toHaveLength(1);
});

it("refreshes only on click and immediately removes offers and notices if delegation is revoked", async () => {
  const current = sample("0.8.0");
  const writes = await mount([{ ...current, source: "local", enabled: true, previous: null, publisherKey, publisherSequence: 6 }]);
  const file = { ...catalog, withdrawn: [
    { id: current.manifest.id, version: current.manifest.version, digest: current.digest },
  ] };
  await enterRepository();
  repositoryResponse(7, file);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  type("orbit.sample");
  repositoryResponse(8, file);
  click(host, "Refresh repository");
  expect(listing()).toBeNull();
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.textContent).toContain("Edition 8"));
  expect(host.querySelector(".ec-withdrawals [data-match=current]")).toBeTruthy();
  let reject!: (reason: unknown) => void;
  ipc.invoke.mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }));
  click(host, "Refresh repository");
  expect(host.querySelector(".ec-withdrawals")).toBeNull();
  expect(listing()).toBeNull();
  expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(true);
  reject("delegation");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent)
    .toContain("no longer authorizes"));
  expect(host.querySelector(".ec-file")).toBeNull();
  manageTab().click();
  filter("packages").click();
  expect(host.querySelector(".pkg-installed .ec-warning")).toBeNull();
  expect(packages.snapshot()?.packages[0].enabled).toBe(true);
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_repository_status", "extension_repository_preview", "extension_signed_catalog_preview",
    "extension_repository_preview", "extension_signed_catalog_preview", "extension_repository_preview",
  ]);
  expect(writes).toEqual([]);
});

it("discards a rejected repository confirmation and requires a fresh review without replaying the change", async () => {
  const writes = await mount();
  await enterRepository();
  repositoryResponse(4);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  click(listing(), "Review installation…");
  await vi.waitFor(() => expect(dialog()).toBeTruthy());
  ipc.invoke.mockRejectedValueOnce("repository");
  click(dialog(), "Install");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent)
    .toContain("The repository changed or could not be verified."));
  expect(dialog()).toBeNull();
  expect(listing()).toBeNull();
  expect(packages.snapshot()?.packages).toEqual([]);
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_repository_status", "extension_repository_preview", "extension_signed_catalog_preview",
    "extension_package_preview", "extension_package_change",
  ]);
  expect(writes).toEqual([]);
});

it("drops a cancelled repository response before signature review and ignores a late preview after leaving", async () => {
  const writes = await mount();
  await enterRepository();
  const { text, response } = numbered(4);
  let deliver!: (source: object) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { deliver = done; }));
  click(host, "Open repository");
  click(host.querySelector(".ec-repository")!, "Cancel");
  await enterRepository();
  deliver({ text, publicKey: publisherKey, source: fingerprint, revision, saved: false });
  await new Promise(done => setTimeout(done, 0));
  expect(ipc.invoke).toHaveBeenCalledTimes(4);
  let finish!: (value: object) => void;
  ipc.invoke.mockResolvedValueOnce({ text, publicKey: publisherKey, source: fingerprint, revision, saved: false }).mockReturnValueOnce(new Promise(done => { finish = done; }));
  click(host, "Open repository");
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledTimes(6));
  manageTab().click();
  filter("providers").click();
  filter("catalog").click();
  finish(response);
  await new Promise(done => setTimeout(done, 0));
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(host.querySelector(".ec-repository")).toBeNull();
  expect(host.querySelector(".ec-picker")).toBeTruthy();
  expect(writes).toEqual([]);
});

it("invalidates an in-flight package preview and binds an update to the refreshed repository edition", async () => {
  const current = sample("0.8.0");
  const writes = await mount([{ ...current, source: "local", enabled: true, previous: null, publisherKey, publisherSequence: 6 }]);
  await enterRepository();
  repositoryResponse(7);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  let deliver!: (pkg: typeof external) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(done => { deliver = done; }));
  click(listing(), "Review update…");
  const proof = repositoryResponse(8);
  click(host, "Refresh repository");
  deliver(external);
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.textContent).toContain("Edition 8"));
  expect(dialog()).toBeNull();
  click(listing(), "Review update…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Edition 8"));
  expect(writes).toEqual([]);
  click(dialog(), "Update");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes).toStrictEqual([{
    action: "update", current: current.digest, id: external.manifest.id, digest: external.digest,
    text: JSON.stringify(external.manifest), proof: { ...proof, repository: true, repositorySource: fingerprint, repositorySaved: false }, revision: 1,
  }]);
});

it("saves a withdrawal-only edition explicitly and reviews a withdrawn version even after closing the file", async () => {
  const current = sample("0.3.0");
  const writes = await mount([{ ...current, previous: null, enabled: false, source: "local", publisherKey, publisherSequence: 4 }]);
  const id = current.manifest.id;
  const file = { ...catalog, packages: [], withdrawn: [{ id, version: current.manifest.version, digest: current.digest }] };
  filter("catalog").click();
  field(signedPicker(), publisherKey);
  const { text, response } = numbered(5, file);
  ipc.invoke.mockResolvedValueOnce(response);
  paste(text);
  await vi.waitFor(() => expect(host.querySelector(".ec-withdrawals [data-match=current]")).toBeTruthy());
  expect(host.querySelector(".ec-withdrawals [role=alert]")).toBeNull();
  expect(writes).toEqual([]);
  click(host, "Save warning");
  await vi.waitFor(() => expect(host.querySelector(".ec-withdrawals")?.textContent).toContain("Saved on this device"));
  expect(writes).toStrictEqual([{ action: "remember", revision: 1, id, current: current.digest,
    digest: current.digest, proof: { text, publicKey: publisherKey } }]);
  click(host, "Close catalog");
  manageTab().click();
  filter("packages").click();
  expect(host.querySelector(".pkg-installed .ec-warning")?.textContent).toContain("withdrew version 0.3.0 in edition 5");
  click(host, "Review and enable…");
  expect(dialog().textContent).toContain("withdrew version 0.3.0 in edition 5");
  click(dialog(), "Cancel");
  expect(writes).toHaveLength(1);
  expect(packages.snapshot()?.packages[0]).toMatchObject({ enabled: false, publisherSequence: 4 });
});

it("warns before rolling back a saved withdrawal without an open catalog", async () => {
  const current = sample("0.3.0"), previous = sample("0.2.0");
  const writes = await mount([{ ...current, previous, enabled: true, source: "local", publisherKey,
    publisherSequence: 5, advisories: [{ digest: previous.digest, sequence: 5 }] }]);
  filter("packages").click();
  expect(host.querySelector(".pkg-installed .ec-warning")?.textContent).toContain("withdrew rollback copy 0.2.0");
  click(host, "Roll back…");
  expect(dialog().textContent).toContain("withdrew version 0.2.0 in edition 5");
  click(dialog(), "Cancel");
  expect(writes).toEqual([]);
});

it("drops a stale repository preview when saving its warning fails verification", async () => {
  const copy = sample("0.8.0");
  const writes = await mount([{ ...copy, source: "local", enabled: true, previous: null, publisherKey, publisherSequence: 6 }]);
  await enterRepository();
  const proof = repositoryResponse(7, { ...catalog, withdrawn: [
    { id: copy.manifest.id, version: copy.manifest.version, digest: copy.digest },
  ] });
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-withdrawals [role=alert]")).toBeNull();
  ipc.invoke.mockRejectedValueOnce("repository");
  click(host, "Save warning");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent)
    .toContain("The repository changed or could not be verified."));
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_change", { change: {
    action: "remember", id: copy.manifest.id, revision: 1, current: copy.digest, digest: copy.digest,
    proof: { ...proof, repository: true, repositorySource: fingerprint, repositorySaved: false },
  } });
  expect(listing()).toBeNull();
  expect(host.querySelector(".ec-withdrawals")).toBeNull();
  expect(writes).toEqual([]);
});
