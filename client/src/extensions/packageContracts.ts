import { invoke } from "@tauri-apps/api/core";
import { LEGACY_OUTCOME_DISPLAY, TOOL_FAILURE_RATE_MINOR } from "./legacyToolOutcomes";
import { projectionPermission, validMinor, validPackageSlot, type PackageManifest } from "./packages";

export type SlotContract = {
  slot: string;
  minor: number;
  queries: { query: string; since: number; permission: string }[];
};

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function validContracts(value: unknown): value is SlotContract[] {
  if (!Array.isArray(value) || !value.length || value.length > 16) return false;
  const slots = new Set<string>(), queries = new Set<string>();
  for (const contract of value) {
    if (!exact(contract, "slot", "minor", "queries") || !validPackageSlot(contract.slot) ||
        slots.has(contract.slot) || !validMinor(contract.minor) || !Array.isArray(contract.queries) ||
        !contract.queries.length || contract.queries.length > 32) return false;
    slots.add(contract.slot);
    for (const item of contract.queries) {
      if (!exact(item, "query", "since", "permission") || !validMinor(item.since) || item.since > contract.minor ||
          typeof item.query !== "string" || queries.has(item.query) || typeof item.permission !== "string" ||
          item.permission !== projectionPermission(contract.slot, item.query)) return false;
      queries.add(item.query);
    }
  }
  return true;
}

// Called only by an explicit viewer. These versions explain the native
// decision and never grant a package access to a newer contract.
export async function readPackageContracts(): Promise<SlotContract[]> {
  const result = await invoke<unknown>("extension_package_contracts").catch(() => undefined);
  if (!validContracts(result)) throw new Error("Invalid extension contracts");
  return result;
}

export function requiredMinor(manifest: PackageManifest, slot: SlotContract): number {
  let required = manifest.requires.minimum?.find(bound => bound.slot === slot.slot)?.minor ?? 0;
  for (const contribution of manifest.contributes) {
    if (contribution.slot !== slot.slot) continue;
    const query = slot.queries.find(item => item.query === contribution.query);
    if (query) required = Math.max(required, query.since);
    if (contribution.query === "activity.groups/1" && contribution.rules.display === LEGACY_OUTCOME_DISPLAY)
      required = Math.max(required, TOOL_FAILURE_RATE_MINOR);
    if (contribution.query === "board.tasks/1" && contribution.workflow)
      required = Math.max(required, contribution.engine ? 2 : 1);
  }
  return required;
}
