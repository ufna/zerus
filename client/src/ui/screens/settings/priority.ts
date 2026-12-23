import { tr } from "../../../i18n";
import type { Account, AccountHost, Profile } from "../../../types";
import type { AccountPriority, PriorityMode } from "../../../store/maintenance";
import { agentLabel } from "../../sessions/switch-ui";

export const agents = ["codex", "claude", "kimi"] as const;
export const emptyPriority: AccountPriority = { global: {}, projects: {} };
export function provider<T extends string>(start: T, value: string) {
  const colon = value.indexOf(":");
  if (colon < 0) return start;
  const prefix = value.slice(0, colon);
  return agents.find(agent => agent === prefix) ?? start;
}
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
export function hasOverride(policy: AccountPriority, id: string) {
  return agents.some(agent => mode(policy, id, agent) !== "inherit");
}

export function projectBadge(policy: AccountPriority | undefined, id: string) {
  if (!policy) return "";
  if (policy.paused_projects?.includes(id)) return tr("Priority paused");
  if (!policy.projects[id]) return "";
  const summary = agents.filter(a => mode(policy, id, a) !== "inherit")
    .map(a => mode(policy, id, a) === "off" ? tr("No priority for %1", agentLabel(a)) : tr("%1 custom", agentLabel(a)));
  return summary.join(", ") || tr("Saved order");
}

export function priorityOrigin(from: string) {
  return from === "projects" ? tr("Projects") : from === "settings" ? tr("Settings") : tr("Accounts");
}

interface Entry { name: string; machines: string[]; members: Profile[]; plan: string; alias?: boolean }
function accountPlan(member: Profile) {
  const identity = member.usage?.identity;
  const method = identity?.auth_method?.toLowerCase().replaceAll(" ", "_");
  const plan = identity?.plan?.trim() || "";
  if (member.state === "apikey" || method === "api_key" || method === "apikey") {
    return [tr("API key"), /^api[ _]?key$/i.test(plan) ? "" : plan].filter(Boolean).join(" / ");
  }
  return method === "chatgpt" && !/chatgpt/i.test(plan) ? ("ChatGPT " + plan).trim() : plan;
}

export function catalog(accounts: Account[], start: string) {
  const options = new Map<string, Entry>();
  for (const account of accounts) {
    if (!agents.some(agent => agent === account.provider)) continue;
    for (const m of account.members) {
      const key = m.priority_key || m.id;
      const id = account.provider === start ? key : account.provider + ":" + key;
      const name = account.label || m.label || m.id;
      const entry: Entry = options.get(id) ?? { name: key === m.id && name !== m.id ? tr("%1 (profile %2)", name, m.id) : name,
        machines: [], members: [], plan: "" };
      if (!entry.plan) entry.plan = accountPlan(m);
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
