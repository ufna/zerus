import { activityKinds } from "./activityRules";

// The device snapshot keeps these four counters and the coverage flag.
export type ActivityBreakdown = {
  prompts: number;
  replies: number;
  tools: number;
  other: number;
  truncated: boolean;
};

export type ActivityHistogram = {
  byKind: ReadonlyMap<string, number>;
  total: number;
  truncated: boolean;
};

export const ACTIVITY_WINDOW_LIMIT = 256;

// Activity is already ordered oldest first. Bound positions before skipping
// inherited or out-of-scope records, even in a window made up solely of them.
export function activityHistogram(length: number, typeAt: (index: number) => string | undefined): ActivityHistogram | undefined {
  if (!Number.isSafeInteger(length) || length <= 0) return;
  const first = Math.max(0, length - ACTIVITY_WINDOW_LIMIT);
  const byKind = new Map<string, number>();
  let total = 0;
  for (let index = first; index < length; index++) {
    const type = typeAt(index);
    if (typeof type !== "string" || !type || type === "Inherited") continue;
    // Unknown tags count toward coverage, but never become histogram keys.
    total++;
    if (activityKinds.includes(type)) byKind.set(type, (byKind.get(type) ?? 0) + 1);
  }
  if (total) return { byKind, total, truncated: first > 0 };
}

// Count event records, including tool starts and finishes separately.
export function activityBreakdown(histogram: ActivityHistogram | undefined): ActivityBreakdown | undefined {
  if (!histogram?.total) return;
  const { byKind, total, truncated } = histogram;
  const prompts = byKind.get("UserPromptSubmit") ?? 0;
  const replies = byKind.get("AgentMessage") ?? 0;
  const tools = (byKind.get("PreToolUse") ?? 0) + (byKind.get("PostToolUse") ?? 0) + (byKind.get("PostToolUseFailure") ?? 0);
  return { prompts, replies, tools, other: total - prompts - replies - tools, truncated };
}
