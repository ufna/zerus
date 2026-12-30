// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import exampleText from "../../../extensions/examples/catalogs/kiln.json?raw";
import * as bridge from "../../../bridge";
import * as i18n from "../../../i18n";
import ru from "../../../i18n.ru.json";
import { extensionIds } from "../../../extensions/registry";
import { extensionCatalog, type CatalogPackage } from "../../../extensions/extensionCatalog";
import { packages, type InstalledPackage, type PackageChange, type PackagePreview, type PackageSnapshot } from "../../../extensions/packages";
import { bus } from "../../../store/notices";
import { settingsReady, setSetting } from "../../../store/settings";
import { ExtensionsSection } from "./Extensions";
import { SECTIONS } from "./sections";

const ipc = vi.hoisted(() => ({
  providers: vi.fn().mockResolvedValue({ available: true, providers: [] }),
  online: vi.fn(), invoke: vi.fn(), listen: vi.fn(), unsubscribe: vi.fn(), platform: "linux",
}));
vi.mock("../../../store/shortcuts", async original => ({
  ...await original<object>(), get platform() { return ipc.platform; },
}));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: (cmd: string, ...args: unknown[]) =>
  cmd === "local_provider" ? ipc.providers(...args) :
    cmd.startsWith("extension_source_") ? ipc.online(cmd, ...args) : ipc.invoke(cmd, ...args) }));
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
const card = (id: string) => host.querySelector<HTMLElement>('[data-kind][data-setting="catalog-' + id + '"]')!;
const listing = () => host.querySelector<HTMLElement>('[data-file-package="orbit.sample"]')!;
const dialog = () => document.querySelector<HTMLDialogElement>("dialog[open]")!;
const search = () => host.querySelector<HTMLInputElement>(".extension-tools input")!;
function more(value: string) {
  host.querySelector<HTMLButtonElement>(".extension-more")!.click();
  return host.querySelector<HTMLButtonElement>('[role=option][data-value="' + value + '"]')!;
}
const bundled = extensionCatalog.filter(item => item.kind === "package");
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

let reveal: (anchor: string) => void;
const link = (id: string) => "install-" + id + "@" + entry(id).reference.digest;

async function mount(initial: InstalledPackage[] = [], incidents?: PackageSnapshot["incidents"], anchor?: string) {
  await settingsReady;
  vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  let snapshot: PackageSnapshot = { packages: initial, revision: 1, ...(incidents && { incidents }) };
  const writes: PackageChange[] = [];
  ipc.listen.mockResolvedValue(ipc.unsubscribe);
  ipc.online.mockReset().mockResolvedValue({ config: null, saved: null, checked: null, issue: null, cached: false });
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
  const [destination, next] = createSignal(anchor ? { anchor } : undefined);
  reveal = anchor => next({ anchor });
  dispose = render(() => createComponent(ExtensionsSection, { get reveal() { return destination(); } }), host);
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  expect(ipc.providers).toHaveBeenCalledExactlyOnceWith({ request: { op: "list" } });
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

it("keeps only installed extensions and the catalog at the top level, with local profiles in More", async () => {
  const writes = await mount();
  const tabs = [...host.querySelectorAll<HTMLButtonElement>(".extension-areas button")];
  expect(tabs.map(tab => tab.dataset.area ?? tab.dataset.filter))
    .toEqual(["manage", "catalog"]);
  const anchors = SECTIONS.find(section => section.id === "extensions")!.topics.map(topic => topic.anchor);
  expect(anchors).not.toContain("extension-fleet");
  expect(anchors).toContain("extension-profiles");
  expect(host.querySelector(".extension-diagnostics, .extension-order, .pc-developers, .ec-import")).toBeNull();
  expect(host.textContent).not.toContain("Import JSON…");
  expect(host.textContent).not.toContain("Profiles…");
  more("profiles").click();
  expect(dialog().querySelector("h2")?.textContent).toBe("Extension profiles");
  expect(dialog().textContent).toContain("Save current");
  expect(writes).toEqual([]);
});

it("separates management from browsing and keeps developer tools and file actions opt-in", async () => {
  const writes = await mount();
  const categories = host.querySelector<HTMLElement>(".extension-filters")!;
  expect(manageTab().getAttribute("aria-pressed")).toBe("true");
  expect(categories.hidden).toBe(false);
  filter("catalog").click();
  expect(categories.hidden).toBe(true);
  expect(host.querySelector(".pc-developers, .ec-import, [data-kind=kit]")).toBeNull();
  expect(host.querySelectorAll(".ec-card")).toHaveLength(bundled.length);
  expect([...host.querySelectorAll("button")].some(b => b.textContent === "Compare")).toBe(false);
  more("developer").click();
  const importer = host.querySelector<HTMLDetailsElement>(".ec-import")!;
  const developer = host.querySelector<HTMLDetailsElement>(".pc-developers")!;
  const grid = host.querySelector(".extension-catalog > .ec-grid")!;
  expect(grid.nextElementSibling).toBe(developer);
  expect(developer.open).toBe(false);
  expect(importer.open).toBe(false);
  expect(grid.querySelectorAll("article")).toHaveLength(extensionCatalog.length);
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

it("returns from the update count to the same installed filter in one step", async () => {
  const item = installed("studio.inspector");
  const writes = await mount([{ ...item, manifest: { ...item.manifest, version: "0.0.1" }, digest: "ab".repeat(32) }]);
  filter("providers").click();
  const action = host.querySelector<HTMLButtonElement>(".extension-actions .extension-update-link")!;
  expect(action.querySelector("span")?.textContent).toBe("1");
  action.click();
  expect(host.querySelector(".eu-panel")).toBeTruthy();
  expect(manageTab().getAttribute("aria-pressed")).toBe("true");
  click(host, "Back to My extensions");
  expect(filter("providers").getAttribute("aria-pressed")).toBe("true");
  expect(host.querySelector(".adapter-row")).toBeTruthy();
  expect(host.querySelector(".eu-panel")).toBeNull();
  expect(writes).toEqual([]);
});

it("offers catalog matches from an empty category and identifies examples separately from publishers", async () => {
  const writes = await mount();
  filter("providers").click();
  type("kiln.batch-watch");
  expect(host.querySelector(".ec-matches")?.textContent).toContain("No matches in this view.");
  click(host, "View catalog matches (1)");
  expect(card("kiln.batch-watch").querySelector(".ec-byline")?.textContent).toContain("Publisher kiln");
  expect(card("kiln.batch-watch").querySelector(".ec-placements")?.textContent).toContain("Session side panel");
  type("");
  expect(host.querySelector(".ec-card")).toBe(card("kiln.batch-watch"));
  expect(card("studio.groups").querySelector(".ec-byline")?.textContent).toContain("Bundled example");
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
});

it("opens only the linked listing on start, checks its manifest once and waits for confirmation", async () => {
  const id = "kiln.batch-watch";
  const writes = await mount([], undefined, link(id));
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(entry(id).reference.digest));
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  expect(card(id)).toBeTruthy();
  expect(writes).toEqual([]);
  reveal(link("kiln.shift-handoff"));
  expect(dialog().textContent).toContain(entry(id).reference.digest);
  click(dialog(), "Cancel");
  await packages.refresh();
  expect(dialog()).toBeNull();
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_package_preview")).toHaveLength(1);
  click(host, "Back to Catalog");
  expect(host.querySelectorAll(".ec-card")).toHaveLength(bundled.length);
  expect(writes).toEqual([]);
});

it("opens an update review despite local filters, keeps installed copies disabled and never auto-enables", async () => {
  const id = "kiln.batch-watch", current = installed(id);
  const writes = await mount([{ ...current, manifest: { ...current.manifest, version: "0.9.9" }, digest: "ab".repeat(32) }]);
  filter("catalog").click();
  type("studio.groups");
  expect(card(id)).toBeNull();
  reveal(link(id));
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(entry(id).reference.digest));
  expect(writes).toEqual([]);
  click(dialog(), "Update");
  await vi.waitFor(() => expect(dialog()).toBeNull());
  expect(writes).toHaveLength(1);
  expect(writes[0]).toMatchObject({ action: "update", current: "ab".repeat(32), digest: current.digest });
  reveal(link(id));
  await Promise.resolve();
  expect(dialog()).toBeNull();
  expect(card(id).textContent).toContain("Installed, disabled");
  expect(writes).toHaveLength(1);
});

it("refuses unknown, modified and example links without offering another package", async () => {
  const writes = await mount();
  const exact = link("kiln.batch-watch");
  for (const anchor of [link("studio.groups"), exact + "x", exact.replace("kiln.batch-watch", "orbit.local"),
    "install-kiln.batch-watch@" + "0".repeat(64), "install-"]) {
    reveal(anchor);
    expect(host.querySelector(".ec-linked [role=alert]")?.textContent).toContain("Update Zerus");
    expect(host.querySelector(".ec-card")).toBeNull();
    expect(dialog()).toBeNull();
  }
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
  expect(writes).toEqual([]);
});

it("isolates linked reviews from a matching file and restores the local file on Back", async () => {
  const writes = await mount();
  more("developer").click();
  ipc.invoke.mockResolvedValueOnce(JSON.parse(exampleText));
  click(host, "Open example catalog");
  await vi.waitFor(() => expect(host.querySelector(".ec-file")).toBeTruthy());
  const id = "kiln.batch-watch";
  expect(card(id)).toBeNull();
  reveal(link(id));
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Included with Zerus"));
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(host.querySelectorAll(".ec-card")).toHaveLength(1);
  click(dialog(), "Cancel");
  click(host, "Back to Catalog");
  expect(host.querySelector(".ec-file")).toBeTruthy();
  expect(writes).toEqual([]);
});

it("discards a late linked preview and blocks a mismatched native result", async () => {
  const writes = await mount();
  let finish!: (value: PackagePreview) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<PackagePreview>(resolve => { finish = resolve; }));
  reveal(link("kiln.batch-watch"));
  await vi.waitFor(() => expect(card("kiln.batch-watch").textContent).toContain("Checking…"));
  ipc.invoke.mockResolvedValueOnce(batchWatch);
  reveal(link("kiln.fleet-pulse"));
  finish(batchWatch);
  await vi.waitFor(() => expect(card("kiln.fleet-pulse").textContent).toContain("Could not verify"));
  expect(dialog()).toBeNull();
  expect(writes).toEqual([]);
});

it.each(["kiln.batch-watch", "kiln.fleet-pulse", "kiln.shift-handoff"])(
  "discloses offline publisher metadata and reviews %s without preinstalling it", async id => {
    const writes = await mount();
    filter("catalog").click();
    const listing = card(id);
    const details = listing.querySelector("details")!;
    const metadata = entry(id).official!;
    expect(details.open).toBe(false);
    details.querySelector("summary")!.click();
    expect(details.textContent).toContain(metadata.namespace);
    expect(details.textContent).toContain(metadata.license);
    expect(details.textContent).toContain(metadata.dataUse);
    expect(details.textContent).toContain(metadata.support);
    expect(details.querySelector("a")).toBeNull();
    expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
    click(listing, "Review installation…");
    await vi.waitFor(() => expect(dialog()?.textContent).toContain(entry(id).reference.digest));
    const source = dialog().querySelector(".pkg-origin")!;
    expect(source.textContent).toContain("Included with Zerus");
    for (const value of Object.values(metadata)) expect(source.textContent).toContain(value);
    expect(source.textContent).not.toContain("Zerus contributors");
    expect(source.textContent).not.toContain("Example");
    expect(source.querySelector("a")).toBeNull();
    click(dialog(), "Cancel");
    expect(writes).toEqual([]);
  },
);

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
    expect(host.querySelector(".ec-import")).toBeNull();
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
  expect(host.querySelector(".ec-import")).toBeNull();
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
  expect(count("all")).toBe(count("providers") + extensionIds.length);
  expect(count("packages")).toBe(0);
  expect(count("catalog")).toBe(bundled.length);
  type("studio.fleet-review");
  expect(count("all")).toBe(0);
  expect(host.querySelector(".catalog-empty")).toBeNull();
  host.querySelector<HTMLButtonElement>(".ec-discover")!.click();
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(1);
  search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(document.activeElement).toBe(card("studio.fleet-review"));
  expect(document.activeElement?.getAttribute("aria-label")).toBe("Fleet review");
  type("session.progress.render/1");
  expect(count("catalog")).toBe(3);
  expect(card("studio-kit")).toBeNull();
  expect(card("kiln.shift-handoff")).toBeTruthy();
  expect(card("studio.inspector").textContent).toContain("Show plan progress");
  expect(card("studio.inspector").textContent).toContain(entry("studio.inspector").reference.digest);
  type("missing-in-catalog");
  click(host, "Clear filters");
  expect(filter("catalog").getAttribute("aria-pressed")).toBe("true");
  expect(host.querySelectorAll("article.ec-card")).toHaveLength(bundled.length);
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
  more("developer").click();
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
    { slot: "workspace.page/1", minor: 0,
      queries: [{ query: "board.tasks/1", since: 0, permission: "board.tasks.render/1" }] },
    { slot: "session.tab/1", minor: 0,
      queries: [{ query: "board.assigned/1", since: 0, permission: "board.assigned.render/1" }] },
    { slot: "session.widget/1", minor: 0,
      queries: [{ query: "activity.counts/1", since: 0, permission: "activity.counts.render/1" }] },
  ]);
  click(details, "Retry");
  await vi.waitFor(() => expect(details.querySelectorAll(".pc-slot")).toHaveLength(6));
  expect(details.textContent).toContain("Count sessions across all computers in this window.");
  expect([...details.querySelectorAll(".pc-slot")].map(slot => slot.getAttribute("aria-label"))).toEqual([
    "Overview metrics", "Session views", "Session side panel", "Workspace pages", "Session tabs", "Session widgets",
  ]);
  expect([...details.querySelectorAll(".pc-version")].map(badge => badge.getAttribute("title"))).toEqual([
    "Available here 1.0", "Available here 1.0", "Available here 1.3", "Available here 1.0", "Available here 1.0",
    "Available here 1.0",
  ]);
  expect(details.querySelector("[role=alert]")).toBeNull();
  expect([...details.querySelectorAll("li")].map(el => [...el.children].map(c => c.textContent))).toEqual([
    ["All sessions", "since 1.0"], ["Background sessions", "since 1.0"],
    ["Activity groups", "since 1.2"], ["Tool failure rate", "since 1.3"], ["Activity breakdown", "since 1.1"],
    ["Local task board", "since 1.0"], ["Linked board tasks", "since 1.0"], ["Activity counts", "since 1.0"],
  ]);
  expect(details.textContent).not.toContain("/1");
  const technical = details.querySelector<HTMLDetailsElement>("details")!;
  expect(technical.textContent).toContain("Technical identifiers");
  technical.open = true;
  technical.dispatchEvent(new Event("toggle"));
  expect(details.textContent).toContain("session.inspector/1");
  expect(details.textContent).toContain("activity.groups/1");
  expect(details.textContent).toContain("session.widget/1");
  expect(details.textContent).toContain("activity.counts/1");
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
  more("developer").click();
  const manifest = { ...external.manifest, id: "orbit.sam", requires: { ...external.manifest.requires,
    minimum: [{ slot: "session.inspector/1", minor: 3 }] } };
  const digest = createHash("sha256").update(JSON.stringify(manifest)).digest("hex");
  const text = JSON.stringify({ ...catalog, packages: [{ manifest, digest }, external] });
  const skipped = { id: manifest.id, version: manifest.version, digest, slot: "session.inspector/1", required: 3, supported: 2 };
  ipc.invoke.mockResolvedValueOnce({ ...catalog, unavailable: [skipped] });
  paste(text);
  const unavailable = () => host.querySelector<HTMLElement>('[data-incompatible-package="orbit.sam"]')!;
  await vi.waitFor(() => expect(unavailable()).toBeTruthy());
  expect(count("catalog")).toBe(extensionCatalog.length + 2);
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
  more("developer").click();
  type(" STUDIO.INSPECTOR ");
  expect(count("catalog")).toBe(2);
  expect(card(id)).toBeTruthy();
  expect(card("studio-kit")).toBeTruthy();
  type("session.inspector/1");
  expect(count("catalog")).toBe(6);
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
  more("developer").click();
  const id = "studio.inspector";
  click(card(id), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("Install"));
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(card(id).textContent).toContain("Installed, disabled"));
  expect(count("packages")).toBe(1);
  expect(count("all")).toBe(count("providers") + extensionIds.length + 1);
  expect(count("catalog")).toBe(extensionCatalog.length);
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
  more("developer").click();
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
  more("developer").click();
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
  expect(card(batchWatch.manifest.id)).toBeNull();
  expect(panel.querySelector('[data-setting="catalog-kiln.batch-watch"]')).toBeTruthy();
  more("import").click();
  await Promise.resolve();
  expect(host.querySelector<HTMLDetailsElement>(".ec-import")?.open).toBe(true);
  expect(host.querySelector(".ec-file")).toBe(panel);
  click(host, "Close catalog");
  expect(card(batchWatch.manifest.id)).toBeTruthy();
  await Promise.resolve();
  expect(document.activeElement).toBe(host.querySelector(".ec-import > summary"));
  ipc.invoke.mockResolvedValueOnce(JSON.parse(exampleText));
  paste(exampleText);
  await vi.waitFor(() => expect(host.querySelector(".ec-file")?.getAttribute("aria-label")).toBe("Catalog from file"));
  expect(host.querySelector(".ec-file")!.textContent).not.toContain("Batch Watch");
  expect(host.querySelector(".ec-file")!.textContent).not.toContain("Verified against this build");
  type(entry(batchWatch.manifest.id).description);
  expect(host.querySelector('[data-file-package="kiln.batch-watch"]')).toBeNull();
  expect(card(batchWatch.manifest.id)).toBeTruthy();
  expect(ipc.invoke.mock.calls.some(([name]) => name === "extension_release_catalog_preview")).toBe(false);
  expect(writes).toEqual([]);
});

it.each(["signed", "different"])("keeps a %s offer alongside the offline catalog entry for the same ID", async kind => {
  const writes = await mount();
  more("import").click();
  await Promise.resolve();
  const file = JSON.parse(exampleText);
  if (kind === "signed") field(signedPicker(), publisherKey);
  else {
    file.packages[0].manifest.version = "1.2.0";
    file.packages[0].digest = "ca".repeat(32);
  }
  ipc.invoke.mockResolvedValueOnce(file);
  paste(kind === "signed" ? signed(file) : JSON.stringify(file));
  await vi.waitFor(() => expect(host.querySelector('[data-file-package="kiln.batch-watch"]')).toBeTruthy());
  expect(card(batchWatch.manifest.id).textContent).toContain(batchWatch.digest);
  expect(host.querySelector(".ec-withdrawals")?.textContent).toContain("1.0.0");
  expect(writes).toEqual([]);
});

it("fetches only on explicit GitHub choice, shows the build pins and requires a separate unsigned install", async () => {
  const writes = await mount();
  more("developer").click();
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
  expect(card(batchWatch.manifest.id)).toBeNull();
  expect(panel.querySelector(".ec-withdrawals")?.textContent).toContain("1.0.0");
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
  more("developer").click();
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
  more("developer").click();
  let finish!: (result: typeof release) => void;
  ipc.invoke.mockReturnValueOnce(new Promise<typeof release>(resolve => { finish = resolve; }));
  const button = [...host.querySelectorAll(".ec-example button")].find(node => node.textContent === "Open from GitHub") as HTMLButtonElement;
  button.click();
  button.click();
  expect([...host.querySelectorAll<HTMLButtonElement>(".ec-picker button")].every(node => node.disabled)).toBe(true);
  manageTab().click();
  filter("providers").click();
  more("developer").click();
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
  more("developer").click();
  const raw = JSON.stringify(catalog, null, 2);
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(raw);
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(host.querySelector(".ec-file")!.textContent).toContain("Publisher unverified");
  expect(listing().querySelector("h4")!.textContent).toBe("orbit.sample");
  expect(listing().textContent).toContain(external.digest);
  expect(count("catalog")).toBe(extensionCatalog.length + 1);
  expect(count("packages")).toBe(0);
  expect(count("all")).toBe(count("providers") + extensionIds.length);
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
  more("developer").click();
  const withdrawn = [current, previous, absent].map(({ manifest, digest }) =>
    ({ id: manifest.id, version: manifest.version, digest }));
  const file = { ...catalog, packages: [], withdrawn };
  ipc.invoke.mockResolvedValueOnce(file);
  choose(new File([JSON.stringify(file)], "withdrawals.json"));
  const matches = () => [...host.querySelectorAll<HTMLElement>(".ec-withdrawals [data-match]")];
  await vi.waitFor(() => expect(matches().map(el => el.dataset.match)).toEqual(["current", "previous", "absent"]));
  expect(count("catalog")).toBe(extensionCatalog.length);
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
  more("developer").click();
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
  more("developer").click();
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
  expect(count("catalog")).toBe(extensionCatalog.length);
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  await vi.waitFor(() => expect(document.activeElement).toBe(filter("catalog")));
  expect(count("catalog")).toBe(0);
  expect(host.querySelector(".catalog-empty")).toBeTruthy();
  expect(search().value).toBe(external.manifest.id);
  more("import").click();
  await Promise.resolve();
  const importer = host.querySelector<HTMLDetailsElement>(".ec-import")!;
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
  more("developer").click();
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
  more("packages").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
      more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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
  more("developer").click();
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

it("shows the reviewed publisher directory separately from personal installs and the open catalog", async () => {
  const writes = await mount();
  const registry = await import("../../../extensions/publisherDirectory");
  const original = registry.publisherDirectory().find(p => p.namespace === "kiln")!;
  const release = original.releases.find(r => r.catalogVersion === "1.0.0")!;
  vi.spyOn(registry, "publisherDirectory").mockReturnValue([{ ...original, status: "active", releases: [release] }]);
  const open = vi.spyOn(bridge, "sessionFileExternal").mockResolvedValue();
  expect(host.querySelector(".ep-directory")).toBeNull();
  type("provider");
  more("publishers").click();
  await vi.waitFor(() => expect(host.querySelector(".ep-publisher")).toBeTruthy());
  expect(search().value).toBe("");
  expect(host.querySelector(".extension-filters[hidden]")).toBeTruthy();
  expect(host.querySelector(".catalog-empty, .extension-catalog, .extension-card")).toBeNull();
  const directory = host.querySelector<HTMLElement>(".ep-directory")!;
  type("kiln.fleet-pulse");
  expect(directory.querySelector("details[open] > summary")?.textContent).toContain("kiln");
  expect(directory.querySelector(".ep-status")?.textContent).toBe("Accepting submissions");
  expect(directory.textContent).toContain("kiln.fleet-pulse");
  expect(directory.textContent).toContain("kiln.batch-watch");
  expect(directory.querySelector(".ep-retired")?.textContent).toContain("1.0.0");
  expect(directory.textContent).toContain("overview.active.read/1");
  expect(open).not.toHaveBeenCalled();
  search().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(document.activeElement).toBe(directory.querySelector(".ep-publisher > summary"));
  click(directory, "Review queue");
  expect(open).toHaveBeenLastCalledWith("https://github.com/ufna/zerus-extensions/pulls");
  click(directory, "View record on GitHub");
  expect(open).toHaveBeenLastCalledWith("https://github.com/ufna/zerus/blob/main/catalog/kiln/releases/1.0.0/review.json");
  open.mockRejectedValueOnce(new Error("offline"));
  click(directory, "Current registry");
  expect(open).toHaveBeenLastCalledWith("https://github.com/ufna/zerus-extensions/blob/main/catalog/publishers.json");
  await vi.waitFor(() => expect(directory.querySelector("[role=alert]")?.textContent).toContain("Could not open GitHub"));
  type("not-a-registered-publisher");
  expect(directory.querySelector(".ep-empty")).toBeTruthy();
  expect(host.querySelector(".catalog-empty")).toBeNull();
  click(directory, "Clear search");
  expect(search().value).toBe("");
  manageTab().click();
  expect(search().value).toBe("provider");
  expect(host.querySelector(".ep-directory")).toBeNull();
  expect(writes).toEqual([]);
});

it("pages registered publishers and identifies a suspended publisher without a release", async () => {
  const writes = await mount();
  const registry = await import("../../../extensions/publisherDirectory");
  const publishers = Array.from({ length: 11 }, (_, i) => ({
    namespace: "demo-" + i, owner: "owner", ownerId: 100, status: "frozen" as const,
    maintainers: [], releases: [], events: [{ action: "freeze", subject: "owner", subjectId: 100,
      actor: "owner", evidence: "issue:42", reason: "Pending investigation", reviewers: ["helper"] }],
  }));
  vi.spyOn(registry, "publisherDirectory").mockReturnValue(publishers);
  const external = vi.spyOn(bridge, "sessionFileExternal").mockResolvedValue();
  more("publishers").click();
  await vi.waitFor(() => expect(host.querySelectorAll(".ep-publisher")).toHaveLength(10));
  expect(host.querySelector(".ep-body")).toBeNull();
  click(host, "Next");
  expect(host.querySelectorAll(".ep-publisher")).toHaveLength(1);
  host.querySelector<HTMLElement>(".ep-publisher > summary")!.click();
  await vi.waitFor(() => expect(host.querySelector(".ep-body")).toBeTruthy());
  const entry = host.querySelector<HTMLElement>(".ep-publisher")!;
  expect(entry.textContent).toContain("demo-10");
  expect(entry.textContent).toContain("No releases yet.");
  expect(entry.textContent).toContain("Suspended");
  expect(entry.querySelector(".ep-event")?.textContent).toContain("@owner (#100)");
  click(entry, "View supporting evidence");
  expect(external).toHaveBeenLastCalledWith("https://github.com/ufna/zerus/issues/42");
  expect(writes).toEqual([]);
});

const sourcesTab = () => more("sources");
const summary = () => host.querySelector<HTMLElement>(".es-repository")!;
const savedOrbit = { source: fingerprint, lastAccepted: 8, revision };
const offline = { port: null, saved: savedOrbit, publisherKey: null, matches: null, checked: null };
const managedPanel = () => host.querySelector<HTMLElement>(".ms-source")!;
const mirrorId = "aa".repeat(32);
const proofRevision = "bb".repeat(32);
const address = "https://mirror.example.org:443";

async function inspectManaged(namespace = "orbit", saved = savedOrbit) {
  const config = { namespace, publisherKey, address, mirrorId, matches: true, rootSha256: "cc".repeat(32),
    digest: "dd".repeat(32), sequence: 8, validUntil: Math.floor(Date.now() / 1000) + 3600 };
  ipc.online.mockResolvedValue({ config, saved, checked: null, issue: null, cached: true });
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: null });
  sourcesTab().click();
  await vi.waitFor(() => expect(managedPanel().textContent).toContain(address));
}

function managedResponse(file: object = catalog) {
  const { text, response } = numbered(9, file);
  const proof = { text, publicKey: publisherKey };
  ipc.online.mockResolvedValueOnce({ ...proof, source: fingerprint, saved: true, revision: proofRevision });
  ipc.invoke.mockResolvedValueOnce(response);
  return { ...proof, repository: true, repositorySource: fingerprint, repositorySaved: true,
    repositoryMirror: mirrorId, repositoryRevision: proofRevision };
}

it("opens only the selected HTTPS mirror and keeps its verified revision through installation", async () => {
  const writes = await mount();
  type("hidden-result");
  await inspectManaged("kiln");
  expect(ipc.online.mock.calls).toStrictEqual([["extension_source_status"]]);
  const proof = managedResponse(release.catalog);
  click(managedPanel(), "Open HTTPS catalog");
  const row = () => host.querySelector<HTMLElement>('[data-file-package="kiln.batch-watch"]')!;
  await vi.waitFor(() => expect(row()).toBeTruthy());
  expect(search().value).toBe("");
  expect(ipc.online.mock.calls[1]).toStrictEqual(["extension_source_open", { current: savedOrbit, mirrorId }]);
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_signed_catalog_preview", { text: proof.text, publicKey: publisherKey });
  const file = host.querySelector(".ec-file")!;
  expect(file.textContent).toContain(address);
  expect(file.textContent).toContain("Edition 9");
  expect(file.textContent).not.toContain("Local test repository");
  expect(file.textContent).not.toContain("Refresh repository");
  click(row(), "Review installation…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("HTTPS repository"));
  expect(dialog().textContent).toContain(fingerprint);
  expect(dialog().textContent).toContain(publisherKey);
  expect(dialog().textContent).not.toContain("test server");
  expect(writes).toEqual([]);
  click(dialog(), "Install");
  await vi.waitFor(() => expect(row().textContent).toContain("Installed, disabled"));
  expect(writes).toStrictEqual([{
    action: "install", id: batchWatch.manifest.id, digest: batchWatch.digest,
    text: JSON.stringify(batchWatch.manifest), proof, revision: 1,
  }]);
  expect(ipc.online).toHaveBeenCalledTimes(2);
});

it("drops HTTPS offers after a rejected update without falling back to the test repository or retrying", async () => {
  const current = sample("0.8.0");
  const writes = await mount([{ ...current, source: "local", enabled: true, previous: null, publisherKey, publisherSequence: 6 }]);
  await inspectManaged();
  const proof = managedResponse({ ...catalog, withdrawn: [
    { id: current.manifest.id, version: current.manifest.version, digest: current.digest },
  ] });
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  click(host, "Save warning");
  await vi.waitFor(() => expect(writes).toHaveLength(1));
  expect(writes[0]).toStrictEqual({ action: "remember", id: current.manifest.id, revision: 1,
    current: current.digest, digest: current.digest, proof });
  click(listing(), "Review update…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("HTTPS repository"));
  ipc.invoke.mockRejectedValueOnce("repository");
  click(dialog(), "Update");
  await vi.waitFor(() => expect(host.querySelector(".extension-catalog [role=alert]")?.textContent)
    .toContain("The repository changed or could not be verified."));
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_package_change", { change: {
    action: "update", current: current.digest, id: external.manifest.id, digest: external.digest,
    text: JSON.stringify(external.manifest), proof, revision: 2,
  } });
  expect(host.querySelector(".ec-file, .ec-repository, .ec-withdrawals")).toBeNull();
  expect(dialog()).toBeNull();
  expect(ipc.online).toHaveBeenCalledTimes(2);
  expect(writes).toHaveLength(1);
});

it("discards HTTPS offers on confirmed Forget even if the outcome is unknown", async () => {
  const writes = await mount();
  await inspectManaged();
  managedResponse();
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  const advanced = { ...savedOrbit, lastAccepted: 9 };
  await inspectManaged("orbit", advanced);
  click(managedPanel(), "Forget HTTPS source…");
  expect(host.textContent).toContain("Review catalog");
  ipc.online.mockRejectedValueOnce("busy");
  click(managedPanel(), "Forget HTTPS source");
  expect(host.textContent).not.toContain("Review catalog");
  await vi.waitFor(() => expect(managedPanel().querySelector("[role=alert]")?.textContent).toContain("in progress"));
  expect(ipc.online.mock.calls.slice(3)).toStrictEqual([
    ["extension_source_forget", { current: advanced }], ["extension_source_status"],
  ]);
  filter("catalog").click();
  expect(host.querySelector(".ec-file, .ec-repository")).toBeNull();
  expect(writes).toEqual([]);
});

it("discards a previously opened HTTPS catalog on learning that another window advanced the source", async () => {
  const writes = await mount();
  await inspectManaged();
  managedResponse();
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  await inspectManaged("orbit", { ...savedOrbit, lastAccepted: 10 });
  expect(host.textContent).not.toContain("Review catalog");
  filter("catalog").click();
  expect(host.querySelector(".ec-file")).toBeNull();
  expect(writes).toEqual([]);
});

it("rejects a mismatched publisher before signature preview and an older HTTPS edition before browsing", async () => {
  const writes = await mount();
  await inspectManaged();
  const { text, response } = numbered(7);
  const reviewed = { text, publicKey: publisherKey, source: fingerprint, saved: true, revision: proofRevision };
  ipc.online.mockResolvedValueOnce({ ...reviewed, publicKey: nextKey });
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(managedPanel().getAttribute("aria-busy")).toBe("false"));
  expect(managedPanel().querySelector("[role=alert]")?.textContent).toContain("did not match");
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_repository_details");
  ipc.online.mockResolvedValueOnce(reviewed);
  ipc.invoke.mockResolvedValueOnce(response);
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(managedPanel().getAttribute("aria-busy")).toBe("false"));
  expect(managedPanel().querySelector("[role=alert]")?.textContent).toContain("did not match");
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_signed_catalog_preview", { text, publicKey: publisherKey });
  expect(ipc.online.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_source_status", "extension_source_open", "extension_source_status", "extension_source_open", "extension_source_status",
  ]);
  filter("catalog").click();
  expect(host.querySelector(".ec-file, .ec-repository")).toBeNull();
  expect(writes).toEqual([]);
});

it("ignores a late HTTPS download and a late signature preview after leaving Sources", async () => {
  const writes = await mount();
  const { text, response } = numbered(9);
  const reviewed = { text, publicKey: publisherKey, source: fingerprint, saved: true, revision: proofRevision };
  await inspectManaged();
  let finish!: (value: object) => void;
  ipc.online.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click(managedPanel(), "Open HTTPS catalog");
  manageTab().click();
  finish(reviewed);
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(ipc.invoke).toHaveBeenLastCalledWith("extension_repository_details");
  await inspectManaged();
  ipc.online.mockResolvedValueOnce(reviewed);
  ipc.invoke.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenLastCalledWith("extension_signed_catalog_preview",
    { text, publicKey: publisherKey }));
  manageTab().click();
  finish(response);
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(manageTab().getAttribute("aria-pressed")).toBe("true");
  filter("catalog").click();
  expect(host.querySelector(".ec-file, .ec-repository")).toBeNull();
  expect(writes).toEqual([]);
});

it("reads source details only on demand and preserves open files and personal search across inspection", async () => {
  const writes = await mount();
  more("import").click();
  ipc.invoke.mockResolvedValueOnce(catalog);
  paste(JSON.stringify(catalog));
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  type("hidden-result");
  expect(listing()).toBeNull();
  expect(ipc.invoke.mock.calls.some(([cmd]) => cmd.startsWith("extension_repository"))).toBe(false);
  ipc.invoke.mockResolvedValueOnce(offline);
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain("Last accepted edition 8"));
  expect(summary().textContent).toContain("No local address available");
  expect(summary().textContent).toContain("No check time");
  expect(summary().textContent).toContain(fingerprint);
  expect(host.querySelector(".es-sources")?.textContent).toContain("Unsigned catalog");
  expect(host.querySelector(".catalog-empty")).toBeNull();
  expect(search()).toBeNull();
  filter("catalog").click();
  expect(search().value).toBe("hidden-result");
  expect(host.querySelector(".ec-file")).toBeTruthy();
  ipc.invoke.mockResolvedValueOnce(offline);
  sourcesTab().click();
  click(host, "Review catalog");
  expect(listing()).toBeTruthy();
  expect(search().value).toBe("");
  expect(ipc.invoke.mock.calls.slice(-2)).toStrictEqual([["extension_repository_details"], ["extension_repository_details"]]);
  await Promise.resolve();
  expect(document.activeElement).toBe(host.querySelector(".ec-file"));
  ipc.invoke.mockResolvedValueOnce(offline);
  sourcesTab().click();
  click(host, "Browse catalog");
  await Promise.resolve();
  expect(document.activeElement).toBe(host.querySelector(".ec-card[data-kind]"));
  expect(listing()).toBeTruthy();
  expect(writes).toEqual([]);
});

it("distinguishes a local address from availability and rechecks receipt expiry on wake", async () => {
  await mount();
  const now = Math.floor(Date.now() / 1000);
  const checked = { issuedAt: now - 60, expiresAt: now + 60, verifiedAt: now - 10, digest: "ab".repeat(32) };
  ipc.invoke.mockResolvedValueOnce({ ...offline, checked, port: 18080, matches: true, publisherKey });
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain("127.0.0.1:18080"));
  expect(summary().textContent).toContain("Last successful check");
  expect(summary().textContent).toContain(checked.digest);
  expect(summary().textContent).toContain(publisherKey);
  expect(summary().textContent).not.toContain("expired");
  const clock = vi.spyOn(Date, "now").mockReturnValue(checked.expiresAt * 1000);
  window.dispatchEvent(new Event("focus"));
  expect(summary().textContent).toContain("edition has expired");
  clock.mockReturnValue((checked.verifiedAt - 1) * 1000);
  document.dispatchEvent(new Event("visibilitychange"));
  expect(summary().textContent).toContain("computer clock");
  clock.mockRestore();
  ipc.invoke.mockResolvedValueOnce({ ...offline, port: 15432, matches: false });
  click(summary(), "Reload local details");
  await vi.waitFor(() => expect(summary().textContent).toContain("different source"));
  expect(summary().textContent).not.toContain(publisherKey);
  expect(summary().textContent).not.toContain(checked.digest);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"], ["extension_repository_details"], ["extension_repository_details"]]);
});

it("does not mistake storage failure for first use or open a repository before a deliberate request", async () => {
  const writes = await mount();
  type("no matches");
  ipc.invoke.mockRejectedValueOnce("storage");
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().querySelector("[role=alert]")).toBeTruthy());
  expect(summary().textContent).not.toContain("No saved source");
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: null });
  click(summary(), "Reload local details");
  await vi.waitFor(() => expect(summary().textContent).toContain("No saved source"));
  click(summary(), "Set up test repository…");
  await vi.waitFor(() => expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(false));
  expect(ipc.invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    "extension_packages_list", "extension_repository_details", "extension_repository_details", "extension_repository_status",
  ]);
  repositoryResponse(8);
  click(host, "Open repository");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  expect(filter("catalog").getAttribute("aria-pressed")).toBe("true");
  expect(search().value).toBe("");
  expect(host.querySelector(".ec-file")?.textContent).toContain("Remember source…");
  expect(writes).toEqual([]);
});

it("keeps a refusal only for the matching checkpoint and never retries the network check", async () => {
  await mount();
  ipc.invoke.mockResolvedValueOnce(offline).mockResolvedValueOnce(savedOrbit);
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain(fingerprint));
  click(summary(), "Manage source…");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository")?.textContent).toContain(fingerprint));
  const revoked = { ...savedOrbit, revision: "af".repeat(32) };
  expect(document.activeElement).toBe(host.querySelector(".ec-repository h4"));
  ipc.invoke.mockRejectedValueOnce("delegation").mockResolvedValueOnce(revoked);
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("no longer authorizes"));
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: revoked });
  click(host, "Back to sources");
  await vi.waitFor(() => expect(summary().textContent).toContain("no longer authorizes"));
  expect(document.activeElement).toBe(host.querySelector(".es-sources h3"));
  ipc.invoke.mockResolvedValueOnce(offline);
  click(summary(), "Reload local details");
  await vi.waitFor(() => expect(summary().textContent).toContain(fingerprint));
  expect(summary().textContent).not.toContain("no longer authorizes");
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_repository_preview")).toHaveLength(1);
});

it("does not reopen a pending repository after leaving Sources", async () => {
  await mount();
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: null });
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain("No saved source"));
  click(summary(), "Set up test repository…");
  await vi.waitFor(() => expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(false));
  let finish!: (value: object) => void;
  ipc.invoke.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  click(host, "Open repository");
  manageTab().click();
  finish({ text: numbered(8).text, publicKey: publisherKey, source: fingerprint, revision, saved: false });
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(manageTab().getAttribute("aria-pressed")).toBe("true");
  expect(ipc.invoke.mock.calls.at(-1)).toEqual(["extension_repository_preview"]);
  filter("catalog").click();
  expect(host.querySelector(".ec-file, .ec-repository")).toBeNull();
});

it("opens the file picker from Sources on Windows without offering a local test server", async () => {
  ipc.platform = "windows";
  await mount();
  sourcesTab().click();
  expect(summary()).toBeNull();
  click(host, "Import…");
  await Promise.resolve();
  expect(host.querySelector<HTMLDetailsElement>(".ec-import")?.open).toBe(true);
  expect(ipc.invoke.mock.calls).toEqual([["extension_packages_list"]]);
});

it("does not attribute a failed refresh or its Forget action to a replacement source", async () => {
  await mount();
  ipc.invoke.mockResolvedValueOnce(savedOrbit);
  await enterRepository();
  const replacement = { ...savedOrbit, source: "fc".repeat(32), revision: "fd".repeat(32) };
  ipc.invoke.mockRejectedValueOnce("publisher").mockResolvedValueOnce(replacement);
  click(host, "Open repository");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository [role=alert]")?.textContent).toContain("source changed"));
  expect(host.querySelector(".ec-repository")?.textContent).not.toContain("Forget source");
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: replacement });
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain(replacement.source));
  expect(summary().textContent).not.toContain("Last attempt failed");
});

it("allows a confirmed Forget to settle across tabs without replay or stale details", async () => {
  const writes = await mount([installed("orbit.sample")]);
  ipc.invoke.mockResolvedValueOnce(offline).mockResolvedValueOnce(savedOrbit);
  sourcesTab().click();
  await vi.waitFor(() => expect(summary().textContent).toContain(fingerprint));
  click(summary(), "Manage source…");
  await vi.waitFor(() => expect(host.querySelector(".ec-repository")?.textContent).toContain(fingerprint));
  click(host, "Forget source…");
  let finish!: () => void;
  ipc.invoke.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  click(host, "Forget source");
  manageTab().click();
  sourcesTab().click();
  expect(host.querySelector(".ec-repository")?.textContent).toContain("Saving…");
  expect(summary()).toBeNull();
  finish();
  await vi.waitFor(() => expect(host.querySelector<HTMLButtonElement>(".ec-repository button.primary")?.disabled).toBe(false));
  ipc.invoke.mockResolvedValueOnce({ ...offline, saved: null });
  click(host, "Back to sources");
  await vi.waitFor(() => expect(summary().textContent).toContain("No saved source"));
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_repository_forget")).toEqual([
    ["extension_repository_forget", savedOrbit],
  ]);
  expect(writes).toEqual([]);
});

const updatesTab = () => {
  if (host.querySelector(".extension-filters[hidden]") && !updatesPanel()) manageTab().click();
  return host.querySelector<HTMLButtonElement>(".extension-update-link")!;
};
const updatesPanel = () => host.querySelector<HTMLElement>(".eu-panel")!;

it("defers and restores a reviewed offer without changing packages or contacting its source", async () => {
  const current = sample("0.8.0");
  const writes = await mount([{ ...current, source: "local", enabled: true, previous: null, publisherKey, publisherSequence: 6 }]);
  await inspectManaged();
  const proof = managedResponse();
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  try {
    expect(updatesTab().querySelector("span")?.textContent).toBe("1");
    updatesTab().click();
    expect(updatesPanel().textContent).toContain(address);
    click(updatesPanel(), "Remind me tomorrow");
    await vi.waitFor(() => expect(updatesPanel().textContent).toContain("Postponed until"));
    expect(updatesTab().querySelector("span")).toBeNull();
    filter("catalog").click();
    expect(listing().textContent).toContain("Review update…");
    updatesTab().click();
    await vi.waitFor(() => click(updatesPanel(), "Show update again"));
    await vi.waitFor(() => expect(updatesPanel().textContent).toContain("Ready to review"));
    await vi.waitFor(() => click(updatesPanel(), "Skip this version"));
    await vi.waitFor(() => expect(updatesPanel().textContent).toContain("Skipped this version"));
    await vi.waitFor(() => click(updatesPanel(), "Show update again"));
    await vi.waitFor(() => expect(updatesTab().querySelector("span")?.textContent).toBe("1"));
    click(updatesPanel(), "Review update…");
    await vi.waitFor(() => expect(dialog()?.textContent).toContain("HTTPS repository"));
    click(dialog(), "Cancel");
    expect(writes).toEqual([]);
    expect(packages.snapshot()?.packages[0].enabled).toBe(true);
    expect(ipc.online).toHaveBeenCalledTimes(2);
    click(updatesPanel(), "Review update…");
    await vi.waitFor(() => expect(dialog()?.textContent).toContain("HTTPS repository"));
    click(dialog(), "Update");
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    expect(writes[0]).toMatchObject({ action: "update", proof, revision: 1, current: current.digest });
    await vi.waitFor(() => expect(updatesPanel().textContent).toContain("No updates in these catalogs"));
    expect(packages.snapshot()?.packages[0].enabled).toBe(false);
  } finally { await setSetting("client/extensionUpdateChoices", null); }
});

it("shows a publisher conflict without offering replacement or a dismissal", async () => {
  const writes = await mount([{ ...sample("0.8.0"), source: "local", enabled: true, previous: null, publisherKey: nextKey }]);
  await inspectManaged();
  managedResponse();
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  updatesTab().click();
  expect(updatesPanel().textContent).toContain("The signing key differs");
  expect(updatesPanel().textContent).not.toContain("Review update…");
  expect(updatesPanel().textContent).not.toContain("Skip this version");
  expect(writes).toEqual([]);
});

it("reports withdrawn current and backup versions even when no replacement is offered", async () => {
  const current = sample("1.2.0"), previous = sample("1.1.0");
  const writes = await mount([{ ...current, source: "local", enabled: true, publisherKey, previous,
    advisories: [{ digest: current.digest, sequence: 10 }, { digest: previous.digest, sequence: 10 }] }]);
  updatesTab().click();
  expect(updatesPanel().textContent).toContain("Withdrawn versions on this computer");
  expect(updatesPanel().textContent).toContain("The publisher withdrew version 1.2.0 in edition 10.");
  expect(updatesPanel().textContent).toContain("The publisher withdrew rollback copy 1.1.0 in edition 10.");
  click(updatesPanel(), "Manage");
  expect(host.querySelector(".pkg-installed")).toBeTruthy();
  expect(writes).toEqual([]);
});

it("resets unreadable reminder preferences only after explicit confirmation", async () => {
  const key = "client/extensionUpdateChoices";
  const writes = await mount();
  try {
    await setSetting(key, "unreadable");
    updatesTab().click();
    click(updatesPanel(), "Reset update choices…");
    click(updatesPanel(), "Cancel");
    expect(updatesPanel().textContent).toContain("Could not read the list");
    click(updatesPanel(), "Reset update choices…");
    click(updatesPanel(), "Reset update choices");
    await vi.waitFor(() => expect(updatesPanel().textContent).not.toContain("Could not read the list"));
    expect(writes).toEqual([]);
  } finally { await setSetting(key, null); }
});

it("discards a pending reset when another window repairs update choices", async () => {
  const key = "client/extensionUpdateChoices";
  const item = installed("studio.inspector");
  const manifest = { ...item.manifest, version: "0.0.9" };
  const digest = createHash("sha256").update(JSON.stringify(manifest)).digest("hex");
  const writes = await mount([{ ...item, manifest, digest }]);
  try {
    await setSetting(key, "unreadable");
    updatesTab().click();
    click(updatesPanel(), "Reset update choices…");
    await setSetting(key, null);
    expect(updatesPanel().textContent).not.toContain("Forget all reminders");
    click(updatesPanel(), "Skip this version");
    await vi.waitFor(() => expect(updatesPanel().textContent).toContain("Skipped this version"));
    expect(writes).toEqual([]);
  } finally { await setSetting(key, null); }
});

it("keeps an unknown update outcome visible after the package reader reloads and never replays it", async () => {
  const writes = await mount([{ ...sample("0.8.0"), source: "local", enabled: true, previous: null, publisherKey }]);
  await inspectManaged();
  managedResponse();
  click(managedPanel(), "Open HTTPS catalog");
  await vi.waitFor(() => expect(listing()).toBeTruthy());
  updatesTab().click();
  click(updatesPanel(), "Review update…");
  await vi.waitFor(() => expect(dialog()?.textContent).toContain("HTTPS repository"));
  ipc.invoke.mockRejectedValueOnce("unknown");
  click(dialog(), "Update");
  await vi.waitFor(() => expect(updatesPanel().textContent).toContain("Check the current state"));
  await vi.waitFor(() => expect(packages.snapshot()?.revision).toBe(1));
  expect(dialog()).toBeNull();
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_package_change")).toHaveLength(1);
  expect(writes).toEqual([]);
});

it("shows both exact safety holds after a restart without hiding disable or sending diagnostics", async () => {
  const prior = sample("0.8.0"), current = sample("0.9.0");
  const journal = { checkedAt: 200, issuedAt: 100, expiresAt: 300, events: [prior, current].map((p, index) => ({
    at: 90, action: "block" as const, case: index + 10, reason: "privacy" as const, id: p.manifest.id,
    version: p.manifest.version, digest: p.digest,
  })) };
  const writes = await mount([{ ...current, previous: prior, source: "local", enabled: true, publisherKey }], journal);
  const external = vi.spyOn(bridge, "sessionFileExternal").mockResolvedValue();
  const copy = vi.spyOn(bridge, "copyVerbatim").mockResolvedValue();
  updatesTab().click();
  const updates = updatesPanel();
  expect(updates.textContent).toContain("Version 0.9.0 is blocked");
  expect(updates.textContent).toContain("Rollback to 0.8.0 is blocked");
  expect(updates.textContent).toContain("Still enabled");
  click(updates, "Manage");
  const row = host.querySelector<HTMLElement>(".pkg-installed")!;
  if (row.dataset.expanded === "false") row.querySelector<HTMLButtonElement>(".extension-disclosure")!.click();
  const buttons = [...row.querySelectorAll("button")];
  expect(buttons.find(b => b.textContent === "Roll back…")?.disabled).toBe(true);
  expect(buttons.find(b => b.textContent === "Disable")?.disabled).toBe(false);
  const report = row.querySelector<HTMLDetailsElement>(".extension-report")!;
  expect(report.querySelector("pre")).toBeNull();
  report.open = true;
  report.dispatchEvent(new Event("toggle"));
  const text = report.querySelector("pre")!.textContent!;
  expect(JSON.parse(text)).toEqual({ schema: 1, kind: "zerus-extension-report",
    id: current.manifest.id, version: "0.9.0", digest: current.digest });
  expect(copy).not.toHaveBeenCalled();
  click(report, "Copy report");
  expect(copy).toHaveBeenCalledWith(text);
  expect(external).not.toHaveBeenCalled();
  expect(writes).toEqual([]);
  expect(ipc.online).not.toHaveBeenCalled();
});

it("blocks an unsafe offer in the catalog before native preview but leaves a cleared decision usable", async () => {
  const item = installed("studio.inspector");
  const other = installed("studio.groups");
  const event = (p: InstalledPackage) => ({ at: 10, action: "block" as const, case: 11,
    reason: "integrity" as const, id: p.manifest.id, version: p.manifest.version, digest: p.digest });
  await mount([], { issuedAt: 20, checkedAt: 21, expiresAt: 30, events: [
    event(item), event(other), { ...event(other), action: "clear", reason: "false-alarm", at: 15 },
  ] });
  filter("catalog").click();
  expect(card(item.manifest.id).textContent).toContain("A safety decision blocks this exact copy");
  expect(card(item.manifest.id).textContent).not.toContain("Review installation");
  expect(card(other.manifest.id).textContent).toContain("Review installation");
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_package_preview")).toHaveLength(0);
});

it("routes a metric link to its separate inventory and never to an unrelated package", async () => {
  const writes = await mount();
  const offer = { id: "ember.phase-progress", version: "1.0.0", grant: "teams.progress/1", title: "Phase completion",
    sha256: "a".repeat(64), digest: "b".repeat(64), state: "available" };
  const link = `zerus://extension/wasm?id=${offer.id}&digest=${offer.digest}`;
  ipc.invoke.mockResolvedValueOnce({ apiVersion: 1, revision: 0, packages: [],
    catalog: { apiVersion: 1, kind: "zerus-wasm-catalog", catalogSha256: "c".repeat(64), releases: [{ ...offer, link }] } });
  reveal(`wasm-${offer.id}@${offer.digest}`);
  await vi.waitFor(() => expect(dialog()?.textContent).toContain(offer.title));
  expect(writes).toEqual([]);
  expect(ipc.invoke.mock.calls.filter(([cmd]) => cmd === "extension_wasm")).toEqual([
    ["extension_wasm", { request: { action: "list" } }],
  ]);
  click(dialog(), "Cancel");
  filter("catalog").click();
  expect(host.querySelector(".wasm-metrics")).toBeNull();
  expect(dialog()).toBeNull();
});
