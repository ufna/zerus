import { invoke } from "@tauri-apps/api/core";
import { batch, createSignal } from "solid-js";
import { platform } from "../store/shortcuts";
import { extensionsPaused } from "./diagnostics";
import { packages, validPackageId } from "./packages";
import { serviceText, serviceViews, type Surface } from "./serviceViews";

type Pin = { generation: string; revision: number };
type Start = { folder: string; account: string; tag: string };
export interface Resident {
  id: string;
  sha256: string;
  pin: Pin;
  enabled: boolean;
  target: { name: string; sessionId: string; runId: string; conversationId: string };
  status: "waiting" | "paused" | "idle" | "busy" | "offline" | "fault";
  page: Surface;
  tab: Surface;
  pending: { text: string; token: string; start?: Start } | null;
  admitted: boolean;
  last: { outcome: "accepted" | "refused" | "unknown"; token: string; start?: true; session?: string } | null;
}
export type ResidentChange = { op: "act"; id: number } | { op: "approve" | "start" | "reject" | "revoke" };
type Request = { op: "list" } | { op: "act"; pin: Pin; id: number } |
  { op: "approve" | "start"; pin: Pin; token: string } | { op: "reject" | "revoke"; pin: Pin };
type Issue = "unavailable" | "unknown" | "stale" | "busy" | "invalid";

const uuid = (id: unknown) => typeof id === "string" && /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(id)
  && id !== "00000000-0000-0000-0000-000000000000";

const invalidPart = (part: string) => !part || part === "." || part === "..";

function sessionName(value: unknown) {
  const name = serviceText(value, 256);
  if (name.includes("\\") || name.split("/").some(invalidPart)) throw Error("invalid");
  return name;
}

// A malformed start must never fall back to a message. Keep only the fields
// the person can review. The native host owns the exact directory identity.
function proposal(pending: Resident["pending"], source: string): Resident["pending"] {
  if (!pending) return null;
  const { token } = pending;
  const text = serviceText(pending.text, 512);
  if (!("start" in pending)) return { token, text };
  const start = pending.start;
  if (!source.startsWith("codex/") || !start || typeof start !== "object"
    || Array.isArray(start) || start.tag !== `service-${token}`)
    throw Error("invalid");
  const folder = serviceText(start.folder, 1024);
  const account = serviceText(start.account, 128);
  if (!folder.startsWith("/") || (folder !== "/" && folder.slice(1).split("/").some(invalidPart))
    || account.startsWith("-")) throw Error("invalid");
  return { token, text, start: { folder, account, tag: start.tag } };
}

function receipt(last: Resident["last"]): Resident["last"] {
  if (!last) return null;
  const { token, outcome } = last;
  if (!("start" in last) && !("session" in last)) return { token, outcome };
  if (last.start !== true) throw Error("invalid");
  if (!("session" in last)) return { token, outcome, start: true };
  const session = sessionName(last.session);
  if (outcome !== "accepted" || !session.startsWith("codex/")) throw Error("invalid");
  return { token, outcome, start: true, session };
}

export function residentEntries(value: unknown): Resident[] {
  const { entries } = value as { entries: Resident[] };
  if (!Array.isArray(entries) || entries.length > 4) throw Error("invalid");
  const seen = new Set<string>();
  return entries.map(({ id, sha256, enabled, pin, target, status, page, tab, pending, admitted, last }) => {
    if (!validPackageId(id) || id.length > 80 || /^(review|studio|zerus)\./.test(id)
      || typeof sha256 !== "string" || !/^[0-9a-f]{64}$/.test(sha256)
      || typeof enabled !== "boolean" || !uuid(pin.generation) || seen.has(pin.generation)
      || !Number.isSafeInteger(pin.revision) || pin.revision < 1
      || !uuid(target.sessionId) || !uuid(target.runId) || !uuid(target.conversationId)
      || !["waiting", "paused", "idle", "busy", "offline", "fault"].includes(status)
      || (!enabled && (status !== "fault" || pending !== null))
      || typeof admitted !== "boolean" || (admitted && !pending)
      || (pending !== null && (!uuid(pending.token) || pending.token === last?.token || last?.outcome === "unknown"))
      || (last !== null && (!uuid(last.token) || !["accepted", "refused", "unknown"].includes(last.outcome)))) throw Error("invalid");
    seen.add(pin.generation);
    const { sessionId, runId, conversationId } = target;
    return {
      id, sha256, enabled, status, admitted,
      pin: { generation: pin.generation, revision: pin.revision },
      target: { name: sessionName(target.name), sessionId, runId, conversationId },
      ...serviceViews(page, tab),
      pending: proposal(pending, target.name),
      last: receipt(last),
    };
  });
}

// Never echo the proposal, target or guest labels as authority. Native code
// reopens this exact generation and revision before confirming or applying.
function requestFor(item: Resident, view: Surface, change: ResidentChange): Request | undefined {
  const { enabled, pin, pending, admitted, last, status } = item;
  if (!enabled) return;
  if (change.op === "revoke") return { op: "revoke", pin };
  if (admitted || last?.outcome === "unknown" || status === "fault" || status === "paused") return;
  if (change.op === "reject" && pending) return { op: "reject", pin };
  if (pending && status === "idle" && change.op === (pending.start ? "start" : "approve"))
    return { op: change.op, pin, token: pending.token };
  if (change.op === "act" && !pending && view.actions.some(a => a.id === change.id))
    return { op: "act", pin, id: change.id };
}

function createResidents(available: () => boolean, send: (request: Request) => Promise<unknown>) {
  const [entries, setEntries] = createSignal<Resident[]>([]);
  const [issue, setIssue] = createSignal<Issue>();
  const [reading, setReading] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  let discovery: Promise<void> | undefined;
  let epoch = 0;

  function apply(value: unknown) {
    const next = residentEntries(value);
    // Keep focus on unchanged cards when another service advances.
    setEntries(previous => {
      const current = next.map(item =>
        previous.find(old => old.pin.generation === item.pin.generation && JSON.stringify(old) === JSON.stringify(item)) ?? item);
      return previous.length === current.length && current.every((item, i) => previous[i] === item) ? previous : current;
    });
    setIssue(undefined);
  }
  function reset() {
    epoch++;
    batch(() => { setEntries([]); setIssue(undefined); });
  }
  function refresh() {
    if (!available() || saving()) return;
    if (discovery) return discovery;
    const generation = epoch;
    setReading(true);
    discovery = send({ op: "list" }).then(value => {
      if (available() && generation === epoch) apply(value);
    }).catch(() => {
      if (available() && generation === epoch) setIssue("unavailable");
    }).finally(() => {
      discovery = undefined;
      setReading(false);
      if (generation !== epoch && available()) void refresh();
    });
    return discovery;
  }

  function can(item: Resident, view: Surface, change: ResidentChange) {
    return available() && !saving() && !issue() && entries().includes(item) &&
      (view === item.page || view === item.tab) && !!requestFor(item, view, change);
  }

  async function change(item: Resident, view: Surface, action: ResidentChange, visible: () => boolean) {
    if (discovery) await discovery;
    if (!visible() || !can(item, view, action)) return;
    const request = requestFor(item, view, action)!;
    const generation = epoch;
    setSaving(true);
    let cancelled = false;
    try {
      const result = await send(request);
      if (available() && generation === epoch) apply(result);
    } catch (reason) {
      // Never replay an operation, even after an uncertain IPC result.
      cancelled = reason === "cancelled";
      if (available() && generation === epoch && !cancelled)
        setIssue(reason === "stale" || reason === "busy" || reason === "invalid" ? reason : "unknown");
    } finally {
      setSaving(false);
      if (generation !== epoch || cancelled) void refresh();
    }
  }
  return { available, entries, issue, reading, saving, refresh, reset, can, change };
}

export const residents = createResidents(
  () => platform === "linux" && packages.supported() && !extensionsPaused(),
  request => invoke("extension_resident", { request }),
);
