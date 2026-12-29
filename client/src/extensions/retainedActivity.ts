import { invoke } from "@tauri-apps/api/core";
import { createComputed, createMemo, createSignal, on, onCleanup } from "solid-js";
import { inTauri } from "../bridge";
import type { ActivityBreakdown } from "./activityBreakdown";
import { validActivityRules } from "./activityRules";
import { extensionsPaused } from "./diagnostics";
import { LEGACY_OUTCOME_DISPLAY, legacyOutcomeGroups, retainedOutcomes, type LegacyOutcomes } from "./legacyToolOutcomes";
import { packages, validPackageId } from "./packages";

export type RetainedSelection = { name: string; session_id: string; run_id: string; conversation_id: string };
export type Report = {
  rows: number;
  malformed: number;
  oversized: number;
  excluded: number;
  partial: boolean;
  groups?: Record<string, number>;
  ungrouped?: number;
  outcomes?: LegacyOutcomes<number>;
  breakdown?: Omit<ActivityBreakdown, "truncated">;
};

export type Failure = "unsupported" | "stale" | "busy" | "unavailable";
export const retainedFailure = (reason: unknown): Failure =>
  reason === "stale" || reason === "unsupported" || reason === "busy" ? reason : "unavailable";
type State = { busy?: boolean; error?: Failure; totals?: Report; checkpoint?: string };
export type RetainedSource = {
  selection: RetainedSelection;
  id: string;
  revision: number;
  digest: string;
  groups?: string[];
  outcomes?: LegacyOutcomes<string>;
  breakdown: boolean;
};

// Use only the package viewer's existing, native-validated snapshot. The
// native command independently verifies the selected run and package.
function source(selection: RetainedSelection, id: string): RetainedSource | undefined {
  if (extensionsPaused() || !validPackageId(id) || packages.saving()) return;
  const snapshot = packages.snapshot();
  const item = snapshot?.packages.find(p => p.manifest.id === id);
  if (!snapshot || !Number.isSafeInteger(snapshot.revision) || snapshot.revision < 1 ||
      item?.source !== "local" || !item.enabled || !/^[a-f0-9]{64}$/.test(item.digest)) return;
  const { manifest, digest } = item;
  let groups: string[] | undefined, breakdown = false;
  let outcomes: RetainedSource["outcomes"];
  for (const c of manifest.contributes) {
    if (c.query !== "activity.groups/1" && c.query !== "activity.breakdown/1") continue;
    if (c.slot !== "session.inspector/1" || c.scope !== "selection" ||
        !manifest.requires.features.includes(c.slot) || !manifest.requires.features.includes(c.query)) return;
    if (c.query === "activity.groups/1") {
      if (groups || !validActivityRules(c.rules) || !manifest.permissions.includes("activity.groups.render/1")) return;
      groups = c.rules.groups.map(group => group.id);
      if (c.rules.display === LEGACY_OUTCOME_DISPLAY) {
        outcomes = legacyOutcomeGroups(c.rules.groups);
        if (!outcomes) return;
      }
    } else {
      if (breakdown || !manifest.permissions.includes("activity.breakdown.render/1")) return;
      breakdown = true;
    }
  }
  if (groups || breakdown) return { selection, id, revision: snapshot.revision, digest, groups, outcomes, breakdown };
}

const base = ["schema", "scope", "package_digest", "rows", "malformed", "oversized", "excluded", "partial"];
const categories = ["prompts", "replies", "tools", "other"] as const;
const counter = (n: unknown): n is number => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
function exact(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function add<K extends string>(keys: readonly K[], raw: unknown, expected: number, previous?: Record<K, number>) {
  if (!exact(raw, keys)) return;
  const next = {} as Record<K, number>;
  let sum = 0;
  for (const key of keys) {
    const n = raw[key];
    if (!counter(n)) return;
    sum += n;
    next[key] = (previous?.[key] ?? 0) + n;
  }
  if (sum === expected) return next;
}

// Both paths validate the same partitions. Manual pages extend a verified
// prefix, whereas a saved job always carries the complete totals so far.
export function retainedCounts(target: RetainedSource, page: unknown, extra: readonly string[], prev?: Report): Report | undefined {
  const keys = [...base, ...extra];
  if (target.groups) keys.push("groups", "ungrouped");
  if (target.breakdown) keys.push("breakdown");
  if (!exact(page, keys) || page.schema !== 2 || page.scope !== "retained_activity" ||
      page.package_digest !== target.digest) return;
  const { rows, malformed, oversized, excluded, partial } = page;
  if (!counter(rows) || !counter(malformed) || !counter(oversized) || !counter(excluded) ||
      partial !== (malformed > 0 || oversized > 0)) return;
  const valid = rows - malformed - oversized - excluded;
  const totals: Report = {
    rows: (prev?.rows ?? 0) + rows,
    malformed: (prev?.malformed ?? 0) + malformed,
    oversized: (prev?.oversized ?? 0) + oversized,
    excluded: (prev?.excluded ?? 0) + excluded,
    partial: !!prev?.partial || partial,
  };
  if (valid < 0 || !Number.isSafeInteger(totals.rows)) return;
  if (target.groups) {
    if (!counter(page.ungrouped)) return;
    totals.groups = add(target.groups, page.groups, valid - page.ungrouped, prev?.groups);
    if (!totals.groups) return;
    totals.ungrouped = (prev?.ungrouped ?? 0) + page.ungrouped;
    if (target.outcomes) totals.outcomes = retainedOutcomes(target.outcomes, totals.groups);
  }
  if (target.breakdown) {
    totals.breakdown = add(categories, page.breakdown, valid, prev?.breakdown);
    if (!totals.breakdown) return;
  }
  return totals;
}

function accumulate(target: RetainedSource, prior: State, page: unknown): State | undefined {
  if (!page || typeof page !== "object" || !("rows" in page) || !("checkpoint" in page)) return;
  const { rows, checkpoint } = page;
  if (!counter(rows) || rows > 1024 || (!rows && (prior.checkpoint || checkpoint !== null))) return;
  // Keep the cursor opaque. Its native positions can exceed JS safe integers.
  if (checkpoint !== null && (typeof checkpoint !== "string" || !checkpoint.trim() ||
      checkpoint.length > 512 || new TextEncoder().encode(checkpoint).length > 512 || checkpoint === prior.checkpoint)) return;
  const totals = retainedCounts(target, page, ["checkpoint"], prior.totals);
  if (totals) return { totals, checkpoint: checkpoint ?? undefined };
}

export function createRetainedSource(selection: () => RetainedSelection | undefined, id: () => string) {
  const selected = createMemo(() => {
    const row = inTauri() && selection();
    if (!row) return;
    const { name, session_id, run_id, conversation_id } = row;
    if ([name, session_id, run_id, conversation_id].every(v => typeof v === "string" && v.trim() && !/\p{Cc}/u.test(v)))
      return { name, session_id, run_id, conversation_id };
  }, undefined, {
    equals: (a, b) => a === b || !!a && !!b && a.name === b.name && a.session_id === b.session_id &&
      a.run_id === b.run_id && a.conversation_id === b.conversation_id,
  });
  return createMemo(() => {
    const current = selected();
    return current && source(current, id());
  }, undefined, {
    equals: (a, b) => a === b || !!a && !!b && a.selection === b.selection &&
      a.id === b.id && a.revision === b.revision && a.digest === b.digest,
  });
}

export function createRetainedReport(selection: () => RetainedSelection | undefined, id: () => string) {
  const target = createRetainedSource(selection, id);
  const [state, setState] = createSignal<State>({});
  const reset = () => { setState({}); };
  let alive = true;
  createComputed(on(target, reset, { defer: true }));
  onCleanup(() => { alive = false; reset(); });

  async function read() {
    if (!alive) return;
    const current = target(), prior = state();
    if (!current || prior.busy || (prior.totals && !prior.checkpoint)) return;
    // Each pending object owns one click. Reset, revocation or a new scope
    // invalidates its answer, even after switching back to the same target.
    const pending = { ...prior, busy: true, error: undefined };
    setState(pending);
    const active = () => alive && target() === current && state() === pending;
    if (!active()) return;
    try {
      const { selection, id, revision, digest } = current;
      const page = await invoke<unknown>("extension_activity_page", {
        request: { ...selection, revision, id, digest, checkpoint: prior.checkpoint ?? null },
      });
      if (active()) setState(accumulate(current, prior, page) ?? { error: "unavailable" });
    } catch (reason) {
      if (!active()) return;
      if (reason === "busy") setState({ ...prior, error: "busy" });
      else setState({ error: retainedFailure(reason) });
    }
  }

  return {
    available: () => alive && !!target(), busy: () => !!state().busy, error: () => state().error,
    totals: () => state().totals, more: () => !!state().checkpoint, read, reset,
  };
}
