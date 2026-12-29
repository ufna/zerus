import type { SafetyJournal } from "./incidentDecisions";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { batch, createSignal, onCleanup, onMount } from "solid-js";
import { inTauri } from "../bridge";
import { tr } from "../i18n";
import { validActivityRules, type ActivityRules } from "./activityRules";
import { extensionsPaused, packageAttempt } from "./diagnostics";
import { inspectorLabel, type InspectorQuery } from "./inspectorSlots";
import { validWidget, type Widget } from "./widgetContract";
export { inspectorLabel, type InspectorQuery } from "./inspectorSlots";

// Local schema 1 offers only display slots. The native validator owns
// parsing, compatibility and the exact mapping from features to permissions.
export type MetricQuery = "overview.attention/1" | "overview.active/1" | "overview.all/1" | "overview.offline/1";
export type BoardWorkflow = {
  api: "board.workflow/1";
  maxRounds: number;
  stages: { id: string; onReturn: string }[];
};
// Accept legacy descriptors for installed packages. They have no live views or scheduler.
type StageRole = "developer" | "reviewer";
type EngineView = { id: string; title: string; kind: "designer" | "graph" | "inbox" | "member" };
type BoardEngine = {
  api: "team.engine/1";
  roles: StageRole[];
  strategy: "fifo" | "lifo" | `priority:${string}`;
  views: EngineView[];
};
export type BoardProjection =
  | { slot: "workspace.page/1"; query: "board.tasks/1"; workflow?: BoardWorkflow; engine?: BoardEngine }
  | { slot: "session.tab/1"; query: "board.assigned/1" };
export const isBoardSlot = (value: unknown): value is BoardProjection["slot"] =>
  value === "workspace.page/1" || value === "session.tab/1";
export type PackageContribution = { id: string; scope: "selection" } & (
  | BoardProjection
  | { slot: "overview.metric/1"; query: MetricQuery }
  | { slot: "sessions.view/1"; query: "sessions.background/1" }
  | { slot: "teams.phase/1"; query: "teams.progress/1" }
  | { slot: "session.widget/1"; query: "activity.counts/1"; widget: Widget }
  | { slot: "session.inspector/1"; query: Exclude<InspectorQuery, "activity.groups/1"> }
  | { slot: "session.inspector/1"; query: "activity.groups/1"; rules: ActivityRules }
);
export interface PackageManifest {
  schema: 1;
  id: string;
  version: string;
  requires: { extensions: 1; features: string[]; minimum?: { slot: string; minor: number }[] };
  contributes: PackageContribution[];
  permissions: string[];
}
export interface PackagePreview { manifest: PackageManifest; digest: string }
export type SlotMismatch = { slot: string; required: number; supported: number };
export interface InstalledPackage extends PackagePreview {
  source: "local";
  enabled: boolean;
  previous: PackagePreview | null;
  boardAttached?: true;
  publisherKey?: string;
  publisherSequence?: number;
  advisories?: { digest: string; sequence: number }[];
  incompatible?: SlotMismatch & { wasEnabled: boolean };
  rollbackIncompatible?: SlotMismatch;
}
export interface PackageSnapshot { revision: number; packages: InstalledPackage[]; incidents?: SafetyJournal }
export type RepositoryProof = {
  text: string; publicKey: string; repository: true; repositorySource: string; repositorySaved: boolean;
} & ({ repositoryMirror?: never; repositoryRevision?: never } |
     { repositorySaved: true; repositoryMirror: string; repositoryRevision: string });
export type CatalogProof = RepositoryProof | {
  text: string; publicKey: string; repository?: never; repositorySource?: never; repositorySaved?: never;
};
export type PackageChange = { id: string; revision: number } & (
  | { action: "install"; text: string; digest: string; proof?: CatalogProof }
  | { action: "remember"; current: string; digest: string; proof: CatalogProof }
  | { action: "update"; text: string; digest: string; current: string; proof?: CatalogProof; acceptNextKey?: string }
  | { action: "enable" | "disable" | "rollback" | "remove"; current: string; proof?: never }
);
export const MAX_INSTALLED_PACKAGES = 16;
export const MAX_PACKAGE_BYTES = 64 * 1024;
export const validPublisherKey = (v: unknown): v is string =>
  typeof v === "string" && /^[a-f0-9]{64}$/.test(v);
export const validPublisherSequence = (v: unknown): v is number =>
  typeof v === "number" && Number.isInteger(v) && v > 0 && v <= 0xffffffff;
export const validPackageLabel = (label: unknown): label is string =>
  typeof label === "string" && /^[a-z](?:[a-z0-9-]{0,38}[a-z0-9])?$/.test(label);
export const validPackageId = (id: unknown): id is string =>
  typeof id === "string" && id.length <= 96 && id.includes(".") &&
  id.split(".").every(validPackageLabel);

export function validBoardWorkflow(value: unknown): value is BoardWorkflow {
  const workflow = value as BoardWorkflow;
  if (workflow?.api !== "board.workflow/1" || Object.keys(workflow).length !== 3 ||
    !Number.isInteger(workflow.maxRounds) || workflow.maxRounds < 1 || workflow.maxRounds > 8 ||
    !Array.isArray(workflow.stages) || !workflow.stages.length || workflow.stages.length > 12) return false;
  const seen = new Set<string>();
  for (const stage of workflow.stages) {
    if (!validPackageLabel(stage?.id) || Object.keys(stage).length !== 2 || seen.has(stage.id)) return false;
    seen.add(stage.id);
    if (!seen.has(stage.onReturn)) return false;
  }
  return true;
}

export function boardWorkflow(manifest: PackageManifest) {
  return manifest.contributes.find(c => c.query === "board.tasks/1")?.workflow;
}

function validStageRoles(roles: StageRole[], workflow: BoardWorkflow) {
  return Array.isArray(roles) && roles.length === workflow.stages.length &&
    roles[0] === "developer" && roles.at(-1) === "reviewer" &&
    roles.every(role => role === "developer" || role === "reviewer");
}

function validStrategy(strategy: BoardEngine["strategy"]) {
  if (strategy === "fifo" || strategy === "lifo") return true;
  if (typeof strategy !== "string" || !strategy.startsWith("priority:")) return false;
  const criteria = strategy.slice("priority:".length).split(",");
  return criteria.length <= 3 && new Set(criteria).size === criteria.length &&
    criteria.every(key => ["chain", "review", "rework", "unblocks"].includes(key));
}

function validBoardEngine(engine: BoardEngine, workflow: BoardWorkflow) {
  if (engine?.api !== "team.engine/1" || Object.keys(engine).length !== 4 ||
    !validStageRoles(engine.roles, workflow) || !validStrategy(engine.strategy) ||
    !Array.isArray(engine.views) || !engine.views.length || engine.views.length > 4) return false;
  const ids = new Set<string>(), kinds = new Set<string>();
  for (const view of engine.views) {
    if (!validPackageLabel(view?.id) || ids.has(view.id) || Object.keys(view).length !== 3 ||
      !["designer", "graph", "inbox", "member"].includes(view.kind) || kinds.has(view.kind) ||
      typeof view.title !== "string" || new TextEncoder().encode(view.title).length > 40 ||
      /[\u115f\u1160\u3164\uffa0]/u.test(view.title) ||
      !/^[\p{Alphabetic}\p{N}](?:[\p{Alphabetic}\p{N} -]*[\p{Alphabetic}\p{N}])?$/u.test(view.title)) return false;
    ids.add(view.id);
    kinds.add(view.kind);
  }
  return true;
}

export function metricLabel(query: MetricQuery): string {
  switch (query) {
    case "overview.attention/1": return tr("Needs attention");
    case "overview.active/1": return tr("Active");
    case "overview.all/1": return tr("All sessions");
    case "overview.offline/1": return tr("Sessions without current data");
  }
}

export interface PackagePort {
  supported(): boolean;
  list(): Promise<PackageSnapshot>;
  listen(receive: () => void): Promise<() => void>;
  preview(text: string): Promise<PackagePreview>;
  change(change: PackageChange): Promise<PackageSnapshot>;
}

const native: PackagePort = {
  supported: () => inTauri(),
  list: () => invoke("extension_packages_list"),
  listen: receive => listen("extension-packages-changed", receive),
  preview: text => invoke("extension_package_preview", { text }),
  change: change => invoke("extension_package_change", { change }),
};

// Treat unexpected IPC shapes as unavailable. Native owns validation of
// untrusted package text, permissions, digests and durable state.
const capabilityList = (value: unknown, limit: number) => Array.isArray(value) &&
  value.length > 0 && value.length <= limit &&
  [...value].every(name => typeof name === "string" && /^[a-z][a-z.-]{0,62}\/1$/.test(name));

export const validMinor = (value: unknown): value is number =>
  typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 0xffff;
export const validPackageSlot = (value: unknown): value is PackageContribution["slot"] =>
  value === "overview.metric/1" || value === "session.inspector/1" || value === "sessions.view/1" ||
  value === "teams.phase/1" || value === "session.widget/1" || isBoardSlot(value);
export function isSlotMismatch(value: unknown): value is SlotMismatch {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).length !== 3 ||
      !["slot", "required", "supported"].every(key => Object.hasOwn(value, key))) return false;
  const { slot, required, supported } = value as SlotMismatch;
  return validPackageSlot(slot) && validMinor(required) && validMinor(supported) && required > supported;
}

function validInstalledMismatch(value: SlotMismatch | undefined, manifest: PackageManifest) {
  return isSlotMismatch(value) && manifest.requires.features.includes(value.slot) &&
    manifest.contributes.some(c => c.slot === value.slot);
}

// Only projections understood by this renderer may enter a review. Rust
// owns the supported minor and the version that introduced each query.
export function projectionPermission(slot: string, query: string): string | undefined {
  if (typeof query !== "string") return;
  if (slot === "overview.metric/1" && metricLabel(query as MetricQuery)) return query.replace("/1", ".read/1");
  if (slot === "session.inspector/1" && inspectorLabel(query as InspectorQuery)) return query.replace("/1", ".render/1");
  if (slot === "session.widget/1" && query === "activity.counts/1") return "activity.counts.render/1";
  if (slot === "teams.phase/1" && query === "teams.progress/1") return "teams.progress.render/1";
  if (slot === "workspace.page/1" && query === "board.tasks/1") return "board.tasks.render/1";
  if (slot === "session.tab/1" && query === "board.assigned/1") return "board.assigned.render/1";
  if (slot === "sessions.view/1" && query === "sessions.background/1") return "sessions.view.render/1";
}

function validRequirements({ requires, contributes, permissions }: PackageManifest) {
  if (!requires || requires.extensions !== 1 || !capabilityList(requires.features, 8) ||
      !Object.hasOwn(requires, "extensions") || !Object.hasOwn(requires, "features")) return false;
  // Match the exact ordered grants for both local reviews and catalogs.
  // The contribution ID also identifies a widget's local command.
  const slots = [...new Set(contributes.map(c => c.slot))];
  const queries = contributes.map(c => c.query);
  const features = [...slots, ...queries];
  if (new Set(contributes.map(c => c.id)).size !== contributes.length || new Set(queries).size !== queries.length ||
      requires.features.length !== features.length || features.some((v, i) => v !== requires.features[i]) ||
      permissions.length !== contributes.length ||
      contributes.some((c, i) => projectionPermission(c.slot, c.query) !== permissions[i])) return false;
  if (!Object.hasOwn(requires, "minimum")) return Object.keys(requires).length === 2;
  const { minimum } = requires;
  if (Object.keys(requires).length !== 3 || !Array.isArray(minimum) || !minimum.length ||
      minimum.length > contributes.length) return false;
  // An ordered subset of distinct slots, even if a slot contributes
  // several queries. Never materialize defaults in the signed manifest.
  let previous = -1;
  for (const bound of minimum) {
    if (!bound || typeof bound !== "object" || Array.isArray(bound) || Object.keys(bound).length !== 2 ||
        !Object.hasOwn(bound, "slot") || !Object.hasOwn(bound, "minor") || !validPackageSlot(bound.slot) ||
        !validMinor(bound.minor) || bound.minor === 0) return false;
    const index = slots.indexOf(bound.slot);
    if (index <= previous || !requires.features.includes(bound.slot)) return false;
    previous = index;
  }
  return true;
}

function validProjection(c: PackageContribution) {
  if (c?.scope !== "selection" || !validPackageLabel(c.id)) return false;
  if (c.slot === "session.widget/1") return Object.keys(c).length === 5 && validWidget(c.widget);
  if ("widget" in c) return false;
  // Only the host chooses a board binding. Reject extra target or action fields.
  if ("workflow" in c && (c.query !== "board.tasks/1" || !validBoardWorkflow(c.workflow))) return false;
  if ("engine" in c && (c.query !== "board.tasks/1" || !c.workflow || !c.engine || !validBoardEngine(c.engine, c.workflow))) return false;
  if (c.query === "activity.groups/1") return Object.keys(c).length === 5 && validActivityRules(c.rules);
  return Object.keys(c).length === ("engine" in c ? 6 : "workflow" in c ? 5 : 4);
}

export function checkPreview(value: PackagePreview) {
  const m = value?.manifest;
  if (!validPackageId(m?.id) || m.schema !== 1 || typeof m.version !== "string" ||
      !/^\d{1,10}\.\d{1,10}\.\d{1,10}$/.test(m.version) ||
      typeof value.digest !== "string" || !/^[a-f0-9]{64}$/.test(value.digest) ||
      !capabilityList(m.permissions, 4) ||
      !Array.isArray(m.contributes) || !m.contributes.length || m.contributes.length > 4 ||
      ![...m.contributes].every(validProjection) || !validRequirements(m))
    throw "storage";
  return value;
}

function checkSnapshot(value: PackageSnapshot) {
  if (!Number.isSafeInteger(value?.revision) || value.revision < 0 ||
      !Array.isArray(value.packages) || value.packages.length > MAX_INSTALLED_PACKAGES) throw "storage";
  if ("incidents" in value) {
    const j = value.incidents;
    const time = (t: number) => Number.isSafeInteger(t) && t > 0 && t <= 253402300799;
    if (!j || !time(j.checkedAt) || !time(j.issuedAt) || !time(j.expiresAt) ||
        j.issuedAt > j.checkedAt || j.checkedAt >= j.expiresAt ||
        !Array.isArray(j.events) || !j.events.length || j.events.length > 128 ||
        j.events.some(row => !row || !time(row.at) || !validPublisherSequence(row.case) ||
          !validPackageId(row.id) || !validPublisherKey(row.digest) || typeof row.version !== "string" ||
          !/^[0-9]{1,10}\.[0-9]{1,10}\.[0-9]{1,10}$/.test(row.version) ||
          (row.action === "block" ? !["safety", "privacy", "integrity"].includes(row.reason) :
            row.action !== "clear" || !["false-alarm", "resolved"].includes(row.reason)))) throw "storage";
  }
  const seen = new Set<string>();
  for (const item of value.packages) {
    const { id } = checkPreview(item).manifest;
    if (item.source !== "local" || typeof item.enabled !== "boolean" || seen.has(id) || "proof" in item ||
        "board_key" in item || "boardKey" in item || ("boardAttached" in item && item.boardAttached !== true) ||
        ("publisherKey" in item && !validPublisherKey(item.publisherKey)) ||
        ("publisherSequence" in item && (!item.publisherKey || !validPublisherSequence(item.publisherSequence))))
      throw "storage";
    if ("incompatible" in item) {
      if (item.enabled || !item.incompatible || !Object.hasOwn(item.incompatible, "wasEnabled")) throw "storage";
      const { wasEnabled, ...reason } = item.incompatible;
      if (typeof wasEnabled !== "boolean" || !validInstalledMismatch(reason, item.manifest)) throw "storage";
    }
    // The local binding covers the rollback copy too. Neither snapshot
    // carries the signed file used to authorize an install or update.
    const previous = item.previous;
    if (previous !== null && (checkPreview(previous).manifest.id !== id ||
        "proof" in previous || "publisherKey" in previous || "publisherSequence" in previous ||
        "boardAttached" in previous || "board_key" in previous || "boardKey" in previous ||
        "incompatible" in previous || "rollbackIncompatible" in previous || "advisories" in previous)) throw "storage";
    if ("advisories" in item) {
      const notices = item.advisories;
      if (!item.publisherKey || !Array.isArray(notices) || notices.length < 1 || notices.length > 2 ||
          notices.some(n => !n || Object.keys(n).length !== 2 || !validPublisherSequence(n.sequence) ||
            typeof n.digest !== "string" || (n.digest !== item.digest && n.digest !== previous?.digest)) ||
          new Set(notices.map(n => n.digest)).size !== notices.length) throw "storage";
    }
    if ("rollbackIncompatible" in item && (!previous || !validInstalledMismatch(item.rollbackIncompatible, previous.manifest)))
      throw "storage";
    seen.add(id);
  }
  return value;
}

// The CLI can update the native store outside this app's event bus. A return
// often sends both events. Schedule at most one check for the burst, with no
// background timer or package data accepted from the window.
function watchReturn(view: Window, check: () => void) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  function schedule() {
    if (view.document.hidden || timer !== undefined) return;
    timer = setTimeout(() => {
      timer = undefined;
      if (!view.document.hidden) check();
    }, 100);
  }
  view.addEventListener("focus", schedule);
  view.document.addEventListener("visibilitychange", schedule);
  return () => {
    clearTimeout(timer);
    view.removeEventListener("focus", schedule);
    view.document.removeEventListener("visibilitychange", schedule);
  };
}

// Share one listener across Settings, Sessions and Overview. Events are only
// invalidations. Only a native command response can enable a package.
export function createPackages(port: PackagePort, view?: Window) {
  const [snapshot, setSnapshot] = createSignal<PackageSnapshot>();
  const [failed, setFailed] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  // Window lifetime counters. Keep no event samples or package contents.
  // Looking at the measurements must not mount a reader or start a timer.
  const [diagnostics, setDiagnostics] = createSignal({
    viewers: 0, subscribed: false, pending: 0, reads: 0, failures: 0, lastMs: undefined as number | undefined,
  });
  let viewers = 0, generation = 0;
  let stop: (() => void) | undefined;
  let stopReturn: (() => void) | undefined;
  let recheck: (() => Promise<void>) | undefined;

  function accept(next: PackageSnapshot) {
    const current = snapshot();
    checkSnapshot(next);
    if (!current || next.revision > current.revision) setSnapshot(next);
  }
  function release() {
    generation++;
    recheck = undefined;
    stop?.();
    stop = undefined;
    batch(() => {
      setDiagnostics(d => ({ ...d, subscribed: false }));
      setSnapshot(undefined);
      setFailed(false);
    });
  }
  async function refresh() {
    release();
    if (!viewers || !port.supported()) return;
    const mine = generation;
    let reading = false, dirty = false;
    function fail() {
      if (mine !== generation) return;
      release();
      setDiagnostics(d => ({ ...d, failures: d.failures + 1 }));
      setFailed(true);
    }
    async function read() {
      if (mine !== generation) return;
      if (reading) { dirty = true; return; }
      reading = true;
      try {
        do {
          dirty = false;
          const started = performance.now();
          setDiagnostics(d => ({ ...d, pending: d.pending + 1, reads: d.reads + 1 }));
          try {
            let next: PackageSnapshot;
            try {
              next = await port.list();
            } catch {
              if (mine !== generation) return;
              // Another process may still own the profile lock. Drop all
              // grants but retain the listener for the next invalidation.
              batch(() => {
                setSnapshot(undefined);
                setFailed(true);
                setDiagnostics(d => ({ ...d, failures: d.failures + 1 }));
              });
              continue;
            }
            if (mine !== generation) return;
            if (!dirty) {
              accept(next);
              setFailed(false);
            }
          } finally {
            // A late read still settles its cost, never its package grants.
            const lastMs = Math.max(0, Math.round(performance.now() - started));
            setDiagnostics(d => ({ ...d, pending: d.pending - 1, lastMs }));
          }
        } while (dirty);
      } catch { fail(); }
      finally { reading = false; }
    }
    try {
      const dispose = await port.listen(read);
      if (mine !== generation) { dispose(); return; }
      stop = dispose;
      recheck = read;
      setDiagnostics(d => ({ ...d, subscribed: true }));
      await read();
    } catch { fail(); }
  }
  function use() {
    onMount(() => {
      viewers++;
      setDiagnostics(d => ({ ...d, viewers }));
      if (viewers === 1) {
        void refresh();
        if (view && port.supported()) stopReturn = watchReturn(view, () => {
          // Reuse the current reader to keep the last validated snapshot
          // while checking. A failed subscription needs a fresh listener.
          if (recheck) void recheck();
          else if (failed()) void refresh();
        });
      }
      onCleanup(() => {
        viewers--;
        setDiagnostics(d => ({ ...d, viewers }));
        if (viewers === 0) {
          stopReturn?.();
          stopReturn = undefined;
          release();
        }
      });
    });
  }
  async function preview(text: string) {
    if (text.length > MAX_PACKAGE_BYTES || new TextEncoder().encode(text).length > MAX_PACKAGE_BYTES) throw "limit";
    return checkPreview(await port.preview(text));
  }
  async function change(input: PackageChange) {
    if (saving() || input.revision !== snapshot()?.revision) throw "stale";
    const mine = generation;
    const attempt = port === native ? packageAttempt.begin() : undefined;
    setSaving(true);
    try {
      const next = await port.change(input);
      if (mine === generation && !failed()) accept(next);
      else if (viewers) void refresh();
      attempt?.succeeded();
      return next.revision;
    } catch (error) {
      attempt?.failed(isSlotMismatch(error) ? "incompatible" :
        error && typeof error === "object" && "permissions" in error ? "permissions" : error);
      // A transport failure may obscure a committed mutation. Re-read state
      // without ever replaying the submitted change.
      if (!["invalid", "incompatible", "permissions", "publisher", "sequence", "expired", "version", "limit", "repository"]
        .includes(error as string)) void refresh();
      throw error;
    } finally { setSaving(false); }
  }
  return { use, snapshot, saving, failed, diagnostics, refresh, change, preview, supported: port.supported };
}
export const packages = createPackages(native, typeof window === "undefined" ? undefined : window);
export const usePackages = packages.use;
export const configuredPackages = (): readonly PackageManifest[] =>
  packages.snapshot()?.packages.filter(item => item.enabled).map(item => item.manifest) ?? [];
export const activePackages = (): readonly PackageManifest[] => extensionsPaused() ? [] : configuredPackages();
