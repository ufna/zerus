import { describe, expect, it } from "vitest";
import { orderedNodes, validDocument, validView, type View } from "./view";

const row = { label: "Total", value: "" };
const action = { id: "show", label: "Show" };
const base: View = { revision: 1, title: "Stats", rows: [row], actions: [action] };
const node = { id: "source", label: "A", after: [] };

describe("provider view contract", () => {
  it("allows document actions only on pages and keeps them separate from edits, choices and graph commands", () => {
    const field = { ...action, input: "Source", document: { maxBytes: 65_536 } };
    const page = { ...base, actions: [field] };
    expect(validView(page, "page")).toBe(true);
    expect(validView(page, "tab")).toBe(false);
    expect(validView({ ...base, actions: [{ ...field, document: { maxBytes: 1 } }] })).toBe(true);
    for (const document of [undefined, null, {}, { maxBytes: 1, path: "" },
      ...[true, "1", 0, -1, 1.5, 65_537, NaN].map(maxBytes => ({ maxBytes }))]) {
      expect(validView({ ...base, actions: [{ ...field, document }] })).toBe(false);
    }
    for (const invalid of [{ ...action, document: field.document }, { ...field, input: "" },
      { ...field, choices: [{ value: "1", label: "One" }] }, { ...field, edit: { initial: "", max: 1 } }]) {
      expect(validView({ ...base, actions: [invalid] })).toBe(false);
    }
    const graphEdit = { action: field.id, max: 1, editable: [node.id] };
    expect(validView({ ...page, graph: [node], graphEdit })).toBe(false);
    expect(validView({ ...base, graph: [node], graphEdit,
      actions: [{ ...action, input: "Edit" }, { ...field, id: "document" }] })).toBe(true);
  });

  it("bounds document UTF-8 bytes and allows only the intended whitespace controls", () => {
    expect(validDocument(" \t\r\n ", 5)).toBe(true);
    expect(validDocument("🌊".repeat(16_384), 65_536)).toBe(true);
    expect(validDocument("🌊", 3)).toBe(false);
    expect(validDocument("Я", 1)).toBe(false);
    for (const value of ["", null, 0, "\ufeff", "\u061c", "\u200b", "\u200f", "\u2028", "\u202e",
      "\u2060", "\u206f", "\ud800", "\udfff", "\ud800\t\udc00", "x\ufeffy"]) {
      expect(validDocument(value, 65_536)).toBe(false);
    }
    for (let i = 0; i <= 159; ++i) {
      if (i < 32 || i >= 127) expect(validDocument("a" + String.fromCharCode(i), 8)).toBe([9, 10, 13].includes(i));
    }
  });

  it("allows several bounded text edits and keeps graph actions and choices distinct", () => {
    const edit = { initial: "🌊".repeat(480), max: 480 };
    const field = { ...action, input: "Name", edit };
    const shorter = { ...field, id: "another", edit: { initial: "", max: 1 } };
    expect(validView({ ...base, actions: [field, shorter] })).toBe(true);
    for (const invalid of [null, {}, { initial: "" }, { max: 1 }, { ...edit, extra: 1 },
      ...[true, false, "4", 0, 481, 1.5].map(max => ({ max, initial: "" })),
      ...[null, 4, " bad", "bad ", "x".repeat(481), "a\nb", "a\u200bb", "a\u00adb", "a\u00a0b"]
        .map(initial => ({ ...edit, initial }))]) {
      expect(validView({ ...base, actions: [{ ...field, edit: invalid }] })).toBe(false);
    }
    expect(validView({ ...base, actions: [{ ...action, edit }] })).toBe(false);
    expect(validView({ ...base, actions: [{ ...field, choices: [{ value: "1", label: "One" }] }] })).toBe(false);
    const graphEdit = { action: field.id, max: 1, editable: [node.id] };
    expect(validView({ ...base, graph: [node], graphEdit, actions: [field] })).toBe(false);
    expect(validView({ ...base, graph: [node], graphEdit, actions: [{ ...action, input: "Edit" }, shorter] })).toBe(true);
  });

  it("accepts only distinct, bounded picker labels and values on input actions", () => {
    const option = { value: "1", label: "One" };
    const pick = (choices: unknown) => ({ ...base, actions: [{ ...action, input: "Day", choices }] });
    expect(validView(pick([option]))).toBe(true);
    for (const choices of [[], null, [null], [option, { ...option, value: "2" }],
      [option, { ...option, label: "Two" }], [{ ...option, value: " a" }], [{ ...option, code: 4 }],
      Array.from({ length: 65 }, (_, i) => ({ label: String(i), value: String(i) }))]) {
      expect(validView(pick(choices))).toBe(false);
    }
    expect(validView({ ...base, actions: [{ ...action, choices: [option] }] })).toBe(false);
  });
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

  it("only expands the bound for a validated editor over earlier nodes", () => {
    const graph = Array.from({ length: 64 }, (_, n) => ({
      id: String(n).padStart(8, "0"), label: "🌊".repeat(96),
      after: Array.from({ length: Math.min(8, n) }, (_, i) => String(i).padStart(8, "0")).reverse(),
    }));
    const editor = { action: "show", max: 8, editable: [graph[63].id, graph[0].id] };
    const view = { ...base, graph, actions: [{ ...action, input: "Sources" }], graphEdit: editor };
    expect(validView(view)).toBe(true);
    const inspect = { max: 8, editable: [] };
    expect(validView({ ...view, graphEdit: inspect, actions: [] })).toBe(true);
    const choices = graph.slice(0, -1).map(item => item.id).reverse();
    const allowed = [{ id: graph[63].id, choices }, { id: graph[0].id, choices: [] }];
    expect(validView({ ...view, graphEdit: { ...editor, allowed } })).toBe(true);
    for (const invalid of [
      { ...view, graph: undefined }, { ...base, graphEdit: editor }, { ...view, actions: [action] },
      { ...view, graph: [...graph, node] },
      { ...view, graph: graph.map((item, i) => i === 9 ? { ...item, id: "123456789" } : item) },
      { ...view, graph: [graph[1], graph[0], ...graph.slice(2)] }, { ...view, graphEdit: undefined },
    ]) expect(validView(invalid)).toBe(false);
    for (const malformed of [
      null, {}, { ...editor, extra: true }, { ...editor, action: "missing" },
      { ...inspect, action: undefined }, { ...inspect, allowed: [] }, { ...inspect, max: 7 },
      { ...inspect, editable: [graph[63].id] },
      ...[true, 0, 1.5, 7, 9, "8"].map(max => ({ ...editor, max })),
      ...[null, [], [graph[0].id, graph[0].id], ["unknown"]].map(editable => ({ ...editor, editable })),
      ...[null, [], [...allowed].reverse(), ...[
        choices.slice(0, -1), [...choices.slice(1), choices[1]], ["absent"], [graph[63].id], Array(8),
      ].map(bad => [{ ...allowed[0], choices: bad }, allowed[1]]),
      [allowed[0], { ...allowed[1], choices: [graph[1].id] }],
      [allowed[0], { ...allowed[1], extra: true }]].map(allowed => ({ ...editor, allowed })),
    ]) expect(validView({ ...view, graphEdit: malformed })).toBe(false);
  });
});
