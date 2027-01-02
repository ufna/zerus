import { invoke } from "@tauri-apps/api/core";
import { batch, createSignal } from "solid-js";
import { inTauri } from "../bridge";
import { modelServers } from "../store/modelServers";
import { validInput } from "../ui/providers/view";
import { extensionsPaused } from "./diagnostics";
import { checkedTargets, sessionOwnerLimit, sessionTargetLimit, validPlacement,
  type Placement, type ProviderModels, type SessionTarget } from "./providerTargets";
import { publishInstalledProviders, sameInstallation, validProviderId } from "./providerWorkspace";

type SessionAccess = {
  targets: number;
  phase: "ready" | "enrolling" | "active" | "renewing" | "closing" | "expired" | "ended" | "unavailable";
  expires: number | null;
  renewUntil?: number;
  placements?: readonly Placement[];
  resultTextBytes?: 384;
  documentBytes?: 65_536;
  interrupt?: 1;
  operationLimit?: number;
};
export type InstalledProvider = {
  id: string;
  name: string;
  generation: string;
  digest: string;
  enabled: boolean;
  session?: SessionAccess;
};
type Inventory = {
  available: boolean;
  reason?: "operator" | "platform" | "runtime";
  providers: InstalledProvider[];
};
type Change = "enable" | "renew" | "disable" | "remove";
type Request = { op: "list" | "add" } | { op: Change; id: string; generation: string; targets?: SessionTarget[] };
export type ProviderIssue = "invalid" | "destination" | "server_destination" | "duplicate" | "limit" | "stale" | "busy" | "unavailable" |
  "store" | "read" | "unknown" | "enrolling" | "closing" | "recovered" | "settings_unsupported" | "renew_unsupported" | "renew_unavailable";
export const providerLimit = 4;
export const defaultOperationLimit = 128;

// Disable remains available during a partial extension. Only a fresh
// installation can start a new session approval.
export function providerAction(item: InstalledProvider): "enable" | "disable" | undefined {
  switch (item.session?.phase) {
    case undefined: return item.enabled ? "disable" : "enable";
    case "ready": return "enable";
    case "unavailable":
    case "ended": return;
    default: return "disable";
  }
}

export function canRemoveProvider(item: InstalledProvider) {
  return !item.session || item.session.phase === "ready" || item.session.phase === "ended";
}

export function canRenewProvider(item: InstalledProvider) {
  const access = item.session;
  return (access?.phase === "active" || access?.phase === "renewing") &&
    !!access.expires && access.expires * 1000 > Date.now();
}

function sessionAccess(value: unknown, enabled: boolean): SessionAccess | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return;
  const { targets, phase, expires, renewUntil, placements, resultTextBytes, documentBytes, interrupt, operationLimit } = value as SessionAccess;
  if (resultTextBytes !== undefined && resultTextBytes !== 384) return;
  if (documentBytes !== undefined && documentBytes !== 65_536) return;
  if (interrupt !== undefined && interrupt !== 1) return;
  if (operationLimit !== undefined && (!Number.isInteger(operationLimit) || operationLimit < 1 || operationLimit > 10_000)) return;
  if (Object.keys(value).length !== 3 + Number(placements !== undefined) + Number(resultTextBytes !== undefined) +
      Number(documentBytes !== undefined) + Number(interrupt !== undefined) +
      Number(operationLimit !== undefined) + Number(phase === "renewing")) return;
  if (!Number.isInteger(targets) || targets < 1 || targets > sessionTargetLimit ||
      !["ready", "enrolling", "active", "renewing", "closing", "expired", "ended", "unavailable"].includes(phase) ||
      enabled !== (phase === "active") ||
      (expires === null) !== (phase === "ready" || phase === "unavailable") ||
      (expires !== null && (!Number.isSafeInteger(expires) || expires <= 0 || expires > 253402300799))) return;
  if (phase === "renewing" && (!expires || !renewUntil || !Number.isSafeInteger(renewUntil) ||
      renewUntil <= expires || renewUntil > Math.min(253402300799, expires + 86400))) return;
  const access = { targets, phase, expires, ...(renewUntil && { renewUntil }), ...(resultTextBytes && { resultTextBytes }),
    ...(documentBytes && { documentBytes }), ...(interrupt && { interrupt }),
    ...(operationLimit !== undefined && operationLimit !== defaultOperationLimit && { operationLimit }) };
  if (placements === undefined) return access;
  if (expires === null || !Array.isArray(placements) || placements.length !== targets) return;
  const checked: Placement[] = [];
  for (const row of placements) {
    if (!validPlacement(row) || Object.keys(row).length !== (row.name === undefined ? 2 : 3)) return;
    if (row.name !== undefined && (typeof row.name !== "string" || !row.name.startsWith(row.agent + "/") ||
      new TextEncoder().encode(row.name).length > 512 || /[\p{Cc}\p{Cf}\p{Cs}\u2028\u2029]/u.test(row.name))) return;
    checked.push({ agent: row.agent, computer: row.computer, ...(row.name && { name: row.name }) });
  }
  if (new Set(checked.map(row => row.computer)).size > sessionOwnerLimit) return;
  return { ...access, placements: checked };
}

export function providerInventory(value: unknown, previous?: Inventory): Inventory | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) return;
  const { available, reason, providers } = value as Inventory;
  if (typeof available !== "boolean" || !Array.isArray(providers) || providers.length > providerLimit ||
      Object.keys(value).length !== (reason === undefined ? 2 : 3) ||
      (reason !== undefined && (available || !["operator", "platform", "runtime"].includes(reason)))) return;
  const checked: InstalledProvider[] = [];
  for (const row of providers) {
    if (!row || Array.isArray(row)) return;
    const sessions = Object.hasOwn(row, "session");
    if (Object.keys(row).length !== (sessions ? 6 : 5)) return;
    const { id, name, generation, digest, enabled } = row;
    if (!validProviderId(id) || checked.some(p => p.id === id || p.generation === generation) ||
        !validInput(name) || [...name].length > 64 ||
        typeof generation !== "string" || !/^[0-9a-f]{32}$/.test(generation) ||
        typeof digest !== "string" || !/^[0-9a-f]{64}$/.test(digest) || typeof enabled !== "boolean") return;
    const session = sessions ? sessionAccess(row.session, enabled) : undefined;
    if (sessions && !session) return;
    // Keep an unchanged card, form and operation intact on unrelated changes.
    const item = { id, name, generation, digest, enabled, ...(session && { session }) };
    const same = previous?.providers.find(p => sameInstallation(p, item) && p.name === name && p.enabled === enabled &&
      p.session?.phase === session?.phase && p.session?.targets === session?.targets &&
      p.session?.expires === session?.expires && p.session?.renewUntil === session?.renewUntil &&
      p.session?.placements?.length === session?.placements?.length &&
      !session?.placements?.some((row, i) => row.agent !== p.session?.placements?.[i].agent ||
        row.computer !== p.session?.placements?.[i].computer || row.name !== p.session?.placements?.[i].name));
    checked.push(same ?? item);
  }
  return { available, reason, providers: checked };
}

// One writer per window, even if Settings closes during a native dialog.
// Picking a file, reviewing trust and confirming data loss all stay native.
const [inventory, setInventory] = createSignal<Inventory>();
const [pending, setPending] = createSignal<Request["op"]>();
const [issue, setIssue] = createSignal<ProviderIssue>();

// Refresh the native phase and pin once at expiry, including while the
// manager is closed. A local timer can neither end nor renew an approval.
let expiry: ReturnType<typeof setTimeout> | undefined;
function scheduleExpiry(started: number) {
  clearTimeout(expiry);
  let deadline = Infinity;
  for (const item of inventory()?.providers ?? []) {
    if ((item.session?.phase !== "active" && item.session?.phase !== "renewing") || !item.session.expires) continue;
    const at = item.session.expires * 1000;
    if (at > started) deadline = Math.min(deadline, at);
  }
  if (Number.isFinite(deadline)) expiry = setTimeout(() => void providerRegistry.refresh(),
    Math.min(2_147_483_647, Math.max(0, deadline - Date.now())));
}

function problemFor(error: unknown, op: Request["op"]): ProviderIssue {
  return error === "invalid" || error === "destination" || error === "settings_unsupported" || error === "duplicate" || error === "limit" ||
    error === "stale" || error === "busy" || error === "unavailable" || error === "store" ? error :
      op === "list" ? "read" : "unknown";
}

async function send(request: Request) {
  if (!inTauri() || pending()) return;
  const previous = inventory();
  const started = Date.now();
  batch(() => { setPending(request.op); setIssue(undefined); });
  try {
    const read = async (command: Request) => {
      const state = providerInventory(await invoke("local_provider", { request: command }), previous);
      if (!state) throw "unknown";
      return state;
    };
    let recovered: ProviderIssue | undefined;
    const next = await read(request).catch(async error => {
      // One owner may already have changed its grant when another disappears.
      // Keep the writer busy through one fresh list, never a second write.
      if (!("id" in request) || (request.op === "remove" && error !== "busy") ||
          !previous?.providers.some(item => item.id === request.id && item.session)) throw error;
      const fresh = await read({ op: "list" }).catch(() => { throw "unknown"; });
      const refreshed = fresh.providers.find(item => item.id === request.id);
      const phase = refreshed?.session?.phase;
      const reason = problemFor(error, request.op);
      if (request.op === "renew") {
        const before = previous.providers.find(item => item.id === request.id);
        if (reason === "unavailable") recovered = refreshed?.session?.phase === "active" && sameInstallation(before, refreshed) &&
          refreshed.session.expires === before?.session?.expires ? "renew_unavailable" : "recovered";
        else if (reason === "settings_unsupported") recovered = "renew_unsupported";
        else if (reason === "unknown") recovered = "recovered";
        else recovered = reason === "invalid" ? "stale" : reason;
      } else if (phase === "enrolling" && reason === "settings_unsupported") recovered = reason;
      else if (phase === "enrolling" || phase === "closing") recovered = phase;
      else if ((request.op === "enable" && phase === "active") || (request.op === "disable" && phase === "ended") ||
          reason === "unknown") recovered = "recovered";
      else recovered = reason === "invalid" || reason === "unavailable" ? "destination" : reason;
      return fresh;
    });
    if (recovered === "destination" && request.op === "enable" && request.targets?.some(target => target.server)) {
      recovered = "server_destination";
      await modelServers.recheckConfigured();
    }
    batch(() => {
      setIssue(recovered);
      setInventory(next);
      if (next.reason !== "operator")
        publishInstalledProviders(next.available ? next.providers.filter(item => item.enabled) : []);
    });
    return recovered ? undefined : next;
  } catch (error) {
    const problem = problemFor(error, request.op);
    batch(() => {
      setIssue(problem);
      // Do not retry a write, or reuse a possibly retired installation. A
      // failed change to one provider must not lose another provider's pin.
      if (request.op === "list" || ["stale", "unavailable", "store", "unknown"].includes(problem)) {
        setInventory(undefined);
        if (previous?.available) {
          const affected = "id" in request ? request.id : undefined;
          publishInstalledProviders(request.op === "list" ? [] :
            previous.providers.filter(item => item.enabled && item.id !== affected));
        }
      }
    });
  } finally {
    scheduleExpiry(started);
    setPending(undefined);
  }
}

// A user can open Extensions while the startup list is still in flight.
let reading: Promise<Inventory | undefined> | undefined;
export const providerRegistry = {
  inventory, pending, issue,
  refresh: () => reading ??= send({ op: "list" }).finally(() => { reading = undefined; }),
  async add() {
    const previous = inventory();
    if (!previous?.available || previous.providers.length >= providerLimit) return;
    const next = await send({ op: "add" });
    return next?.providers.find(item => !previous.providers.some(p => p.id === item.id));
  },
  change(op: Change, item: InstalledProvider, choices?: SessionTarget[], catalogs?: readonly (ProviderModels | undefined)[]) {
    const snapshot = inventory();
    if (!snapshot?.providers.includes(item) ||
        (op === "remove" ? !canRemoveProvider(item) : op === "renew" ? !canRenewProvider(item) : op !== providerAction(item)) ||
        ((op === "enable" || op === "renew") && (!snapshot.available || extensionsPaused()))) return;
    const request: Request = { op, id: item.id, generation: item.generation };
    if (choices !== undefined) {
      if (op !== "enable" || item.session?.phase !== "ready") return;
      const targets = checkedTargets(choices, item.session.targets, catalogs);
      if (!targets) return;
      request.targets = targets;
    }
    return send(request);
  },
};
