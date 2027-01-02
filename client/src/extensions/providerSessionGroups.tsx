import { createEffect, createSignal, onCleanup } from "solid-js";
import type { Session } from "../ui/sessions/types";
import type { SessionGroupMember } from "../ui/sessions/session-groups";
import { validProviderId } from "../ui/providers/provider";
import { consoleKeys, consoleLabel, consolePage, consolePanel, readConsoleGroups, type ConsolePage } from "./providerConsole";
import { trackProviderGroups, type ProviderGroupMember, type ProviderGroups } from "./providerGroups";

type Snapshots = ReadonlyMap<string, ProviderGroups>;
type Claim = { provider: string; page?: ConsolePage; member: ProviderGroupMember; display: Display };
type Focus = {
  key: string;
  computer: Session["computer"];
  provider: string;
  member: ProviderGroupMember;
  current: () => boolean;
};
// Local to the provider extension. Session cards only need the ordinary
// presentation and destination, never the operator's tab selection.
const target = Symbol("provider group target");
type Display = SessionGroupMember & { [target]?: string };
const empty: Snapshots = new Map();
const [projections, publish] = createSignal(empty);
// The poller preserves the groups array for an unchanged activation and
// membership. A notice alone must not trigger another join against the fleet.
const [snapshots, setMembership] = createSignal(empty, {
  equals: (a, b) => a.size === b.size && [...a].every(([id, entry]) => b.get(id)?.groups === entry.groups),
});
const [focus, setFocus] = createSignal<Focus>();

export function providerNotices(id: string): readonly string[] | undefined {
  return projections().get(id)?.notices;
}

export function mountProviderGroups(ids: () => readonly string[], installation?: (id: string) => string | undefined) {
  const groups = trackProviderGroups(ids, installation);
  // Independent bounded reads keep a slow console from delaying installed
  // providers. Combine before the join so conflicting claims still cancel.
  const connected = trackProviderGroups(consoleKeys, undefined, readConsoleGroups);
  createEffect(() => {
    const current = new Map([...groups(), ...connected()]);
    const membership = new Map<string, ProviderGroups>();
    for (const [id, entry] of current) {
      if (entry.groups.length) membership.set(id, { generation: entry.generation, groups: entry.groups });
    }
    publish(current);
    setMembership(membership);
  });
  createEffect(() => {
    const active = focus();
    if (active && !active.current()) setFocus(undefined);
  });
  onCleanup(() => { publish(empty); setMembership(empty); setFocus(undefined); });
}

export const clearProviderFocus = () => setFocus(undefined);

export function focusedProvider(row?: Session) {
  const claim = focus();
  if (claim && row?.key === claim.key && row.computer === claim.computer && row.launchId === claim.member.launch
      && row.runId === claim.member.run
      && row.conversationId === claim.member.conversation && claim.current())
    return claim;
}

function strip(provider: string, groupLabel: string, memberLabel: string, open: () => void) {
  // The card's callback follows its current group. A retired strip must not
  // activate a replacement binding through that callback.
  let mounted = true;
  onCleanup(() => { mounted = false; });
  return <button type="button" class="sc-team-strip" data-provider-group
    title={provider + "\n" + groupLabel + "\n" + memberLabel}
    on:click={e => { e.stopPropagation(); if (mounted) open(); }} on:dblclick={e => e.stopPropagation()}
    on:keydown={e => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault(); e.stopPropagation();
      if (mounted && !e.repeat) open();
    }}>
    <bdi>{memberLabel}</bdi><bdi class="group-label">{groupLabel}</bdi><span class="grow" /><bdi>{provider}</bdi>
  </button>;
}

/** Join only confirmed bindings. The temporary maps scale with the bounded
 * provider projections, not the size of the fleet. No catalog data leaves JS. */
export function addProviderGroups(index: Map<string, SessionGroupMember>, rows: () => readonly Session[],
                                  machineOf: (s: Session) => string | undefined, sources = snapshots(),
                                  lookup?: (key: string) => Display | undefined) {
  const claims = new Map<string, Claim | null>();
  for (const [provider, snapshot] of sources) {
    const installed = validProviderId(provider);
    const page = installed ? undefined : consolePage(provider);
    if (!installed && !page) continue;
    for (const group of snapshot.groups) {
      const id = JSON.stringify([provider, snapshot.generation, group.id]);
      group.members.forEach((member, order) => {
        const key = member.machine + "\n" + member.launch;
        const claim: Claim = { provider, page, member, display: {
          group: id, order, primary: member.primary, label: member.label, placement: "local",
          strip: open => strip(page ? consoleLabel(page) : provider, group.label, member.label, open),
        } };
        claims.set(key, claims.has(key) ? null : claim);
      });
    }
  }
  if (!claims.size) return index;
  const matches = new Map<Claim, Session | null>();
  for (const row of rows()) {
    if (!row.launchId) continue;
    const claim = claims.get(machineOf(row) + "\n" + row.launchId);
    if (!claim || row.archiveId || row.state === "archived") continue;
    matches.set(claim, matches.has(claim) ? null : row);
  }
  for (const [{ member, display, provider, page }, row] of matches) {
    if (row && !index.has(row.key) && row.runId === member.run && row.conversationId === member.conversation) {
      const { key, computer } = row;
      // Recheck the live join in O(1), including conflicting claims, native
      // ownership and machine changes. Labels and order may change in place.
      const identity = JSON.stringify([display.group, computer, member.machine, member.launch,
        member.run, member.conversation, member.selection]);
      display[target] = identity;
      const current = () => lookup?.(key)?.[target] === identity;
      display.destination = () => {
        if (snapshots() !== sources || !current()) return;
        // A console can describe a session, but cannot open a member tab or
        // pass its asserted selection to an installed provider.
        if (page) {
          consolePanel()?.open(page);
          return;
        }
        setFocus({ key, computer, provider, member, current });
        return "providers";
      };
      index.set(key, display);
    }
  }
  return index;
}
