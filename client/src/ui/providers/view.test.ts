import { describe, expect, it } from "vitest";
import { orderedNodes, validView, type View } from "./view";

const row = { label: "Total", value: "" };
const action = { id: "show", label: "Show" };
const base: View = { revision: 1, title: "Stats", rows: [row], actions: [action] };
const node = { id: "source", label: "A", after: [] };

describe("provider view contract", () => {
  it("accepts minimal views and bounded Unicode content", () => {
    expect(validView({ ...base, rows: [], actions: [] })).toBe(true);
    const label = "🌟".repeat(96);
    const id = "a".repeat(62);
    expect(validView({
      revision: Number.MAX_SAFE_INTEGER, title: label,
      rows: Array(12).fill({ label, value: "🌟".repeat(256) }),
      actions: Array.from({ length: 8 }, (_, i) => ({ id: id + "." + i, label, input: label })),
      graph: Array.from({ length: 12 }, (_, i) => ({
        id: id + i, label, after: Array.from({ length: i }, (_, j) => id + j),
      })),
    })).toBe(true);
    expect(validView({ ...base, rows: [row, { ...row, value: "  spaces  " }] })).toBe(true);
  });

  it("rejects malformed, oversized and extra fields", () => {
    for (const revision of [0, -1, 1.5, 2 ** 53, "2", NaN]) expect(validView({ ...base, revision })).toBe(false);
    for (const view of [
      null, {}, [base], { ...base, style: "display:none" }, { ...base, rows: Array(13).fill(row) },
      { ...base, rows: [{ ...row, value: "x".repeat(257) }] }, { ...base, rows: [{ ...row, url: "" }] },
      { ...base, actions: [action, action] }, { ...base, actions: [{ ...action, input: undefined }] },
      { ...base, actions: Array.from({ length: 9 }, (_, i) => ({ ...action, id: String(i) })) },
      { ...base, actions: [{ ...action, submit: true }] }, { ...base, graph: [{ ...node, data: {} }] },
    ]) expect(validView(view)).toBe(false);
    for (const id of ["", "a_b", "AB", "x/y", "a".repeat(65)]) {
      expect(validView({ ...base, actions: [{ ...action, id }] })).toBe(false);
      expect(validView({ ...base, graph: [{ ...node, id }] })).toBe(false);
    }
  });

  it("rejects control text, hidden direction changes and lone surrogates", () => {
    const controls = ["\n", "\u007f", "\u061c", "\u200f", "\u202e", "\u2067", "\ufeff", "\ud800"];
    for (const value of controls) expect(validView({ ...base, rows: [{ ...row, value }] })).toBe(false);
    for (const label of ["", " A", "B ", "\u3000", "🌟".repeat(97), ...controls]) {
      expect(validView({ ...base, title: label })).toBe(false);
      expect(validView({ ...base, rows: [{ ...row, label }] })).toBe(false);
      expect(validView({ ...base, actions: [{ ...action, input: label }] })).toBe(false);
      expect(validView({ ...base, graph: [{ ...node, label }] })).toBe(false);
    }
  });

  it("allows forward dependencies, rejects missing, repeated and cyclic edges", () => {
    const child = { id: "result", label: "B", after: ["source"] };
    const end = { id: "end", label: "C", after: ["result", "source"] };
    const valid = [end, child, node];
    expect(validView({ ...base, graph: valid })).toBe(true);
    expect(orderedNodes(valid)).toEqual([node, child, end]);
    for (const graph of [
      null, undefined, [], [node, node], [child, end], [{ ...node, after: ["source"] }],
      [child, { ...node, after: ["result"] }], [child, node, { ...end, after: ["source", "source"] }],
      [child, node, { ...end, after: Array(1) }],
      Array.from({ length: 13 }, (_, i) => ({ ...node, id: String(i) })),
    ]) expect(validView({ ...base, graph })).toBe(false);
  });
});
