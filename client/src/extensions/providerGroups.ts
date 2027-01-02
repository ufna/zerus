import { invoke } from "@tauri-apps/api/core";
import { createEffect, createSignal, onCleanup } from "solid-js";
import { pageHidden } from "../store/visibility";
import { memberSelection } from "../ui/providers/provider";
import { validInput } from "../ui/providers/view";

export type ProviderGroupMember = {
  machine: string;
  launch: string;
  run: string;
  conversation: string;
  label: string;
  primary: boolean;
  selection?: string;
};
export type ProviderGroup = { id: string; label: string; members: ProviderGroupMember[] };
export type ProviderGroups = { generation: string; groups: ProviderGroup[]; notices?: string[] };

function exact(value: unknown, ...keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}

function uuid(value: unknown): value is string {
  return typeof value === "string" && value !== "00000000-0000-0000-0000-000000000000" &&
    /^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(value);
}

// Joined against the complete native ID. Only a conversation may carry a prefix.
function conversationId(value: unknown): value is string {
  return typeof value === "string" && uuid(value.replace(/^session_/, ""));
}

function label(value: unknown): value is string {
  return validInput(value) && [...value].length <= 64;
}

// Reject the whole projection on an ambiguous binding. Rebuild in a stable
// field order so key order on the wire never invalidates an unchanged view.
export function parseProviderGroups(value: unknown): ProviderGroups | undefined {
  const withNotices = exact(value, "generation", "groups", "notices");
  if ((!withNotices && !exact(value, "generation", "groups")) || !uuid(value.generation) ||
      !Array.isArray(value.groups) || value.groups.length > 16) return;
  const groups: ProviderGroup[] = [];
  const projection: ProviderGroups = { generation: value.generation, groups };
  if (withNotices) {
    if (!Array.isArray(value.notices) || value.notices.length > 8) return;
    const notices = new Set<string>();
    for (const notice of value.notices) {
      if (!validInput(notice) || notices.has(notice)) return;
      notices.add(notice);
    }
    projection.notices = [...notices];
  }
  const ids = new Set<string>();
  const bindings = new Set<string>();
  const selections = new Set<string>();
  for (const group of value.groups) {
    if (!exact(group, "id", "label", "members") || typeof group.id !== "string" ||
        !/^[a-z0-9.-]{1,64}$/.test(group.id) || ids.has(group.id) || !label(group.label) ||
        !Array.isArray(group.members) || !group.members.length || bindings.size + group.members.length > 64) return;
    ids.add(group.id);
    const members: ProviderGroupMember[] = [];
    let hasPrimary = false;
    for (const member of group.members) {
      const selected = member != null && Object.hasOwn(member, "selection");
      if (!exact(member, "machine", "launch", "run", "conversation", "label", "primary",
          ...(selected ? ["selection"] : []))) return;
      const { machine, launch, run, conversation, label: name, primary } = member;
      if (!uuid(machine) || !uuid(launch) || !uuid(run) || !conversationId(conversation) || !label(name) ||
          typeof primary !== "boolean" || (primary && hasPrimary)) return;
      const binding = machine + launch;
      if (bindings.has(binding)) return;
      bindings.add(binding);
      hasPrimary ||= primary;
      const entry: ProviderGroupMember = { machine, launch, run, conversation, label: name, primary };
      if (selected) {
        if (!memberSelection(member.selection) || selections.has(member.selection)) return;
        selections.add(member.selection);
        entry.selection = member.selection;
      }
      members.push(entry);
    }
    groups.push({ id: group.id, label: group.label, members });
  }
  return projection;
}

const readLocalGroups = (provider: string) => invoke("provider_views", { request: { op: "groups", provider } });

// Each discovery bounds its list to four providers. A slot belongs to one visible,
// uninterrupted activation, even if a provider is removed and re-added mid-read.
export function trackProviderGroups(ids: () => readonly string[], installation?: (id: string) => string | undefined,
                                    read: (id: string) => Promise<unknown> = readLocalGroups) {
  const [groups, setGroups] = createSignal<ReadonlyMap<string, ProviderGroups>>(new Map());
  const active = new Map<string, { pending: boolean; deferred: boolean; pin?: string }>();
  let reading = false;
  let timer: ReturnType<typeof setTimeout>;

  async function readPending() {
    if (reading) return;
    reading = true;
    clearTimeout(timer);
    // Map iteration includes providers added while awaiting an earlier read.
    for (const [provider, slot] of active) {
      if (!slot.pending) continue;
      slot.pending = false;
      let next: ProviderGroups | undefined;
      let busy: string | undefined;
      try {
        const value = await read(provider);
        if (exact(value, "status", "generation") && value.status === "busy" && uuid(value.generation))
          busy = value.generation;
        else next = parseProviderGroups(value);
      } catch { /* A missing or unavailable provider no longer contributes any groups. */ }
      if (active.get(provider) !== slot) continue;
      setGroups(previous => {
        const prior = previous.get(provider);
        // Allow one contested poll only when the operator reverified the same activation.
        if (busy && !slot.deferred && prior?.generation === busy) {
          slot.deferred = true;
          // Keep only membership for this poll. Notices require a fresh read.
          if (!prior.notices) return previous;
          return new Map(previous).set(provider, { generation: busy, groups: prior.groups });
        }
        slot.deferred = false;
        if (!prior && !next) return previous;
        if (prior && next && prior.generation === next.generation &&
            JSON.stringify(prior.groups) === JSON.stringify(next.groups)) {
          if (JSON.stringify(prior.notices) === JSON.stringify(next.notices)) return previous;
          next.groups = prior.groups;
        }
        const updated = new Map(previous);
        if (next) updated.set(provider, next);
        else updated.delete(provider);
        return updated;
      });
    }
    reading = false;
    if (active.size) timer = setTimeout(() => {
      for (const slot of active.values()) slot.pending = true;
      void readPending();
    }, 10_000);
  }

  createEffect(() => {
    const providers = ids();
    const visible = providers.length > 0 && !pageHidden();
    // The local installation can change without a gap in discovery. Its pin
    // is distinct from the operator's generation in a group projection.
    for (const [id, slot] of active) {
      if (!visible || !providers.includes(id) || slot.pin !== installation?.(id)) active.delete(id);
    }
    setGroups(previous => {
      const kept = [...previous].filter(([id]) => active.has(id));
      return kept.length === previous.size ? previous : new Map(kept);
    });
    if (!visible) {
      clearTimeout(timer);
      return;
    }
    for (const id of providers) {
      if (!active.has(id)) active.set(id, { pending: true, deferred: false, pin: installation?.(id) });
    }
    if ([...active.values()].some(slot => slot.pending)) void readPending();
  });
  onCleanup(() => {
    active.clear();
    clearTimeout(timer);
  });
  return groups;
}
