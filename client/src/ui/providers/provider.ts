import { invoke } from "@tauri-apps/api/core";
import { createSignal } from "solid-js";
import { validDocument, validView, type View } from "./view";

type Surface = { surface: "page"; selection: null } | { surface: "tab"; selection: string };
export type Binding = Surface & { provider: string };
type Pin = Binding & { token: string };
type Receipt = { pin: Pin; status: "busy" | "stale" | "refused" | "unknown" | "applied" };
type Unresolved = Surface & { token: string };
type Snapshot = { token: string; view: View; unresolved?: Unresolved };

export function validProviderId(id: unknown): id is string {
  return typeof id === "string" && id.length <= 64 && /^[a-z0-9-]+\.[a-z0-9-]+$/.test(id);
}

export function providerNames(value: unknown): string[] {
  if (!value || typeof value !== "object" || Object.keys(value).length !== 1 || !("providers" in value)) return [];
  const list = value.providers;
  if (!Array.isArray(list) || list.length > 4 || new Set(list).size !== list.length) return [];
  for (const id of list) if (!validProviderId(id)) return [];
  return list;
}

export function opaque(value: unknown): value is string {
  return typeof value === "string" && /^[0-9a-f]{32}$/.test(value);
}

export function memberSelection(value: unknown): value is string {
  return typeof value === "string" && /^member\.[0-9a-f]{32}$/.test(value);
}

function validUnresolved(value: unknown): value is Unresolved {
  return !!value && typeof value === "object" && Object.keys(value).length === 3 &&
    "token" in value && opaque(value.token) && "surface" in value && "selection" in value &&
    ((value.surface === "page" && value.selection === null) ||
     (value.surface === "tab" && (opaque(value.selection) || memberSelection(value.selection))));
}

function exchange<T>(connection: string | undefined, request: object) {
  if (connection !== undefined) return invoke<T>("provider_console_views", { connection, request });
  return invoke<T>("provider_views", { request });
}

export async function readView(binding: Binding, connection?: string): Promise<Snapshot | undefined> {
  try {
    const data = await exchange<Partial<Snapshot>>(connection, { op: "view", ...binding });
    if (!data || !opaque(data.token) || !validView(data.view, binding.surface)) return;
    const snapshot = { token: data.token, view: data.view };
    const count = Object.keys(data).length;
    if (!Object.hasOwn(data, "unresolved")) return count === 2 ? snapshot : undefined;
    if (count === 3 && validUnresolved(data.unresolved)) return { ...snapshot, unresolved: data.unresolved };
  } catch { /* Do not show native paths or provider error text. */ }
}

// Keep only the last operation per discovered provider (at most four), even
// across page and session changes. The recovery path never retains input and
// cannot reconstruct the original command.
export function createProviderChannel(connection?: string) {
  const [last, setLast] = createSignal<Receipt>();
  const busy = () => last()?.status === "busy";
  const blocked = () => !!last() && last()?.status !== "applied";
  async function submit(pin: Pin, action?: { id: string; value?: string; editMax?: number; documentMax?: number }) {
    setLast({ pin, status: "busy" });
    const request = action ? { op: "command", ...pin, ...action } : { op: "outcome", ...pin };
    try {
      const data = await exchange<{ status: unknown }>(connection, request);
      if (data && Object.keys(data).length === 1 &&
          (data.status === "applied" || data.status === "stale" || data.status === "refused")) {
        setLast({ pin, status: data.status });
        return;
      }
    } catch { /* IPC loss cannot establish that the action was refused. */ }
    setLast({ pin, status: "unknown" });
  }
  return {
    last, busy, blocked,
    read: (binding: Binding) => readView(binding, connection),
    restore(pin: Pin) {
      if (!busy() && last()?.status !== "unknown" && last()?.pin.token !== pin.token)
        setLast({ pin, status: "unknown" });
    },
    refresh() {
      if (last()?.status === "stale" || last()?.status === "refused") setLast(undefined);
    },
    command(pin: Pin, action: View["actions"][number], value?: string) {
      if (blocked()) return;
      const { id, edit, document } = action;
      if (document) {
        if (pin.surface !== "page" || !validDocument(value, document.maxBytes)) return;
        void submit(pin, { id, value, documentMax: document.maxBytes });
      } else {
        void submit(pin, value === undefined ? { id } : { id, value, ...(edit && { editMax: edit.max }) });
      }
    },
    check() {
      const record = last();
      if (record?.status === "unknown") void submit(record.pin);
    },
  };
}

export type ProviderChannel = ReturnType<typeof createProviderChannel>;
const operations = new Map<string, ProviderChannel>();
// Late command replies belong to the old channel. Deleting its entry keeps
// a replacement installation from inheriting either its pin or its outcome.
export function retireProvider(provider: string) {
  operations.delete(provider);
}

export function providerOperations(provider: string) {
  let state = operations.get(provider);
  if (!state) operations.set(provider, state = createProviderChannel());
  return state;
}
