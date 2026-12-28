import { invoke } from "@tauri-apps/api/core";
import { boardUuid, validBoardToken, type BoardProvider } from "./boards";
import { validPackageId } from "./packages";

// Legacy receipts stay readable even without the originating package.
type Assignment = BoardProvider & {
  epoch: string; revision: number; task: string; memberId: string; attempt: number; stage: number; round: number;
};
type HandoffSource = Assignment & { project: string; team: string };
export type Handoff = {
  source: HandoffSource; title: string; requestId: string; status: "queued" | "created" | "refused" | "unknown";
};
type Page = { items: Handoff[]; next?: number };
const positive = (v: number) => Number.isSafeInteger(v) && v > 0;
const bounded = (s: string, limit: number) => typeof s === "string" && s.length <= limit && !!s.trim() &&
  !/[\p{Cc}\u2028-\u202e\u2066-\u2069]/u.test(s);
function valid(item: Handoff) {
  const s = item?.source;
  return !!s && boardUuid(item.requestId) && bounded(item.title, 512) &&
    ["queued", "created", "refused", "unknown"].includes(item.status) &&
    validPackageId(s.id) && validBoardToken(s.digest) && validBoardToken(s.epoch) &&
    positive(s.packageRevision) && positive(s.revision) && positive(s.attempt) &&
    positive(s.stage) && s.stage <= 12 && positive(s.round) && s.round <= 8 &&
    typeof s.task === "string" && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(s.task) &&
    boardUuid(s.memberId) && bounded(s.project, 128) && boardUuid(s.team);
}

const sameAttempt = (a: Assignment, b: Assignment) => a.id === b.id && a.epoch === b.epoch && a.task === b.task &&
  a.memberId === b.memberId && a.attempt === b.attempt && a.stage === b.stage && a.round === b.round;
const sameSource = (a: HandoffSource, b: HandoffSource) => sameAttempt(a, b) &&
  a.project === b.project && a.team === b.team && a.digest === b.digest &&
  a.packageRevision === b.packageRevision && a.revision === b.revision;

export async function checkHandoff(original: Handoff) {
  if (!valid(original) || original.status !== "unknown") throw "invalid";
  const requestId = original.requestId;
  const row = await invoke<Handoff>("extension_team_handoff", { request: { op: "check", requestId } });
  if (!valid(row) || row.requestId !== requestId || !sameSource(row.source, original.source) ||
    row.title !== original.title) throw "invalid";
  return row;
}

export async function handoffHistory(before?: number) {
  const request = before === undefined ? { op: "history" } : { op: "history", before };
  const page = await invoke<Page>("extension_team_handoff", { request });
  if (!Array.isArray(page?.items) || page.items.length > 20 || !page.items.every(valid) ||
    new Set(page.items.map(row => row.requestId)).size !== page.items.length ||
    page.next !== undefined && (!positive(page.next) || before !== undefined && page.next >= before)) throw "invalid";
  return page;
}

export type PlannerExport = { boards: number; events: number; handoffs: number };

// The native dialog owns the destination. No file contents or path cross IPC.
export async function exportPlannerHistory() {
  const result = await invoke<PlannerExport | null>("extension_planner_export");
  if (result === null) return null;
  if (!result || ![result.boards, result.events, result.handoffs].every(n => Number.isSafeInteger(n) && n >= 0)) throw "invalid";
  return result;
}
