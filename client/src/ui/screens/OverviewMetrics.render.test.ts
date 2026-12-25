// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import * as packages from "../../extensions/packages";
import example from "../../extensions/examples/fleet-review.json";
import * as catalog from "../../store/catalog";
import * as dashboard from "../../store/dashboard";
import { desktopService } from "../../store/desktopService";
import { overviewStats } from "../../store/overview";
import { restoreSettings, setSetting } from "../../store/settings";
import { machineMeta, rowOut } from "../../store/testing";
import { emptyBatch, type DesktopService } from "../../types";
import { OverviewScreen } from "./Overview";
import { OverviewMetrics } from "./OverviewMetrics";

const fleet = example as packages.PackageManifest;
const host = document.createElement("div");
const strip = () => host.querySelector(".ov-ext");
const values = () => [...host.querySelectorAll(".ov-ext dd")].map(el => el.textContent);
const source = (computer: string, status: string) => ({ computer, status, attempt: 0 });
let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  vi.restoreAllMocks();
  restoreSettings();
  catalog.applyBatch({ ...emptyBatch(), computers: [source("", "ended"), source("peer", "ended")],
    replaces: [{ computer: "", rows: [] }, { computer: "peer", rows: [] }] });
});

it("adds and removes metrics without revisiting the catalog, requesting machine metrics or replacing sessions", async () => {
  await setSetting("extensions/overview.machines", false, { persist: false });
  await setSetting("extensions/overview.account-limits", false, { persist: false });
  const watch = vi.spyOn(dashboard, "useDashboardFeed");
  const use = vi.spyOn(packages, "usePackages");
  const rows = vi.spyOn(catalog, "plainRows");
  const installed: packages.InstalledPackage = {
    manifest: fleet, digest: "a".repeat(64), source: "local", enabled: true, previous: null,
  };
  const [snapshot, update] = createSignal<packages.PackageSnapshot>({ revision: 1, packages: [{ ...installed, enabled: false }] });
  vi.spyOn(packages.packages, "snapshot").mockImplementation(snapshot);
  catalog.applyBatch({ ...emptyBatch(), computers: [source("", "live")],
    upserts: [rowOut("", 1, { status: "working", title: "Private title" })] });
  dispose = render(() => createComponent(OverviewScreen, {}), host);
  const session = host.querySelector(".ov-live .ov-cell");
  expect(session).toBeTruthy();
  expect(strip()).toBeNull();
  expect(rows).toHaveBeenCalled();
  rows.mockClear();
  update({ revision: 2, packages: [installed] });
  expect(strip()?.textContent).toContain("Current data");
  expect(strip()?.textContent).not.toContain("Private title");
  expect(values()).toEqual(["0", "0"]);
  update({ revision: 3, packages: [] });
  expect(strip()).toBeNull();
  update({ revision: 4, packages: [installed] });
  expect(rows).not.toHaveBeenCalled();
  expect(host.querySelector(".ov-live .ov-cell")).toBe(session);
  expect(use).toHaveBeenCalledOnce();
  expect(watch).not.toHaveBeenCalled();
  catalog.applyBatch({ ...emptyBatch(), upserts: [rowOut("", 1, { status: "attention", phase: "approval", needs_action: true, needs_attention: true })] });
  expect(values()).toEqual(["1", "0"]);
});

it("uses the window's local attention rules once for all packages and preserves each attribution", () => {
  const row = (computer: string, n: number) => catalog.toSession(computer, String(n), rowOut(computer, n).row);
  const rows = [
    { ...row("", 1), status: "attention" as const, muted: true },
    { ...row("", 2), childAttention: true },
    { ...row("", 3), quiet: true, reviewLater: true },
    { ...row("", 4), status: "background" as const },
    { ...row("peer", 5), reviewLater: true },
    { ...row("peer", 6), status: "attention" as const },
  ];
  catalog.applyBatch({ ...emptyBatch(), computers: [source("", "live"), source("peer", "reconnecting")] });
  const totals = overviewStats(rows, catalog.plainComputers());
  expect(totals.per[""].attention + totals.per.peer.attention).toBe(1);
  const manifests = Array.from({ length: 16 }, (_, i) => ({ ...fleet, id: `studio.review-${i}`, contributes: [
    ...fleet.contributes,
    { ...fleet.contributes[0], slot: "overview.metric/1" as const, id: "busy", query: "overview.active/1" as const },
    { ...fleet.contributes[0], slot: "overview.metric/1" as const, id: "total", query: "overview.all/1" as const },
  ] }));
  vi.spyOn(packages, "activePackages").mockReturnValue(manifests);
  dispose = render(() => createComponent(OverviewMetrics, { stats: () => totals }), host);
  expect(values()).toEqual(["3", "2", "5", "6"]);
  expect(strip()?.textContent).toContain("Partial data");
  for (const id of host.querySelectorAll<HTMLElement>(".ov-ext bdi")) {
    expect(id.querySelector(".ell")?.textContent).toBe(manifests[0].id);
    expect(id.querySelector("[aria-hidden]")?.textContent).toBe("+15");
    expect(id.title).toBe(manifests.map(m => m.id).join(", "));
  }
});

it("shows missing sources without rows, local delay and orphaned rows as partial, including changes while visible", () => {
  vi.spyOn(packages, "activePackages").mockReturnValue([fleet]);
  const [delayed, delay] = createSignal(false);
  vi.spyOn(desktopService, "localCatalogDelayed").mockImplementation(delayed);
  const [stats, update] = createSignal({ all: 0, active: 0, attention: 0, offline: 0 });
  const status = (peer: string) => catalog.applyBatch({ ...emptyBatch(), computers: [source("peer", peer)] });
  dispose = render(() => createComponent(OverviewMetrics, { stats }), host);
  expect(strip()?.textContent).toContain("Partial data");
  catalog.applyBatch({ ...emptyBatch(), computers: [source("", "live"), source("peer", "probing")] });
  expect(strip()?.textContent).toContain("Partial data");
  status("polled");
  expect(strip()?.textContent).toContain("Current data");
  delay(true);
  expect(strip()?.textContent).toContain("Partial data");
  catalog.applyBatch({ ...emptyBatch(), machines: [{ computer: "", machine: machineMeta("console", {}, { local_sessions: false }) }] });
  expect(strip()?.textContent).toContain("Current data");
  update({ ...stats(), all: 1, offline: 1 });
  expect(strip()?.textContent).toContain("Partial data");
  expect(values()).toEqual(["0", "1"]);
  status("ended");
  update({ ...stats(), all: 0, offline: 0 });
  expect(strip()?.textContent).toContain("Partial data");
});

it("detects unreported service peers and incomplete baselines without using the service's shared counts", () => {
  const local = { id: "", status: "live", attempt: 0 };
  const service: DesktopService = {
    connected: true, epoch: "fixture", generation: 1, background: {}, automatic_approvals: null,
    details_available: false, code: "", attention_counts: null, fleet_computers: [local],
  };
  const [state, report] = createSignal(service);
  vi.spyOn(desktopService, "state").mockImplementation(state);
  vi.spyOn(packages, "activePackages").mockReturnValue([fleet]);
  catalog.applyBatch({ ...emptyBatch(), computers: [source("", "live")] });
  dispose = render(() => createComponent(OverviewMetrics, { stats: () => ({ all: 8, attention: 2, active: 3, offline: 0 }) }), host);
  expect(strip()?.textContent).toContain("Current data");
  report({ ...service, fleet_computers: [local, { ...local, id: "absent", status: "probing" }] });
  expect(strip()?.textContent).toContain("Partial data");
  report({ ...service, fleet_computers: [local, { ...local, id: "absent" }] });
  expect(strip()?.textContent).toContain("Partial data");
  const counts: NonNullable<DesktopService["attention_counts"]> = {
    epoch: "fixture", scope: "shared_host_state", display_only: true, authority: false, local_marks_included: false,
    computers: [{ computer: "", complete: true, online: true, total: 8, attention: 7 }],
    aggregate: { total: 8, attention: 7, known_total: 8, known_attention: 7, complete: true },
  };
  report({ ...service, attention_counts: counts });
  expect(strip()?.textContent).toContain("Current data");
  expect(values()).toEqual(["2", "0"]);
  report({ ...service, attention_counts: { ...counts, aggregate: { ...counts.aggregate, complete: false, attention: null } } });
  expect(strip()?.textContent).toContain("Partial data");
  expect(values()).toEqual(["2", "0"]);
  report({ ...service, connected: false });
  expect(strip()?.textContent).toContain("Partial data");
});

it("renders only recognized, scoped counts under trusted labels and valid package IDs", () => {
  const item = fleet.contributes[0];
  const injected = "<img src=x>";
  const manipulated = [
    { ...fleet, id: injected },
    { ...fleet, id: "studio.invalid", contributes: [
      { ...item, scope: "unrestricted" }, { ...item, slot: "command" }, { ...item, query: "constructor" }, null,
    ] },
    { ...fleet, contributes: [{ ...item, label: injected, id: injected, value: -99, href: "https://example.com" }, item] },
  ];
  vi.spyOn(packages, "activePackages").mockReturnValue(manipulated as packages.PackageManifest[]);
  dispose = render(() => createComponent(OverviewMetrics, { stats: () => ({ all: 8, attention: 2, active: 3, offline: 1 }) }), host);
  expect(values()).toEqual(["2"]);
  expect(strip()?.textContent).toContain("Needs attention");
  expect(strip()?.querySelector("bdi")?.textContent).toBe(fleet.id);
  expect(strip()?.textContent).not.toContain(injected);
  expect(strip()?.querySelector("a, button, img, [tabindex]")).toBeNull();
});
