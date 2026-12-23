import { tr } from "../../../i18n";
import type { Account } from "../../../types";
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

interface Entry { name: string; machines: string[]; available: boolean }
export function catalog(accounts: Account[], start: string) {
  const options = new Map<string, Entry>();
  for (const account of accounts) {
    if (!agents.includes(account.provider)) continue;
    for (const m of account.members) {
      const key = m.priority_key || m.id;
      const id = account.provider === start ? key : account.provider + ":" + key;
      const name = account.label || m.label || m.id;
      const entry = options.get(id) ?? { name: key === m.id && name !== m.id ? tr("%1 (profile %2)", name, m.id) : name,
        machines: [] as string[], available: false };
      if (m.machine && !entry.machines.includes(m.machine)) entry.machines.push(m.machine);
      entry.available ||= m.online && m.installed && m.signed_in;
      options.set(id, entry);
    }
  }
  return options;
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
