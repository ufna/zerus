// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSessionViewport } from "./list-viewport.testing";
import { SessionList } from "./SessionList";
import { filterCounts, listRows } from "./model";
import { applyBatch, catalog } from "../../store/catalog";
import { rowOut } from "../../store/testing";
import { emptyBatch } from "../../types";
import {
  folderFilter, nativeStateFilter, selectedKey, setFolderFilter, setMachineFilter, setPage, setSelectedKey,
  setStateFilter, setStripMode, stateFilter,
} from "../../store/ui";
import * as packages from "../../extensions/packages";
import sample from "../../extensions/examples/background.json";
import metrics from "../../extensions/examples/fleet-review.json";
import { desktopService } from "../../store/desktopService";

vi.mock("../../bridge", async original => ({ ...await original<object>(),
  gitRows: vi.fn().mockResolvedValue(undefined), catalogDemand: vi.fn().mockResolvedValue(undefined) }));
useSessionViewport();
const host = document.createElement("div");
const button = () => host.querySelector<HTMLButtonElement>(".session-view");
const rows = () => listRows().flatMap(r => r.type === "card" ? [r.session.key] : []).sort();
const source = (computer: string, status = "live") => ({ computer, status, attempt: 0 });
const job = { status: "background", background: 1, activity: "idle", cwd_canonical: "/fixture/work" } as const;
const manifest = sample as packages.PackageManifest;
let dispose: (() => void) | undefined;

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  document.body.append(host);
  setPage("sessions");
  applyBatch({ ...emptyBatch(), computers: [source(""), source("peer")],
    upserts: [rowOut("", 1, job), rowOut("", 2, { ...job, status: "working" }),
      rowOut("", 3, { ...job, status: "attention" }), rowOut("peer", 4, job)] });
});
afterEach(() => {
  dispose?.();
  host.remove();
  vi.restoreAllMocks(); vi.unstubAllGlobals();
  setStripMode(false); setMachineFilter([]); setStateFilter("all"); setSelectedKey(undefined);
  applyBatch({ ...emptyBatch(), computers: [source("", "ended"), source("peer", "ended")],
    replaces: [{ computer: "", rows: [] }, { computer: "peer", rows: [] }] });
});

it("adds a single view, honors scopes and releases only that filter when its last package leaves", () => {
  const [list, set] = createSignal<packages.PackageManifest[]>([metrics as packages.PackageManifest]);
  vi.spyOn(packages, "activePackages").mockImplementation(list);
  dispose = render(() => createComponent(SessionList, {}), host);
  expect(button()).toBeNull();
  const second = { ...manifest, id: "studio.other", contributes: [manifest.contributes[1]] };
  set([manifest, second]);
  expect(host.querySelectorAll(".session-view")).toHaveLength(1);
  expect(button()?.dataset.tip).toContain("studio.background, studio.other");
  expect(button()?.textContent).toContain("2");
  const originalActive = filterCounts().active;
  setSelectedKey("\nrun:2");
  button()!.click();
  expect(rows()).toEqual(["\nrun:1", "peer\nrun:4"]);
  expect(nativeStateFilter()).toBe("all");
  expect(filterCounts().active).toBe(originalActive);
  expect(selectedKey()).toBe("\nrun:2");
  setMachineFilter(["peer"]);
  expect(rows()).toEqual(["peer\nrun:4"]);
  expect(filterCounts().background).toBe(1);
  const scope = { computer: "peer", path: "/fixture/work", checkout: false, style: "posix" as const };
  setFolderFilter(scope);
  set([second]);
  expect(rows()).toEqual(["peer\nrun:4"]);
  set([]);
  expect(button()).toBeNull();
  expect(folderFilter()).toEqual(scope);
  expect(stateFilter()).toBe("all");
  expect(selectedKey()).toBe("\nrun:2");
  set([manifest]);
  expect(button()?.getAttribute("aria-pressed")).toBe("false");
});

it("tracks only fresh Background rows and keeps the selected view visible in the collapsed strip", () => {
  vi.spyOn(packages, "activePackages").mockReturnValue([manifest]);
  const [delayed, delay] = createSignal(false);
  vi.spyOn(desktopService, "localCatalogDelayed").mockImplementation(delayed);
  dispose = render(() => createComponent(SessionList, {}), host);
  button()!.click();
  applyBatch({ ...emptyBatch(), computers: [source("peer", "reconnecting")] });
  expect(rows()).toEqual(["\nrun:1"]);
  expect(filterCounts().background).toBe(1);
  delay(true);
  expect(rows()).toEqual([]);
  delay(false);
  expect(catalog.rows["\nrun:1"].status).toBe("background");
  applyBatch({ ...emptyBatch(), upserts: [rowOut("", 1, { ...job, status: "ready" })] });
  expect(rows()).toEqual([]);
  expect(filterCounts().background).toBe(0);
  setStripMode(true);
  expect(host.querySelector('.strip-filters [aria-pressed="true"]')?.textContent).toContain("0");
  dispose(); dispose = undefined;
  expect(stateFilter()).toBe("all");
});
