import kinds from "./activity-kinds.json";

export const activityKinds: readonly string[] = Object.freeze(kinds);

export type ActivityRules = {
  display: "bars" | "counts";
  groups: { id: string; kinds: string[] }[];
};

// The native parser is authoritative. Check the rules again at the point
// where an IPC projection becomes input for review, search or rendering.
export function validActivityRules(value: unknown): value is ActivityRules {
  if (!value || typeof value !== "object" || Object.keys(value).length !== 2 ||
      !("display" in value) || (value.display !== "bars" && value.display !== "counts") ||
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
  return true;
}
