import { activityKinds } from "./activityKinds";

export type WidgetPlacement = "inspector" | "tab";
export type WidgetRow = { label: string; count: string[]; of?: string[] };
export type WidgetView = { name: string; rows: WidgetRow[] };
export type Widget = { title: string; placements: WidgetPlacement[]; views: WidgetView[] };

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

// Match Rust trim and chars().count(), including non-BMP text. Lone
// surrogate escapes can reach the renderer through JSON.parse.
function displayText(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 128 &&
    !/^\p{White_Space}|\p{White_Space}$|[\p{Cc}\p{Cs}\u200B-\u200F\u2028-\u202E\u2060-\u206F\uFEFF]/u.test(value) &&
    [...value].length <= 64;
}

function choices(value: unknown, allowed: readonly string[], limit: number): value is string[] {
  if (!Array.isArray(value) || !value.length || value.length > limit || new Set(value).size !== value.length) return false;
  for (const item of value) if (!allowed.includes(item)) return false;
  return true;
}

// Each row is an independent count or share. Rows and views may reuse
// event kinds, but a single count cannot count the same kind twice.
export function validWidget(value: unknown): value is Widget {
  if (!exact(value, "title", "placements", "views") || !displayText(value.title)) return false;
  const { placements, views } = value;
  if (!choices(placements, ["inspector", "tab"], 2) ||
      !Array.isArray(views) || !views.length || views.length > 4) return false;
  const names = new Set<string>();
  for (const view of views) {
    if (!exact(view, "name", "rows") || !displayText(view.name) || names.has(view.name) ||
        !Array.isArray(view.rows) || !view.rows.length || view.rows.length > 4) return false;
    names.add(view.name);
    const labels = new Set<string>();
    for (const row of view.rows) {
      const share = row != null && Object.hasOwn(row, "of");
      if (!exact(row, "label", "count", ...(share ? ["of"] : [])) ||
          !displayText(row.label) || labels.has(row.label) || !choices(row.count, activityKinds, 8)) return false;
      labels.add(row.label);
      const total = row.of;
      if (share && (!choices(total, activityKinds, 8) || !row.count.every(kind => total.includes(kind)))) return false;
    }
  }
  return true;
}

export function widgetFields(widget: Widget): string[] {
  return [widget.title, ...widget.placements, ...widget.views.flatMap(view => [
    view.name, ...view.rows.flatMap(row => [row.label, ...row.count, ...(row.of ?? [])]),
  ])];
}
