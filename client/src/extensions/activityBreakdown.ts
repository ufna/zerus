// Count event records, not distinct turns or tool calls. The package card
// receives only these fixed counters, never a row, identifier or type label.
export type ActivityBreakdown = {
  prompts: number;
  replies: number;
  tools: number;
  other: number;
  truncated: boolean;
};

export const ACTIVITY_WINDOW_LIMIT = 256;

// Activity is already ordered oldest first. Bound positions before skipping
// inherited or out-of-scope records, even in a window made up solely of them.
export function activityBreakdown(length: number, typeAt: (index: number) => string | undefined): ActivityBreakdown | undefined {
  if (!Number.isSafeInteger(length) || length <= 0) return;
  const first = Math.max(0, length - ACTIVITY_WINDOW_LIMIT);
  let prompts = 0, replies = 0, tools = 0, other = 0;
  for (let index = first; index < length; index++) {
    const type = typeAt(index);
    if (typeof type !== "string" || !type || type === "Inherited") continue;
    switch (type) {
      case "UserPromptSubmit": prompts++; break;
      case "AgentMessage": replies++; break;
      case "PreToolUse":
      case "PostToolUse":
      case "PostToolUseFailure": tools++; break;
      default: other++;
    }
  }
  if (prompts + replies + tools + other) return { prompts, replies, tools, other, truncated: first > 0 };
}
