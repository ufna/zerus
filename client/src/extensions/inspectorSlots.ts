import { tr, trNoop } from "../i18n";
import type { ActivityRules } from "./activityRules";
import { LEGACY_OUTCOME_DISPLAY } from "./legacyToolOutcomes";
import { toolFailureLabel } from "./legacyToolOutcomesLabels";
export { toolFailureExplanation } from "./legacyToolOutcomesLabels";

export const activityDisplayNames = {
  bars: trNoop("Bars"), counts: trNoop("Counts"), [LEGACY_OUTCOME_DISPLAY]: toolFailureLabel,
} satisfies Record<ActivityRules["display"], string>;

// One inert table serves review, search, ordering and card rendering.
// The native contract separately checks each slot, query and permission.
export const packageCards = {
  "package-progress": { query: "session.progress/1", label: () => tr("Plan progress"), icon: "list-todo" },
  "package-subagents": { query: "session.subagents/1", label: () => tr("Subagent activity"), icon: "users" },
  "package-activity": { query: "activity.breakdown/1", label: () => tr("Activity breakdown"), icon: "activity" },
  "package-groups": { query: "activity.groups/1", label: () => tr("Activity groups"), icon: "layers" },
} as const;
export type PackagePart = keyof typeof packageCards;
export type InspectorQuery = (typeof packageCards)[PackagePart]["query"];
export const packageParts = Object.freeze(Object.keys(packageCards) as PackagePart[]);

export function inspectorLabel(query: InspectorQuery): string {
  return Object.values(packageCards).find(card => card.query === query)?.label() ?? "";
}
