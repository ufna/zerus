import { createEffect, createSignal, onCleanup } from "solid-js";
import type { Session } from "../ui/sessions/types";
import type { SessionGroupMember } from "../ui/sessions/session-groups";
import { trackProviderGroups, type ProviderGroupMember, type ProviderGroups } from "./providerGroups";

type Snapshots = ReadonlyMap<string, ProviderGroups>;
type Claim = { provider: string; member: ProviderGroupMember; display: SessionGroupMember };
type Focus = { key: string; computer: Session["computer"]; provider: string; member: ProviderGroupMember };
const empty: Snapshots = new Map();
const [snapshots, publish] = createSignal(empty);
const [focus, setFocus] = createSignal<Focus>();

export function mountProviderGroups(ids: () => readonly string[]) {
  const groups = trackProviderGroups(ids);
  createEffect(() => {
    const next = groups();
    publish(next);
    setFocus(previous => previous && next.get(previous.provider)?.groups.some(group => group.members.includes(previous.member))
      ? previous : undefined);
  });
  onCleanup(() => { publish(empty); setFocus(undefined); });
}

export const clearProviderFocus = () => setFocus(undefined);

export function focusedProvider(row?: Session) {
  const claim = focus();
  if (claim && row?.key === claim.key && row.computer === claim.computer && row.launchId === claim.member.launch
      && row.runId === claim.member.run
      && row.conversationId === claim.member.conversation)
    return claim.provider;
}

function strip(provider: string, label: string, role: string, open: () => void) {
  return <button type="button" class="sc-team-strip" data-provider-group
    title={provider + "\n" + label + "\n" + role}
    on:click={e => { e.stopPropagation(); open(); }} on:dblclick={e => e.stopPropagation()}
    on:keydown={e => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault(); e.stopPropagation();
      if (!e.repeat) open();
    }}>
    <bdi>{role}</bdi><bdi class="group-label">{label}</bdi><span class="grow" /><bdi>{provider}</bdi>
  </button>;
}

/** Join only confirmed bindings. The temporary maps scale with the bounded
 * provider projections, not the size of the fleet. No catalog data leaves JS. */
export function addProviderGroups(index: Map<string, SessionGroupMember>, rows: () => readonly Session[],
                                  machineOf: (s: Session) => string | undefined, sources = snapshots()) {
  const claims = new Map<string, Claim | null>();
  for (const [provider, snapshot] of sources) {
    for (const group of snapshot.groups) {
      const id = JSON.stringify([provider, snapshot.generation, group.id]);
      group.members.forEach((member, order) => {
        const key = member.machine + "\n" + member.launch;
        const claim: Claim = { provider, member, display: {
          group: id, order, primary: member.primary, label: member.label, placement: "local",
          strip: open => strip(provider, group.label, member.label, open),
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
  for (const [{ member, display, provider }, row] of matches) {
    if (row && !index.has(row.key) && row.runId === member.run && row.conversationId === member.conversation) {
      const { key, computer } = row;
      display.destination = () => {
        if (snapshots() !== sources) return;
        setFocus({ key, computer, provider, member });
        return "providers";
      };
      index.set(key, display);
    }
  }
  return index;
}
