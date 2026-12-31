import { invoke } from "@tauri-apps/api/core";
import { batch, createSignal } from "solid-js";
import { inTauri } from "../bridge";
import { validInput } from "../ui/providers/view";
import { extensionsPaused } from "./diagnostics";
import { publishInstalledProviders, validProviderId } from "./providerWorkspace";

type SessionAccess = {
  targets: number;
  phase: "ready" | "enrolling" | "active" | "closing" | "expired" | "ended" | "unavailable";
  expires: number | null;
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
type Change = "enable" | "disable" | "remove";
type Request = { op: "list" | "add" } | { op: Change; id: string; generation: string };
export type ProviderIssue = "invalid" | "duplicate" | "limit" | "stale" | "busy" | "unavailable" | "store" | "read" | "unknown";
export const providerLimit = 4;

// Pending activations and incomplete revocations share a single way out.
// Only a fresh installation can start a new session approval.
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

function sessionAccess(value: unknown, enabled: boolean): SessionAccess | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).length !== 3) return;
  const { targets, phase, expires } = value as SessionAccess;
  if (!Number.isInteger(targets) || targets < 1 || targets > 4 ||
      !["ready", "enrolling", "active", "closing", "expired", "ended", "unavailable"].includes(phase) ||
      enabled !== (phase === "active") ||
      (expires === null) !== (phase === "ready" || phase === "unavailable") ||
      (expires !== null && (!Number.isSafeInteger(expires) || expires <= 0 || expires > 253402300799))) return;
  return { targets, phase, expires };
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
    const same = previous?.providers.find(p => p.id === id && p.generation === generation &&
      p.digest === digest && p.name === name && p.enabled === enabled &&
      p.session?.phase === session?.phase && p.session?.targets === session?.targets &&
      p.session?.expires === session?.expires);
    checked.push(same ?? { id, name, generation, digest, enabled, ...(session && { session }) });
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
    if (item.session?.phase !== "active" || !item.session.expires) continue;
    const at = item.session.expires * 1000;
    if (at > started) deadline = Math.min(deadline, at);
  }
  if (Number.isFinite(deadline)) expiry = setTimeout(() => void providerRegistry.refresh(),
    Math.min(2_147_483_647, Math.max(0, deadline - Date.now())));
}

async function send(request: Request) {
  if (!inTauri() || pending()) return;
  const previous = inventory();
  const started = Date.now();
  batch(() => { setPending(request.op); setIssue(undefined); });
  try {
    const next = providerInventory(await invoke("local_provider", { request }), previous);
    if (!next) throw "unknown";
    batch(() => {
      setInventory(next);
      if (next.reason !== "operator")
        publishInstalledProviders(next.available ? next.providers.filter(item => item.enabled) : []);
    });
    return next;
  } catch (error) {
    const problem: ProviderIssue = error === "invalid" || error === "duplicate" || error === "limit" ||
      error === "stale" || error === "busy" || error === "unavailable" || error === "store" ? error :
        request.op === "list" ? "read" : "unknown";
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
  change(op: Change, item: InstalledProvider) {
    const snapshot = inventory();
    if (!snapshot?.providers.includes(item) ||
        (op === "remove" ? !canRemoveProvider(item) : op !== providerAction(item)) ||
        (op === "enable" && (!snapshot.available || extensionsPaused()))) return;
    return send({ op, id: item.id, generation: item.generation }).then(async result => {
      // The local fence may have committed while another process was
      // still using the operator. Read its new pin without retrying a write.
      if (!result && item.session && issue() === "busy") await providerRegistry.refresh();
      return result;
    });
  },
};
