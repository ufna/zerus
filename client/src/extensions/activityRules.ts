import kinds from "./activity-kinds.json";

export const activityKinds: readonly string[] = Object.freeze(kinds);
// The groups query predates its fixed tool-outcome display.
export const TOOL_FAILURE_RATE_MINOR = 3;

export type ActivityRules = {
  display: "bars" | "counts" | "percentage";
  groups: { id: string; kinds: string[] }[];
};

// The native parser is authoritative. Check the rules again at the point
// where an IPC projection becomes input for review, search or rendering.
export function validActivityRules(value: unknown): value is ActivityRules {
  if (!value || typeof value !== "object" || Object.keys(value).length !== 2 ||
      !("display" in value) || (value.display !== "bars" && value.display !== "counts" && value.display !== "percentage") ||
      !("groups" in value) || !Array.isArray(value.groups) || value.groups.length < 1 || value.groups.length > 4)
    return false;
  const ids = new Set<string>();
  const seen = new Set<string>();
  for (const group of value.groups) {
    if (!group || typeof group !== "object" || Object.keys(group).length !== 2 ||
        typeof group.id !== "string" || !/^[a-z](?:[a-z0-9-]{0,38}[a-z0-9])?$/.test(group.id) ||
        ids.has(group.id) || !Array.isArray(group.kinds) || !group.kinds.length || group.kinds.length > 8)
      return false;
    ids.add(group.id);
    for (const kind of group.kinds) {
      if (!activityKinds.includes(kind) || seen.has(kind)) return false;
      seen.add(kind);
    }
  }
  // The host derives the numerator from the event kind, never a package's
  // group name or order. Both kinds must occupy their own singleton group.
  return value.display !== "percentage" || (value.groups.length === 2 && seen.size === 2 &&
    seen.has("PostToolUse") && seen.has("PostToolUseFailure"));
}
