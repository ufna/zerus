type Node = { id: string; label: string; after: string[] };
export type View = {
  revision: number;
  title: string;
  rows: { label: string; value: string }[];
  actions: { id: string; label: string; input?: string }[];
  graph?: Node[];
};

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function id(value: unknown): value is string {
  return typeof value === "string" && /^[a-z0-9.-]{1,64}$/.test(value);
}

function text(value: unknown, limit: number): value is string {
  // Allow astral characters. Reject lone surrogates, including escaped ones from JSON.
  return typeof value === "string" && value.length <= limit * 2 &&
    !/[\p{Cc}\p{Cs}\u061C\u200B-\u200F\u2028-\u202E\u2060-\u206F\uFEFF]/u.test(value) &&
    [...value].length <= limit;
}

export const inputLimit = 96;
export function validInput(value: unknown): value is string {
  return text(value, inputLimit) && value.length > 0 && !/^\p{White_Space}|\p{White_Space}$/u.test(value);
}

// Stable topological order. A reference outside the graph also prevents progress.
export function orderedNodes(nodes: Node[]): Node[] | undefined {
  const ordered = new Map<string, Node>();
  while (ordered.size < nodes.length) {
    const next = nodes.find(node => !ordered.has(node.id) && node.after.every(key => ordered.has(key)));
    if (!next) return;
    ordered.set(next.id, next);
  }
  return [...ordered.values()];
}

function validGraph(value: unknown): value is Node[] {
  if (!Array.isArray(value) || !value.length || value.length > 12) return false;
  const ids = new Set<string>();
  for (const node of value) {
    if (!exact(node, "id", "label", "after") || !id(node.id) || ids.has(node.id) || !validInput(node.label) ||
        !Array.isArray(node.after) || node.after.length >= value.length ||
        new Set(node.after).size !== node.after.length) return false;
    for (const key of node.after) if (!id(key)) return false;
    ids.add(node.id);
  }
  return !!orderedNodes(value);
}

export function validView(value: unknown): value is View {
  const graph = value != null && Object.hasOwn(value, "graph");
  if (!exact(value, "revision", "title", "rows", "actions", ...(graph ? ["graph"] : [])) ||
      typeof value.revision !== "number" || !Number.isSafeInteger(value.revision) || value.revision < 1 ||
      !validInput(value.title) || !Array.isArray(value.rows) || value.rows.length > 12 ||
      !Array.isArray(value.actions) || value.actions.length > 8) return false;
  for (const row of value.rows) {
    if (!exact(row, "label", "value") || !validInput(row.label) || !text(row.value, 256)) return false;
  }
  const ids = new Set<string>();
  for (const action of value.actions) {
    const input = action != null && Object.hasOwn(action, "input");
    if (!exact(action, "id", "label", ...(input ? ["input"] : [])) ||
        !id(action.id) || ids.has(action.id) || !validInput(action.label) ||
        (input && !validInput(action.input))) return false;
    ids.add(action.id);
  }
  return !graph || validGraph(value.graph);
}
