export type GraphNode = { id: string; label: string; after: string[] };
export type Choice = { label: string; value: string };
export type InputEdit = { initial: string; max: number };
export type InputDocument = { maxBytes: number };
export type GraphEdit = {
  action?: string;
  max: number;
  editable: string[];
  allowed?: { id: string; choices: string[] }[];
};
export type View = {
  revision: number;
  title: string;
  rows: { label: string; value: string }[];
  actions: { id: string; label: string; input?: string; choices?: Choice[]; edit?: InputEdit; document?: InputDocument }[];
  graph?: GraphNode[];
  graphEdit?: GraphEdit;
};

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function id(value: unknown): value is string {
  return typeof value === "string" && /^[a-z0-9.-]{1,64}$/.test(value);
}

// Allow astral characters. Reject lone surrogates, including escaped ones from JSON.
const hidden = /[\p{Cs}\u061C\u200B-\u200F\u2028-\u202E\u2060-\u206F\uFEFF]/u;

export function validLine(value: unknown, limit: number): value is string {
  return typeof value === "string" && value.length <= limit * 2 &&
    !/\p{Cc}/u.test(value) && !hidden.test(value) && [...value].length <= limit;
}

function documentLimit(limit: unknown): limit is number {
  return typeof limit === "number" && Number.isInteger(limit) && limit >= 1 && limit <= 65_536;
}

export function validDocument(value: unknown, limit: number): value is string {
  return documentLimit(limit) && typeof value === "string" && value.length > 0 && value.length <= limit &&
    !/(?![\t\n\r])\p{Cc}/u.test(value) && !hidden.test(value) && new TextEncoder().encode(value).length <= limit;
}

export const inputLimit = 96;
export function validInput(value: unknown, edit?: InputEdit): value is string {
  return validLine(value, edit?.max ?? inputLimit) && value.length > 0 &&
    !/^\p{White_Space}|\p{White_Space}$/u.test(value) && (!edit || !/(?! )[\p{C}\p{Z}]/u.test(value));
}

function validInputEdit(edit: unknown): edit is InputEdit {
  if (!exact(edit, "initial", "max") || typeof edit.initial !== "string" ||
      typeof edit.max !== "number" || !Number.isInteger(edit.max) || edit.max < 1 || edit.max > 480) return false;
  return edit.initial === "" || validInput(edit.initial, { initial: edit.initial, max: edit.max });
}

// Stable topological order. A reference outside the graph also prevents progress.
export function orderedNodes(nodes: GraphNode[]): GraphNode[] | undefined {
  const ordered = new Map<string, GraphNode>();
  while (ordered.size < nodes.length) {
    const next = nodes.find(node => !ordered.has(node.id) && node.after.every(key => ordered.has(key)));
    if (!next) return;
    ordered.set(next.id, next);
  }
  return [...ordered.values()];
}

function validGraph(value: unknown, editor: boolean): value is GraphNode[] {
  if (!Array.isArray(value) || !value.length || value.length > (editor ? 64 : 12)) return false;
  const ids = new Set<string>();
  for (const node of value) {
    if (!exact(node, "id", "label", "after") || !id(node.id) || ids.has(node.id) || !validInput(node.label) ||
        (editor && node.id.length > 8) ||
        !Array.isArray(node.after) || node.after.length >= value.length ||
        new Set(node.after).size !== node.after.length) return false;
    for (const key of node.after) if (!id(key) || (editor && !ids.has(key))) return false;
    ids.add(node.id);
  }
  return editor || !!orderedNodes(value);
}

function validEditor(value: unknown, nodes: GraphNode[], inputs: Set<string>): value is GraphEdit {
  const restricted = value != null && Object.hasOwn(value, "allowed");
  if (!exact(value, "max", "editable") &&
      !exact(value, "action", "max", "editable", ...(restricted ? ["allowed"] : []))) return false;
  const { action, max, editable, allowed } = value;
  if (typeof max !== "number" || !Number.isInteger(max) ||
      max < 1 || max > 8 || nodes.some(node => node.after.length > max) ||
      !Array.isArray(editable) || editable.length > nodes.length ||
      new Set(editable).size !== editable.length) return false;
  if (!editable.length) return !Object.hasOwn(value, "action");
  if (!id(action) || !inputs.has(action)) return false;
  const order = new Map(nodes.map((node, i) => [node.id, i]));
  for (const key of editable) if (!order.has(key)) return false;
  if (!restricted) return true;
  if (!Array.isArray(allowed) || allowed.length !== editable.length) return false;
  for (const [i, rule] of allowed.entries()) {
    if (!exact(rule, "id", "choices") || rule.id !== editable[i]) return false;
    const position = order.get(editable[i])!;
    const choices = rule.choices;
    if (!Array.isArray(choices) || choices.length > position || new Set(choices).size !== choices.length ||
        !nodes[position].after.every(key => choices.includes(key))) return false;
    for (const key of choices) if ((order.get(key) ?? position) >= position) return false;
  }
  return true;
}

export function validView(value: unknown, surface: "page" | "tab" = "page"): value is View {
  const graph = value != null && Object.hasOwn(value, "graph");
  const editor = value != null && Object.hasOwn(value, "graphEdit");
  if (!exact(value, "revision", "title", "rows", "actions", ...(graph ? ["graph"] : []),
        ...(editor ? ["graphEdit"] : [])) ||
      typeof value.revision !== "number" || !Number.isSafeInteger(value.revision) || value.revision < 1 ||
      !validInput(value.title) || !Array.isArray(value.rows) || value.rows.length > 12 ||
      !Array.isArray(value.actions) || value.actions.length > 8) return false;
  for (const row of value.rows) {
    if (!exact(row, "label", "value") || !validInput(row.label) || !validLine(row.value, 256)) return false;
  }
  const ids = new Set<string>();
  const inputs = new Set<string>();
  for (const action of value.actions) {
    const input = action != null && Object.hasOwn(action, "input");
    const choices = action != null && Object.hasOwn(action, "choices");
    const edit = action != null && Object.hasOwn(action, "edit");
    const file = action != null && Object.hasOwn(action, "document");
    if (!exact(action, "id", "label", ...(input ? ["input"] : []), ...(choices ? ["choices"] : []),
          ...(edit ? ["edit"] : []), ...(file ? ["document"] : [])) ||
        !id(action.id) || ids.has(action.id) || !validInput(action.label) ||
        (input && !validInput(action.input))) return false;
    ids.add(action.id);
    if (file) {
      if (surface !== "page" || !input || choices || edit || !exact(action.document, "maxBytes") ||
          !documentLimit(action.document.maxBytes)) return false;
    } else if (edit) {
      if (!input || choices || !validInputEdit(action.edit)) return false;
    } else if (choices) {
      const options = action.choices;
      if (!input || !Array.isArray(options) || !options.length || options.length > 64) return false;
      const labels = new Set<string>(), values = new Set<string>();
      for (const option of options) {
        if (!exact(option, "label", "value") || !validInput(option.label) || !validInput(option.value) ||
            labels.has(option.label) || values.has(option.value)) return false;
        labels.add(option.label);
        values.add(option.value);
      }
    } else if (input) inputs.add(action.id);
  }
  if (!graph) return !editor;
  return validGraph(value.graph, editor) && (!editor || validEditor(value.graphEdit, value.graph, inputs));
}
