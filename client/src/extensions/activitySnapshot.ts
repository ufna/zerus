import { createSignal } from "solid-js";
import { settingsAvailable, setSetting, text } from "../store/settings";
import { ACTIVITY_WINDOW_LIMIT, type ActivityBreakdown } from "./activityBreakdown";

// A single device preference belongs to the viewer. Neither the processor
// nor the package gets the saved comparison, a storage key or a write API.
const key = "client/activitySnapshot";
export const snapshotText = () => settingsAvailable() ? text(key) : "";
const [snapshotBusy, setBusy] = createSignal(false);
export { snapshotBusy };
export type Snapshot = ActivityBreakdown & { version: 1; at: number };

export function parseSnapshot(raw: string): Snapshot | undefined {
  if (!raw || raw.length > 256) return;
  try {
    const s = JSON.parse(raw);
    if (s?.version !== 1 || Object.keys(s).length !== 7 || !Number.isSafeInteger(s.at) ||
        s.at < 0 || s.at > 8640000000000000 || typeof s.truncated !== "boolean") return;
    const counts = [s.prompts, s.replies, s.tools, s.other];
    if (!counts.every(n => Number.isSafeInteger(n) && n >= 0)) return;
    const total = counts.reduce((a, b) => a + b, 0);
    if (total > 0 && total <= ACTIVITY_WINDOW_LIMIT) return s;
  } catch { /* An unsupported value can still be cleared from Settings. */ }
}

export async function changeSnapshot(expected: string, value: ActivityBreakdown | null): Promise<boolean> {
  if (!settingsAvailable() || snapshotBusy() || expected !== snapshotText()) return false;
  const next = value === null ? "" : JSON.stringify({
    version: 1, at: Date.now(), prompts: value.prompts, replies: value.replies,
    tools: value.tools, other: value.other, truncated: value.truncated,
  });
  if (value !== null && !parseSnapshot(next)) return false;
  setBusy(true);
  try { return await setSetting(key, next) && snapshotText() === next; }
  catch { return false; }
  finally { setBusy(false); }
}
