import { expect, it, vi } from "vitest";
import { ACTIVITY_WINDOW_LIMIT, activityBreakdown } from "./activityBreakdown";

it("reports fixed event counts without reflecting unsupported tags or counting turns as prompts", () => {
  const types = ["UserPromptSubmit", "TurnStarted", "AgentMessage", "AgentMessage",
    "PreToolUse", "PostToolUse", "PreToolUse", "PostToolUseFailure", "PermissionRequest",
    "Stop", "StopFailure", "private-unknown-kind", "__proto__", "", undefined, "Inherited"];
  expect(activityBreakdown(types.length, i => types[i])).toEqual({
    prompts: 1, replies: 2, tools: 4, other: 6, truncated: false,
  });
});

it("reads at most 256 newest positions without seeking earlier rows to fill exclusions", () => {
  expect(ACTIVITY_WINDOW_LIMIT).toBe(256);
  const size = 5_000_000;
  const typeAt = vi.fn((index: number) => index === size - 1 ? "AgentMessage" : undefined);
  expect(activityBreakdown(size, typeAt)).toEqual({ prompts: 0, replies: 1, tools: 0, other: 0, truncated: true });
  expect(typeAt.mock.calls.map(([i]) => i)).toEqual(Array.from({ length: 256 }, (_, i) => size - 256 + i));
  expect(activityBreakdown(256, () => "AgentMessage")).toMatchObject({ replies: 256, truncated: false });
  expect(activityBreakdown(257, i => i === 0 ? "AgentMessage" : undefined)).toBeUndefined();
});

it("suppresses empty and unusable windows", () => {
  const typeAt = vi.fn(() => "Inherited");
  for (const size of [0, -1, 0.1, Infinity, NaN]) expect(activityBreakdown(size, typeAt)).toBeUndefined();
  expect(typeAt).not.toHaveBeenCalled();
  expect(activityBreakdown(2, typeAt)).toBeUndefined();
  expect(activityBreakdown(3, () => "")).toBeUndefined();
});
