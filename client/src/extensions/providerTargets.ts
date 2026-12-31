import { accountsPage } from "../store/accounts";
import { catalog } from "../store/catalog";
import { machineCards } from "../store/machines";

export type Placement = { agent: "codex" | "claude"; computer: string };
export type SessionTarget = Placement & { machine?: string; folder?: string; account?: string };

const alias = (name: unknown): name is string =>
  typeof name === "string" && /^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$/.test(name);

// The inventory only names agents and computers. Paths belong to one review.
export function validPlacement(row: unknown): row is Placement {
  return !!row && typeof row === "object" && !Array.isArray(row) &&
    "agent" in row && (row.agent === "codex" || row.agent === "claude") &&
    "computer" in row && (row.computer === "" || alias(row.computer));
}

export function peerId(computer: string) {
  const card = machineCards[computer], id = card?.machine_id;
  if (alias(computer) && card?.ok === true && card.local_sessions !== false &&
      (card.platform === "linux" || card.platform === "macos") && catalog.computers[computer]?.status === "live" &&
      id && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id) &&
      id !== "00000000-0000-0000-0000-000000000000" && id !== machineCards[""]?.machine_id) return id;
}

export function validRemoteFolder(folder: unknown): folder is string {
  return typeof folder === "string" && folder.length <= 1024 && folder.startsWith("/") &&
    folder === folder.trim() && !/[\p{Cc}\p{Cs}\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/u.test(folder) &&
    !folder.slice(1).split("/").some(part => !part || part === "." || part === ".." || part !== part.trim()) &&
    new TextEncoder().encode(folder).length <= 1024;
}

// Individual profiles matter here. A grouped account may contain different
// profile IDs on several computers, including a named native profile.
export function providerAccounts(computer: string, agent: Placement["agent"]) {
  const choices = new Map<string, string>();
  for (const group of accountsPage().accounts) for (const profile of group.members) {
    if (profile.host !== computer || profile.provider !== agent || !profile.installed || !profile.online ||
        profile.state === "signed-out" || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(profile.id)) continue;
    const name = profile.label;
    choices.set(profile.id, name && name !== profile.id ? name + " (" + profile.id + ")" : profile.id);
  }
  return choices;
}

// Recheck at submission. An SSH alias may have moved while the form was open.
// The native owner verifies identity and binds the actual working folder.
export function checkedTargets(rows: SessionTarget[], count: number): SessionTarget[] | undefined {
  if (!Array.isArray(rows) || rows.length !== count || count < 1 || count > 4) return;
  const checked: SessionTarget[] = [];
  for (const row of rows) {
    if (!validPlacement(row)) return;
    const { agent, computer, machine, folder, account } = row;
    if (account !== undefined && !providerAccounts(computer, agent).has(account)) return;
    const identity = { agent, computer, ...(account && { account }) };
    if (Object.keys(row).length !== Object.keys(identity).length + (computer ? 2 : 0)) return;
    if (!computer) {
      checked.push(identity);
    } else {
      if (!machine || peerId(computer) !== machine || !validRemoteFolder(folder) ||
          checked.some(prev => prev.machine === machine && (prev.computer !== computer || prev.folder !== folder))) return;
      checked.push({ ...identity, machine, folder });
    }
  }
  return checked;
}
