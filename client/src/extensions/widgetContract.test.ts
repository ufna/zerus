import { expect, it } from "vitest";
import { activityKinds } from "./activityRules";
import { validWidget, type Widget } from "./widgetContract";

const row = { label: "Prompts", count: ["UserPromptSubmit"] };
const share = { ...row, label: "Prompt share", of: ["AgentMessage", ...row.count] };
const view = { name: "Messages", rows: [row, share] };
const widget: Widget = { title: "Conversation", placements: ["tab", "inspector"], views: [view] };

it("preserves ordered views and independent counts or shares of the same kinds", () => {
  expect(validWidget(widget)).toBe(true);
  for (const placements of [["tab"], ["inspector"], ["inspector", "tab"]]) {
    const views = Array.from({ length: 4 }, (_, i) => ({
      name: "View " + i,
      rows: Array.from({ length: 4 }, (_, j) => ({
        label: "Row " + j, count: activityKinds.slice(0, 8), of: activityKinds.slice(0, 8).reverse(),
      })),
    }));
    const candidate = { ...widget, placements, views };
    const text = JSON.stringify(candidate);
    expect(validWidget(candidate)).toBe(true);
    expect(JSON.stringify(candidate)).toBe(text);
  }
});

it("accepts only bounded plain text counted in Unicode scalar values", () => {
  const valid = ["🦉".repeat(64), "A mixed 视图", "שיחות", "A\u00a0B"];
  const invalid = [null, 1, "", " ", " padded", "padded\u3000", "🦉".repeat(65), "a".repeat(65),
    ...["\u0000", "\n", "\u007f", "\u0085", "\u200b", "\u200f", "\u2028", "\u202e",
      "\u2060", "\u206f", "\ufeff", "\ud800", "\udfff"].map(s => "a" + s + "b")];
  for (const text of [...valid, ...invalid]) {
    const expected = valid.includes(String(text));
    expect(validWidget({ ...widget, title: text })).toBe(expected);
    expect(validWidget({ ...widget, views: [{ ...view, name: text }] })).toBe(expected);
    expect(validWidget({ ...widget, views: [{ ...view, rows: [{ ...row, label: text }] }] })).toBe(expected);
  }
});

it("rejects malformed, duplicate or unbounded placements, views, rows and kind lists", () => {
  for (const value of [null, {}, { ...widget, extra: true }, { ...widget, views: undefined },
    ...[null, "tab", [], ["sidebar"], ["tab", "tab"], ["tab", "inspector", "tab"]]
      .map(placements => ({ ...widget, placements })),
    ...[null, [], [null], [view, view], [{ ...view, extra: true }], [Array(1)],
      Array.from({ length: 5 }, (_, i) => ({ ...view, name: String(i) }))]
      .map(views => ({ ...widget, views })),
  ]) expect(validWidget(value)).toBe(false);
  for (const rows of [null, [], [null], [row, row], [{ ...row, extra: true }],
    Array.from({ length: 5 }, (_, i) => ({ ...row, label: String(i) })),
    [{ ...share, of: ["AgentMessage"] }], [{ ...share, of: undefined }],
    ...[null, [], [null], "PostToolUse", ["Unknown"], [...row.count, ...row.count], activityKinds.slice(0, 9)]
      .flatMap(kinds => [[{ ...row, count: kinds }], [{ ...share, of: kinds }]]),
  ]) expect(validWidget({ ...widget, views: [{ ...view, rows }] })).toBe(false);
});
