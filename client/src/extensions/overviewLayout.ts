import { createMemo } from "solid-js";
import { setSetting, text } from "../store/settings";
import { overviewBlocks } from "./overview";
import { extensionEnabled, setExtensionEnabled } from "./registry";

const key = "client/overviewLayout";
const order = ["metrics", "machines", "sessions", "limits"] as const;
export type OverviewPart = typeof order[number];

interface Layout {
  order: readonly OverviewPart[];
  wide: Record<OverviewPart, boolean>;
  hidden: { metrics: boolean; sessions: boolean };
}
const standard: Layout = {
  order,
  wide: { metrics: true, machines: true, sessions: false, limits: false },
  hidden: { metrics: false, sessions: false },
};

// The preference has no package IDs and cannot enable an extension. Require
// exactly one entry per supported block. Ignore malformed or future layouts.
export function readLayout(value: string): Layout {
  if (!value || value.length > 512) return standard;
  try {
    const data = JSON.parse(value);
    if (data?.version === 1 && Array.isArray(data.order) && data.order.length === order.length &&
        order.every(id => data.order.includes(id) && typeof data.wide?.[id] === "boolean") &&
        typeof data.hidden?.metrics === "boolean" && typeof data.hidden.sessions === "boolean") {
      const { metrics, machines, sessions, limits } = data.wide;
      return { order: data.order, wide: { metrics, machines, sessions, limits },
        hidden: { metrics: data.hidden.metrics, sessions: data.hidden.sessions } };
    }
  } catch { /* use the shipped responsive layout */ }
  return standard;
}

export function overviewLayout() {
  const layout = createMemo(() => readLayout(text(key)));
  const save = (change: Partial<Layout>) => setSetting(key, JSON.stringify({ version: 1, ...layout(), ...change }));
  const items = () => layout().order;
  const wide = (id: OverviewPart) => layout().wide[id];
  const visible = (id: OverviewPart) => id === "machines" || id === "limits"
    ? extensionEnabled(overviewBlocks[id]) : !layout().hidden[id];
  return {
    items, wide, visible,
    arranged: () => !visible("sessions") || order.some((id, i) => items()[i] !== id || wide(id) !== standard.wide[id]),
    reset: () => setSetting(key, ""),
    show: (id: OverviewPart, on: boolean) => id === "machines" || id === "limits"
      ? setExtensionEnabled(overviewBlocks[id], on) : save({ hidden: { ...layout().hidden, [id]: !on } }),
    resize: (id: OverviewPart) => save({ wide: { ...layout().wide, [id]: !wide(id) } }),
    move(id: OverviewPart, by: -1 | 1) {
      const parts = [...items()];
      const from = parts.indexOf(id);
      const to = from + by;
      if (from < 0 || !parts[to]) return Promise.resolve(false);
      [parts[from], parts[to]] = [parts[to], parts[from]];
      return save({ order: parts });
    },
  };
}
