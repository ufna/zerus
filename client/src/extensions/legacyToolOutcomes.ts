// Inspector 1.3 added a fixed display to the existing activity.groups/1
// query. Keep its event roles local to this compatibility path.
export const LEGACY_OUTCOME_DISPLAY = "percentage";
export const TOOL_FAILURE_RATE_MINOR = 3;
const successKind = "PostToolUse";
const failureKind = "PostToolUseFailure";

export type LegacyOutcomes<T> = { successful: T; failed: T };

export function defaultLegacyOutcomeGroups() {
  return [
    { id: "successes", kinds: [successKind] },
    { id: "failures", kinds: [failureKind] },
  ];
}

// Only the two singleton event kinds determine the roles. Package authors
// can choose either order and any otherwise valid group IDs.
export function legacyOutcomeGroups(groups: { id: string; kinds: string[] }[]): LegacyOutcomes<string> | undefined {
  if (groups.length !== 2 || groups.some(g => g.kinds.length !== 1)) return;
  const successful = groups.find(g => g.kinds[0] === successKind);
  const failed = groups.find(g => g.kinds[0] === failureKind);
  if (successful && failed) return { successful: successful.id, failed: failed.id };
}

export function windowOutcomes(byKind: ReadonlyMap<string, number>): LegacyOutcomes<number> {
  return { successful: byKind.get(successKind) ?? 0, failed: byKind.get(failureKind) ?? 0 };
}

// Derive the rate from verified cumulative totals. Never average pages.
export function retainedOutcomes(ids: LegacyOutcomes<string>, totals: Record<string, number>): LegacyOutcomes<number> {
  return { successful: totals[ids.successful], failed: totals[ids.failed] };
}

export function legacyFailureRate({ successful, failed }: LegacyOutcomes<number>): number | undefined {
  const total = successful + failed;
  return total ? Math.round(failed * 1000 / total) / 1000 : undefined;
}
