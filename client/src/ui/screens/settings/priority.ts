import { tr } from "../../../i18n";
import type { Account, AccountHost, Profile } from "../../../types";
import type { AccountPriority, PriorityMode } from "../../../store/maintenance";
import { agentLabel } from "../../sessions/switch-ui";

export const agents = ["codex", "claude", "kimi"];
export const emptyPriority: AccountPriority = { global: {}, projects: {} };
export const provider = (start: string, value: string) => /^(codex|claude|kimi):/.exec(value)?.[1] ?? start;
export const mixed = (start: string, order: string[]) => order.some(id => provider(start, id) !== start);

export function mode(policy: AccountPriority, project: string, start: string): PriorityMode {
  if (!project) return "custom";
  const rule = policy.projects[project]?.[start];
  if (!rule) return "inherit";
  return rule.mode ?? (rule.order.length ? "custom" : "off");
}
export function modeLabel(key: PriorityMode) {
  return key === "custom" ? tr("Custom order") : key === "inherit" ? tr("Global order") : tr("No priority");
}
export function projectBadge(policy: AccountPriority | undefined, id: string) {
  if (!policy) return "";
  if (policy.paused_projects?.includes(id)) return tr("Priority paused");
  const rules = policy.projects[id];
  if (!rules) return "";
  const overrides = Object.keys(rules).filter(agent => mode(policy, id, agent) !== "inherit");
  return overrides.length ? tr("Priority for %1", overrides.map(agentLabel).join(", ")) : tr("Saved order");
}

interface Entry { name: string; machines: string[]; members: Profile[]; plan: string; alias?: boolean }
export function catalog(accounts: Account[], start: string) {
  const options = new Map<string, Entry>();
  for (const account of accounts) {
    if (!agents.includes(account.provider)) continue;
    for (const m of account.members) {
      const key = m.priority_key || m.id;
      const id = account.provider === start ? key : account.provider + ":" + key;
      const name = account.label || m.label || m.id;
      const entry: Entry = options.get(id) ?? { name: key === m.id && name !== m.id ? tr("%1 (profile %2)", name, m.id) : name,
        machines: [] as string[], members: [] as Profile[],
        plan: m.usage?.identity?.plan || (m.state === "apikey" ? tr("API key") : "") };
      if (m.machine && !entry.machines.includes(m.machine)) entry.machines.push(m.machine);
      entry.members.push(m);
      options.set(id, entry);
      // An existing policy can explicitly name a profile that has since
      // acquired an account identity. Resolve it the way the host does.
      if (key !== m.id) {
        const profile = account.provider === start ? m.id : account.provider + ":" + m.id;
        const alias = options.get(profile) ?? { name: tr("%1 (profile %2)", name, m.id), plan: entry.plan,
          machines: [] as string[], members: [] as Profile[], alias: true };
        alias.members.push(m);
        if (!alias.machines.includes(m.machine)) alias.machines.push(m.machine);
        options.set(profile, alias);
      } else entry.alias = false;
    }
  }
  return options;
}
export function machineNames(names: string[]) {
  return names.length > 3 ? tr("%1 and %2 more", names.slice(0, 2).join(", "), names.length - 2) : names.join(", ");
}

// Older computers do not supply a launch verdict. Never silently skip an
// unknown first entry and promise a different selection on that computer.
export function readiness(entry: Entry | undefined, host?: AccountHost) {
  if (!host || !host.online) return { state: "unknown", label: tr("Offline") };
  const profiles = entry?.members.filter(m => m.host === host.computer) ?? [];
  if (!profiles.length) return { state: "missing", label: tr("Not on this computer") };
  const states = profiles.map(m => !m.online ? "unknown" : m.priority_state ?? "unknown");
  if (states.includes("available")) return { state: "available", label: tr("Available") };
  if (states.includes("unknown")) return { state: "unknown", label: tr("Availability unconfirmed") };
  if (states.includes("limited")) {
    const until = Math.max(0, ...profiles.flatMap(p => (p.usage?.windows ?? [])
      .filter(w => w.used >= 100).map(w => w.resets_at ?? 0)));
    return { state: "limited", label: until * 1000 > Date.now()
      ? tr("Limit until %1", new Date(until * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })) : tr("Usage limit") };
  }
  if (states.includes("signed-out")) return { state: "signed-out", label: tr("Signed out") };
  return { state: "missing", label: tr("Unavailable") };
}

export function preview(order: string[], start: string, entries: ReturnType<typeof catalog>, host?: AccountHost) {
  const unknown = { title: tr("Availability unconfirmed"), note: tr("Refresh accounts on this computer to check the order.") };
  if (!host?.online) return { ...unknown, note: tr("Choose an online computer to preview the next launch.") };
  for (const [index, id] of order.entries()) {
    if (provider(start, id) !== start) continue;
    const entry = entries.get(id);
    const { state } = readiness(entry, host);
    if (state === "unknown") return unknown;
    if (state === "available" && entry) {
      const first = entries.get(order[0]);
      const note = index ? tr("%1 is unavailable here. Zerus selects #%2.", first?.name || "#1", index + 1)
        : tr("First available %1 account on %2.", agentLabel(start), host.name);
      return { title: tr("Next launch uses %1", entry.name), note };
    }
  }
  return { title: tr("Choose an account manually"), note: tr("No listed %1 account is available here.", agentLabel(start)) };
}

export function orderText(order: string[], start: string, entries: ReturnType<typeof catalog>) {
  return order.map(id => agentLabel(provider(start, id)) + " " +
    (entries.get(id)?.name ?? tr("Unavailable (%1)", id.slice(0, 20)))).join(" → ");
}

// Consume the destination once. Later visits from Accounts start at Global.
let destination: { project: string; agent: string } | undefined;
export function editPriority(project: string, agent: string) {
  void import("./sections").then(({ openSettings }) => {
    destination = { project, agent };
    openSettings("priority");
  });
}
export function priorityDestination() {
  const target = destination;
  destination = undefined;
  return target;
}
