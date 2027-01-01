import { invoke } from "@tauri-apps/api/core";
import { batch, createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { pageHidden } from "../store/visibility";
import { validLine } from "../ui/providers/view";
import type { InstalledProvider } from "./localProviders";

type Field = {
  id: string;
  label: string;
  kind: "text" | "folder" | "file" | "toggle" | "choice";
  optional: boolean;
  choices?: string[];
};
export type ToolAction = { id: string; label: string; description: string; fields: Field[] };
type Connected = { status: "connected"; kit: string; label: string; actions: ToolAction[] };
type Changed = { status: "changed"; kit: string };
type Connection = Connected | Changed | { status: "disconnected" } | { status: "damaged" };
type Result = { status: "done" | "refused" | "unknown" | "cancelled"; message?: string };
type Receipt = {
  status: "running" | "done" | "refused" | "unknown";
  operation: string;
  label: string;
  kit: string;
  scope: string;
  started: number;
  message?: string;
};
type Issue = "busy" | "stale" | "invalid" | "unavailable" | "unknown" | "store";
export type ToolValues = Record<string, string | boolean>;
export const toolTextLimit = 240;
type Request =
  | { action: "info" | "connect" | "reset" }
  | { action: "disconnect"; kit: string }
  | { action: "run"; kit: string; operation: string; values: ToolValues };

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function identifier(value: unknown): value is string {
  return typeof value === "string" && /^[a-z][a-z0-9_-]{0,31}$/.test(value);
}

function hash(value: unknown): value is string {
  return typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
}

function text(value: unknown, max: number): value is string {
  return validLine(value, max) && value.length > 0 && value === value.trim();
}

function validField(value: unknown): value is Field {
  const choice = value != null && Object.hasOwn(value, "choices");
  if (!exact(value, "id", "label", "kind", "optional", ...(choice ? ["choices"] : [])) ||
      !identifier(value.id) || !text(value.label, 80) || typeof value.optional !== "boolean") return false;
  if (!choice) return value.kind === "text" || value.kind === "folder" || value.kind === "file" || value.kind === "toggle";
  const { choices } = value;
  return value.kind === "choice" && Array.isArray(choices) && choices.length > 0 && choices.length <= 12 &&
    new Set(choices).size === choices.length && choices.every(item => text(item, 80));
}

export function validTool(value: unknown): value is Connected {
  if (!exact(value, "status", "kit", "label", "actions") || value.status !== "connected" ||
      !hash(value.kit) || !text(value.label, 80) ||
      !Array.isArray(value.actions) || !value.actions.length || value.actions.length > 12) return false;
  const ids = new Set<string>();
  for (const action of value.actions) {
    if (!exact(action, "id", "label", "description", "fields") || !identifier(action.id) || ids.has(action.id) ||
        !text(action.label, 80) || !text(action.description, 240) ||
        !Array.isArray(action.fields) || action.fields.length > 10) return false;
    ids.add(action.id);
    const fields = new Set<string>();
    for (const field of action.fields) {
      if (!validField(field) || fields.has(field.id)) return false;
      fields.add(field.id);
    }
  }
  return true;
}

function validResult(value: unknown): value is Result {
  return (exact(value, "status") || (exact(value, "status", "message") && text(value.message, 480))) &&
    (value.status === "done" || value.status === "refused" || value.status === "cancelled" || value.status === "unknown");
}

function validReceipt(value: unknown): value is Receipt {
  const message = value != null && Object.hasOwn(value, "message");
  return exact(value, "status", "operation", "label", "kit", "scope", "started", ...(message ? ["message"] : [])) &&
    (value.status === "running" || value.status === "done" || value.status === "refused" || value.status === "unknown") &&
    identifier(value.operation) && text(value.label, 80) && hash(value.kit) && hash(value.scope) &&
    typeof value.started === "number" && Number.isSafeInteger(value.started) &&
    value.started > 0 && value.started <= 253402300799 && (!message || text(value.message, 480));
}

export function validToolValue(field: Field, value: unknown): boolean {
  switch (field.kind) {
    case "text": return (field.optional && value === "") || text(value, toolTextLimit);
    case "choice": return typeof value === "string" && !!field.choices?.includes(value);
    case "toggle": return typeof value === "boolean";
    case "file":
    case "folder": return value === true || (field.optional && value === false);
  }
}

// Keep the pending dialog and last result with the installation. Drafts live
// only in the open form. A new visit can replace a read, never a write.
function channel({ id, generation, digest }: InstalledProvider) {
  const [connection, setConnection] = createSignal<Connection>();
  const [pending, setPending] = createSignal<Request["action"]>();
  const [issue, setIssue] = createSignal<Issue>();
  const [result, setResult] = createSignal<Result & { kit?: string; operation?: string }>();
  let serial = 0;
  async function send(command: Request) {
    const { action } = command;
    if (pending() && !(pending() === "info" && action === "info")) return;
    const ticket = ++serial;
    batch(() => {
      setPending(action);
      setIssue(undefined);
      if (action === "info") setConnection(undefined);
      if (action !== "info" || result()?.status !== "unknown") setResult(undefined);
    });
    try {
      const reply = await invoke("local_provider", { request: { op: "tool", id, generation, digest, ...command } });
      if (serial !== ticket) return;
      if (action === "run" && validResult(reply))
        setResult({ ...reply, kit: command.kit, operation: command.operation });
      else if (action !== "info" && exact(reply, "status") && reply.status === "cancelled")
        setResult({ status: "cancelled" });
      else if ((action === "info" || action === "connect") && validTool(reply)) setConnection({ ...reply });
      else if (action !== "run" && action !== "connect" && exact(reply, "status") && reply.status === "disconnected")
        setConnection({ status: "disconnected" });
      else throw "unknown";
    } catch (error) {
      if (serial !== ticket) return;
      if (error === "busy" || error === "invalid" || error === "store") setIssue(error);
      else if (error === "damaged") setConnection({ status: "damaged" });
      else if (error === "changed" && action === "run") setConnection({ status: "changed", kit: command.kit });
      else if (action === "run" && error !== "stale" && error !== "unavailable")
        setResult({ status: "unknown", kit: command.kit, operation: command.operation });
      else {
        setConnection(undefined);
        setIssue(error === "stale" || error === "unavailable" ? error : "unknown");
      }
    } finally {
      if (serial === ticket) setPending(undefined);
    }
  }
  return {
    generation, digest, connection, pending, issue, result,
    info: () => send({ action: "info" }),
    connect: (item: Connection) => {
      if (item === connection() && item.status === "disconnected") return send({ action: "connect" });
    },
    reset: (item: Connection) => {
      if (item === connection() && item.status === "damaged") return send({ action: "reset" });
    },
    disconnect: (item: Connected | Changed) => {
      if (item === connection()) return send({ action: "disconnect", kit: item.kit });
    },
    run: (item: Connected, action: ToolAction, values: ToolValues) => {
      if (item !== connection() || !item.actions.includes(action) || Object.keys(values).length !== action.fields.length ||
          action.fields.some(field => !Object.hasOwn(values, field.id) || !validToolValue(field, values[field.id]))) return;
      return send({ action: "run", kit: item.kit, operation: action.id, values });
    },
  };
}

const tools = new Map<string, ReturnType<typeof channel>>();
export function retireProviderTools(id: string) {
  tools.delete(id);
}

export function providerTools(item: InstalledProvider) {
  let state = tools.get(item.id);
  if (!state || state.generation !== item.generation || state.digest !== item.digest)
    tools.set(item.id, state = channel(item));
  return state;
}

// Reading the durable record never enters the dialog lane. A provider can
// still have a running operation after its session access has ended.
export function watchToolReceipt({ id, generation, digest }: InstalledProvider, running?: () => boolean) {
  const [record, setRecord] = createSignal<Receipt>();
  const [reading, setReading] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const pending = () => record()?.status === "running" || !!running?.();
  let mounted = true, queued = false;
  onCleanup(() => { mounted = false; });
  async function check() {
    if (!mounted) return;
    if (reading()) { queued = true; return; }
    setReading(true);
    try {
      const request = { op: "tool", id, generation, digest, action: "receipt" };
      const value = await invoke("local_provider", { request });
      if (!mounted) return;
      if (validReceipt(value)) setRecord(value);
      else if (exact(value, "status") && value.status === "empty") setRecord(undefined);
      else throw "invalid";
      setFailed(false);
    } catch { if (mounted) setFailed(true); }
    finally {
      if (mounted) {
        setReading(false);
        if (queued) { queued = false; void check(); }
      }
    }
  }
  onMount(() => void check());
  if (running) createEffect(on(running, (active, previous) => {
    if (previous && !active) void check();
  }, { defer: true }));
  createEffect(() => {
    if (!pending() || reading() || pageHidden()) return;
    const timer = setTimeout(() => void check(), 5_000);
    onCleanup(() => clearTimeout(timer));
  });
  return { record, failed, pending, reading, check };
}
export type ToolHistory = ReturnType<typeof watchToolReceipt>;
