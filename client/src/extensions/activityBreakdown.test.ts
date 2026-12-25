import { expect, it, vi } from "vitest";
import { ACTIVITY_WINDOW_LIMIT, activityBreakdown, activityHistogram } from "./activityBreakdown";
import { activityKinds } from "./activityRules";

it("reports fixed event counts without reflecting unsupported tags or counting turns as prompts", () => {
  const types = ["UserPromptSubmit", "TurnStarted", "AgentMessage", "AgentMessage",
    "PreToolUse", "PostToolUse", "PreToolUse", "PostToolUseFailure", "PermissionRequest",
    "Stop", "StopFailure", "private-unknown-kind", "__proto__", "", undefined, "Inherited"];
  const histogram = activityHistogram(types.length, i => types[i])!;
  expect(histogram.total).toBe(13);
  expect(Object.fromEntries(histogram.byKind)).toEqual({
    UserPromptSubmit: 1, TurnStarted: 1, AgentMessage: 2, PreToolUse: 2, PostToolUse: 1,
    PostToolUseFailure: 1, PermissionRequest: 1, Stop: 1, StopFailure: 1,
  });
  expect(activityBreakdown(histogram)).toEqual({
    prompts: 1, replies: 2, tools: 4, other: 6, truncated: false,
  });
});

it("keeps all host-defined kinds available for grouping and discards every unrecognized key", () => {
  const known = activityHistogram(activityKinds.length, i => activityKinds[i])!;
  expect([...known.byKind.keys()]).toEqual(activityKinds);
  const unknown = activityHistogram(256, i => `private-${i}`)!;
  expect(unknown.byKind.size).toBe(0);
  expect(unknown.total).toBe(256);
  expect(activityBreakdown(unknown)).toEqual({ prompts: 0, replies: 0, tools: 0, other: 256, truncated: false });
});

it("reads at most 256 newest positions without seeking earlier rows to fill exclusions", () => {
  expect(ACTIVITY_WINDOW_LIMIT).toBe(256);
  const size = 5_000_000;
  const typeAt = vi.fn((index: number) => index === size - 1 ? "AgentMessage" : undefined);
  const histogram = activityHistogram(size, typeAt)!;
  expect(histogram).toEqual({ byKind: new Map([["AgentMessage", 1]]), total: 1, truncated: true });
  expect(activityBreakdown(histogram)).toEqual({ prompts: 0, replies: 1, tools: 0, other: 0, truncated: true });
  expect(typeAt.mock.calls.map(([i]) => i)).toEqual(Array.from({ length: 256 }, (_, i) => size - 256 + i));
  expect(activityHistogram(256, () => "AgentMessage")).toMatchObject({ total: 256, truncated: false });
  expect(activityHistogram(257, i => i === 0 ? "AgentMessage" : undefined)).toBeUndefined();
});

it("suppresses empty and unusable windows", () => {
  const typeAt = vi.fn(() => "Inherited");
  for (const size of [0, -1, 0.1, Infinity, NaN]) expect(activityHistogram(size, typeAt)).toBeUndefined();
  expect(typeAt).not.toHaveBeenCalled();
  expect(activityHistogram(2, typeAt)).toBeUndefined();
  expect(activityHistogram(3, () => "")).toBeUndefined();
  expect(activityBreakdown(undefined)).toBeUndefined();
});
