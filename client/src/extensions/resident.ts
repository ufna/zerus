import { invoke } from "@tauri-apps/api/core";
import { batch, createSignal } from "solid-js";
import { platform } from "../store/shortcuts";
import { extensionsPaused } from "./diagnostics";
import { packages, validPackageId } from "./packages";
import { serviceText, serviceViews, type Surface } from "./serviceViews";

type Pin = { generation: string; revision: number };
type Worktree = { folder: string; branch: string };
type Start = { folder: string; account: string; tag: string; worktree?: Worktree & { base: string } };
type Target = { name: string; sessionId: string; runId: string; conversationId: string };
const liveStatuses = ["idle", "busy", "offline"] as const;
const statuses = [...liveStatuses, "waiting", "paused", "fault"] as const;
type Status = typeof statuses[number];
type Observation = { target: Target; status: Status };
type Recipient = "primary" | "secondary";
type Receipt = {
  outcome: "accepted" | "refused" | "unknown"; token: string; recipient?: Recipient; snapshotSha256?: string;
  compare?: number; comparison?: "waiting" | "held" | "matched" | "changed" | "skipped";
  start?: true; session?: string; worktree?: Worktree; interrupt?: string;
};
type Follow = { state: "waiting"; message?: true } | { state: "ready"; target: Target; message?: true }
  | { state: "active"; message?: true; creation?: Receipt };
export interface Resident {
  id: string;
  sha256: string;
  pin: Pin;
  enabled: boolean;
  target: Target;
  status: Status;
  secondary?: Observation;
  watch?: Observation[];
  reply?: true;
  snapshot?: true;
  compare?: true;
  replyCode?: number;
  page: Surface;
  tab: Surface;
  pending: { text: string; token: string; recipient?: Recipient; start?: Start; interrupt?: string; compare?: number } | null;
  admitted: boolean;
  last: Receipt | null;
  follow?: Follow;
}
type ReviewOp = "approve" | "snapshot" | "compare" | "export" | "start" | "follow" | "interrupt";
export type ResidentChange = { op: "act"; id: number } | { op: ReviewOp | "reject" | "revoke" };
type Request = { op: "list" } | { op: "act"; pin: Pin; id: number } |
  { op: ReviewOp; pin: Pin; token: string } | { op: "reject" | "revoke"; pin: Pin };
type Issue = "unavailable" | "unknown" | "copyUnknown" | "stale" | "busy" | "invalid";
type CopyNotice = {
  generation: string; token: string; digest: string;
  result: "saved" | "exists" | "destination" | "receipt";
};

const uuid = (id: unknown) => typeof id === "string" && /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(id)
  && id !== "00000000-0000-0000-0000-000000000000";

const invalidPart = (part: string) => !part || part === "." || part === "..";

function sessionName(value: unknown) {
  const name = serviceText(value, 256);
  if (name.includes("\\") || name.split("/").some(invalidPart)) throw Error("invalid");
  return name;
}

function exactTarget({ name, sessionId, runId, conversationId }: Target): Target {
  if (!uuid(sessionId) || !uuid(runId) || !uuid(conversationId)) throw Error("invalid");
  return { name: sessionName(name), sessionId, runId, conversationId };
}

// Both observation sets and replies require an ordinary message recipient.
// Validate the original shapes before projecting away any extra fields.
function checkMessageScope({ target, pending, last, ...entry }: Resident) {
  const fields = "secondary" in entry ? 3 : 2;
  if (["follow", "start", "interrupt", "worktree"].some(key => key in entry)
    || ("secondary" in entry && entry.reply !== true)
    || ("snapshot" in entry && (entry.snapshot !== true || entry.reply !== true))
    || ("compare" in entry && (entry.compare !== true || entry.snapshot !== true))
    || (pending && Object.keys(pending).length !== fields + Number("compare" in pending))
    || (last && Object.keys(last).length !== fields + Number("snapshotSha256" in last) + ("compare" in last ? 2 : 0))
    || Object.keys(target).length !== 4 || !target.name.startsWith("codex/")) throw Error("invalid");
}

function validCode(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 65535;
}

// Neither the grant nor a text receipt by itself authorizes a comparison.
// Check the state before projection so a malformed offer cannot become a plain send.
function checkComparison({ compare, pending, last, replyCode }: Resident) {
  if (pending && ("comparison" in pending || ("compare" in pending && (!compare || !validCode(pending.compare)))))
    throw Error("invalid");
  if (!last || !("compare" in last || "comparison" in last)) return;
  if (!compare || !validCode(last.compare) || !last.snapshotSha256) throw Error("invalid");
  switch (last.comparison) {
    case "held":
    case "waiting":
      if (pending || replyCode !== undefined) throw Error("invalid");
      break;
    case "matched":
      if (replyCode !== last.compare) throw Error("invalid");
      break;
    case "changed":
      if (replyCode !== undefined) throw Error("invalid");
      break;
    case "skipped":
      if (replyCode === undefined || replyCode === last.compare) throw Error("invalid");
      break;
    default: throw Error("invalid");
  }
}

// Never infer a dual-scope recipient from position, message text or an earlier request.
function recipientFields(message: { recipient?: Recipient }, dual: boolean) {
  if ("recipient" in message) {
    if (!dual || (message.recipient !== "primary" && message.recipient !== "secondary")) throw Error("invalid");
    return { recipient: message.recipient };
  }
  if (dual) throw Error("invalid");
  return {};
}

function replyState(entry: Resident) {
  const { pending, replyCode } = entry;
  if (entry.reply !== true) throw Error("invalid");
  if (pending) {
    const suffix = ` Reply using hgs extension resident reply ${pending.token} CODE`;
    if (!pending.text.endsWith(suffix)) throw Error("invalid");
    const body = serviceText(pending.text.slice(0, -suffix.length), 400);
    if (body.trim() !== body) throw Error("invalid");
  }
  if (!("replyCode" in entry)) return { reply: true } as const;
  if (entry.last?.outcome !== "accepted" || !validCode(replyCode)) throw Error("invalid");
  return { reply: true, replyCode } as const;
}

// Validate one status snapshot across both eligible recipients and read-only
// observations. A watch row is never eligible for delivery.
function observations(entry: Resident): Pick<Resident, "secondary" | "watch"> {
  const { watch, target, status } = entry;
  const seen = [target];
  const live = (state: Status) => liveStatuses.some(value => value === state);
  function observation(row?: Observation): Observation {
    if (!row || Array.isArray(row) || Object.keys(row).length !== 2 || Object.keys(row.target).length !== 4
      || (live(status) ? !live(row.status) : row.status !== status)) throw Error("invalid");
    const next = exactTarget(row.target);
    if (!next.name.startsWith("codex/") || seen.some(other => other.name === next.name
      || other.sessionId === next.sessionId || other.runId === next.runId
      || other.conversationId === next.conversationId)) throw Error("invalid");
    seen.push(next);
    return { target: next, status: row.status };
  }
  const result: Pick<Resident, "secondary" | "watch"> = {};
  if ("secondary" in entry) result.secondary = observation(entry.secondary);
  if ("watch" in entry) {
    if (!Array.isArray(watch) || watch.length < 1 || watch.length + seen.length > 4) throw Error("invalid");
    result.watch = watch.map(observation);
  }
  return result;
}

function folderPath(value: unknown) {
  const folder = serviceText(value, 1024);
  if (!folder.startsWith("/") || (folder !== "/" && folder.slice(1).split("/").some(invalidPart))) throw Error("invalid");
  return folder;
}

function worktree(value: Worktree | undefined, token: string, source?: string): Worktree {
  const branch = `work-${token.slice(0, 8)}`;
  if (!value || Array.isArray(value) || value.branch !== branch) throw Error("invalid");
  const folder = folderPath(value.folder);
  const suffix = `-${branch}`;
  if (!folder.endsWith(suffix)) throw Error("invalid");
  const original = folderPath(folder.slice(0, -suffix.length));
  if (original === "/" || (source !== undefined && source !== original)) throw Error("invalid");
  return { folder, branch };
}

// Native code checks the canonical floating-point representation. Preserve
// the decimal string exactly, even for turns that started in the same second.
function turnMarker(value: unknown) {
  if (typeof value !== "string" || !/^(?:0|[1-9]\d{0,11})(?:\.\d{0,8}[1-9])?$/.test(value)
    || Number(value) <= 0 || Number(value) >= 253402300800) throw Error("invalid");
  return value;
}

// A malformed action must never fall back to a message. Keep only the fields
// the person can review. The native host owns the exact directory identity.
function proposal(pending: Resident["pending"], source: string, dual: boolean): Resident["pending"] {
  if (pending === null) return null;
  if (Array.isArray(pending)) throw Error("invalid");
  const { token } = pending;
  const text = serviceText(pending.text, 512);
  const recipient = recipientFields(pending, dual);
  if ("interrupt" in pending) {
    if (Object.keys(pending).length !== 3) throw Error("invalid");
    return { token, text, interrupt: turnMarker(pending.interrupt) };
  }
  if (!("start" in pending)) return { token, text, ...recipient, ...(pending.compare && { compare: pending.compare }) };
  const start = pending.start;
  if (!source.startsWith("codex/") || !start || typeof start !== "object"
    || Array.isArray(start) || start.tag !== `service-${token}`)
    throw Error("invalid");
  const folder = folderPath(start.folder);
  const account = serviceText(start.account, 128);
  if (account.startsWith("-")) throw Error("invalid");
  const plan: Start = { folder, account, tag: start.tag };
  if ("worktree" in start) {
    const tree = worktree(start.worktree, token, folder);
    const base = serviceText(start.worktree?.base, 64);
    if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(base) || /^0+$/.test(base)) throw Error("invalid");
    plan.worktree = { ...tree, base };
  }
  return { token, text, start: plan };
}

function receipt(last: Resident["last"], dual = false, snapshot = false): Resident["last"] {
  if (last === null) return null;
  const { token, outcome } = last;
  if (Array.isArray(last) || !uuid(token) || !["accepted", "refused", "unknown"].includes(outcome)) throw Error("invalid");
  const recipient = recipientFields(last, dual);
  if ("snapshotSha256" in last) {
    const { snapshotSha256 } = last;
    if (!snapshot || outcome !== "accepted" || typeof snapshotSha256 !== "string"
      || !/^[0-9a-f]{64}$/.test(snapshotSha256)) throw Error("invalid");
    return { token, outcome, ...recipient, snapshotSha256,
      ...(last.compare && { compare: last.compare, comparison: last.comparison }) };
  }
  if ("interrupt" in last) {
    if (Object.keys(last).length !== 3) throw Error("invalid");
    return { token, outcome, interrupt: turnMarker(last.interrupt) };
  }
  if (!("start" in last) && !("session" in last) && !("worktree" in last)) return { token, outcome, ...recipient };
  if (last.start !== true) throw Error("invalid");
  const result: NonNullable<Resident["last"]> = { token, outcome, start: true };
  if ("session" in last) {
    const session = sessionName(last.session);
    if (outcome !== "accepted" || !session.startsWith("codex/")) throw Error("invalid");
    result.session = session;
  }
  if ("worktree" in last) {
    if (outcome === "refused" || (outcome === "accepted" && !result.session)) throw Error("invalid");
    result.worktree = worktree(last.worktree, token);
  }
  return result;
}

// Do not infer access from a launch receipt. Only the host can supply a
// candidate, or report a completed switch after a separate confirmation.
function followState({ follow, enabled, pending, admitted, target, last }: Resident): Follow {
  if (!follow || typeof follow !== "object" || Array.isArray(follow) || !last
    || (!enabled && !("creation" in follow))
    || !target.name.startsWith("codex/") || ("message" in follow && follow.message !== true)) throw Error("invalid");
  const { state, message } = follow;
  const grant = message ? { message } : {};
  const fields = Object.keys(follow).length - (message ? 1 : 0);
  let launch = last;
  if ("creation" in follow) {
    if (state !== "active" || !message || fields !== 2 || !follow.creation || pending || admitted
      || last.start || last.token === follow.creation.token) throw Error("invalid");
    const creation = receipt(follow.creation);
    if (!creation || Object.keys(creation).length !== Object.keys(follow.creation).length) throw Error("invalid");
    launch = creation;
  } else if ((pending || admitted) && (state !== "active" || !message || pending?.start)) throw Error("invalid");
  if (launch.start !== true || launch.outcome !== "accepted"
    || !launch.session?.endsWith(`/service-${launch.token}`)) throw Error("invalid");
  const parts = launch.session.split("/");
  if (parts.length > 3 || parts.some(part => part.trim() !== part || /[.:]/.test(part))) throw Error("invalid");
  if ((state === "active") !== (target.name === launch.session)) throw Error("invalid");
  if (state === "ready") {
    const next = exactTarget(follow.target);
    if (fields !== 2 || Object.keys(follow.target).length !== 4
      || next.name !== launch.session || next.sessionId === target.sessionId
      || next.runId === target.runId || next.conversationId === target.conversationId) throw Error("invalid");
    return { state, target: next, ...grant };
  }
  if (state === "active" && "creation" in follow) return { state, message: true, creation: launch };
  if ((state !== "waiting" && state !== "active") || fields !== 1) throw Error("invalid");
  return { state, ...grant };
}

export function residentEntries(value: unknown): Resident[] {
  const { entries } = value as { entries: Resident[] };
  if (!Array.isArray(entries) || entries.length > 4) throw Error("invalid");
  const seen = new Set<string>();
  return entries.map(entry => {
    const { id, sha256, enabled, pin, target, status, page, tab, pending, admitted, last } = entry;
    if (!validPackageId(id) || id.length > 80 || /^(review|studio|zerus)\./.test(id)
      || typeof sha256 !== "string" || !/^[0-9a-f]{64}$/.test(sha256)
      || typeof enabled !== "boolean" || !uuid(pin.generation) || seen.has(pin.generation)
      || !Number.isSafeInteger(pin.revision) || pin.revision < 1
      || !statuses.includes(status)
      || (!enabled && (status !== "fault" || pending !== null))
      || typeof admitted !== "boolean" || (admitted && !pending)
      || ((pending?.interrupt || last?.interrupt) && ("follow" in entry || !target.name.startsWith("codex/")))
      || (pending !== null && (!uuid(pending.token) || pending.token === last?.token || last?.outcome === "unknown"))) throw Error("invalid");
    const dual = "secondary" in entry;
    if ("recipient" in entry || "snapshotSha256" in entry || "comparison" in entry) throw Error("invalid");
    if (dual || "watch" in entry || "reply" in entry || "snapshot" in entry || "compare" in entry) checkMessageScope(entry);
    checkComparison(entry);
    seen.add(pin.generation);
    return {
      id, sha256, enabled, status, admitted,
      pin: { generation: pin.generation, revision: pin.revision },
      target: exactTarget(target),
      ...serviceViews(page, tab),
      pending: proposal(pending, target.name, dual),
      last: receipt(last, dual, entry.snapshot),
      ...(entry.snapshot && { snapshot: entry.snapshot }),
      ...(entry.compare && { compare: entry.compare }),
      ...("follow" in entry && { follow: followState(entry) }),
      ...observations(entry),
      ...(("reply" in entry || "replyCode" in entry) && replyState(entry)),
    };
  });
}

export function residentViewIsCurrent(item: Resident) {
  return item.enabled && item.status !== "fault" && item.status !== "paused"
    && !(item.follow?.state === "active" && item.status === "waiting");
}

export function residentCanRequestCopy(item: Resident) {
  return residentViewIsCurrent(item) && !item.admitted && !item.pending
    && item.last?.comparison === "matched" && !!item.last.snapshotSha256;
}

// Never echo the proposal, target or guest labels as authority. Native code
// reopens this exact generation and revision before confirming or applying.
function requestFor(item: Resident, view: Surface, change: ResidentChange): Request | undefined {
  const { enabled, pin, pending, admitted, last, status } = item;
  if (!enabled) return;
  if (change.op === "revoke") return { op: "revoke", pin };
  if (admitted || last?.outcome === "unknown" || !residentViewIsCurrent(item)) return;
  if (change.op === "export") return last && residentCanRequestCopy(item)
    ? { op: "export", pin, token: last.token } : undefined;
  if (last?.comparison === "waiting") return;
  if (last?.comparison === "held") return !pending && change.op === "compare"
    ? { op: "compare", pin, token: last.token } : undefined;
  if (change.op === "follow" && item.follow?.state === "ready" && last?.start && !pending && status !== "waiting")
    return { op: "follow", pin, token: last.token };
  if (change.op === "reject" && pending) return { op: "reject", pin };
  if (pending?.interrupt) return status === "busy" && change.op === "interrupt"
    ? { op: "interrupt", pin, token: pending.token } : undefined;
  if (pending && status === "idle" && (!item.secondary || item.secondary.status === "idle")
    && !item.watch?.some(row => row.status !== "idle" && row.status !== "busy")) {
    if (!pending.compare && change.op === (pending.start ? "start" : "approve")) return { op: change.op, pin, token: pending.token };
    if (!pending.start && item.snapshot && item.reply && change.op === "snapshot")
      return { op: "snapshot", pin, token: pending.token };
  }
  if (change.op === "act" && !pending && view.actions.some(a => a.id === change.id))
    return { op: "act", pin, id: change.id };
}

function createResidents(available: () => boolean, send: (request: Request) => Promise<unknown>) {
  const [entries, setEntries] = createSignal<Resident[]>([]);
  const [issue, setIssue] = createSignal<Issue>();
  const [copy, setCopy] = createSignal<CopyNotice>();
  const [reading, setReading] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  let discovery: Promise<void> | undefined;
  let epoch = 0;

  // The returned list may have a newer revision after the native dialogs.
  // Keep feedback only for the same installation, receipt and sent text.
  function copyResult(item: Resident) {
    const notice = copy();
    if (notice?.generation === item.pin.generation && notice.token === item.last?.token
      && notice.digest === item.last.snapshotSha256) return notice.result;
  }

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
    batch(() => { setEntries([]); setIssue(undefined); setCopy(undefined); });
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
    const notice = request.op === "export" && item.last?.snapshotSha256
      ? { generation: request.pin.generation, token: request.token, digest: item.last.snapshotSha256 } : undefined;
    setCopy(undefined);
    setSaving(true);
    let cancelled = false;
    try {
      const result = await send(request);
      if (available() && generation === epoch) {
        apply(result);
        if (notice) setCopy({ ...notice, result: "saved" });
      }
    } catch (reason) {
      // Never replay an operation, even after an uncertain IPC result.
      // Document errors happen before admission. Keep the error on this
      // proposal only and refresh its pin before allowing a new selection.
      if ((request.op === "snapshot" || request.op === "compare") && reason === "document") {
        cancelled = true;
        return "document";
      }
      cancelled = reason === "cancelled";
      if (available() && generation === epoch && !cancelled) {
        if (notice && (reason === "exists" || reason === "destination" || reason === "receipt")) {
          setCopy({ ...notice, result: reason });
          return;
        }
        setIssue(reason === "stale" || reason === "busy" || reason === "invalid" ? reason
          : request.op === "export" ? "copyUnknown" : "unknown");
      }
    } finally {
      setSaving(false);
      if (generation !== epoch || cancelled) void refresh();
    }
  }
  return { available, entries, issue, copyResult, reading, saving, refresh, reset, can, change };
}

export const residents = createResidents(
  () => platform === "linux" && packages.supported() && !extensionsPaused(),
  request => invoke("extension_resident", { request }),
);
