import { accountsPage } from "../store/accounts";
import { catalog, visitCandidates } from "../store/catalog";
import { machineCards } from "../store/machines";
import { modelServers } from "../store/modelServers";
import type { Session } from "../ui/sessions/types";

export const sessionTargetLimit = 16;
export const sessionOwnerLimit = 4;

export type Placement = { agent: "codex" | "claude" | "kimi"; computer: string; name?: string };
export type SelectedSession = { launch_id: string; session_id: string; run_id: string; conversation_id: string };
export type ProviderServer = { name: string; root: string };
export type SessionTarget = Placement & {
  machine?: string; folder?: string; separateFolder?: true; account?: string; model?: string; effort?: string;
  server?: ProviderServer; selected?: SelectedSession;
};
export type ProviderModels = {
  key: string; choices: ReadonlyMap<string, string>; efforts?: ReadonlyMap<string, readonly string[]>;
};
// Model IDs must also fit the launcher's 120-byte hook record.
export const validModelId = (id: unknown): id is string =>
  typeof id === "string" && /^[A-Za-z0-9][A-Za-z0-9._-]{0,119}$/.test(id);
export const validServerModel = (id: unknown): id is string =>
  typeof id === "string" && /^(?![-/])[A-Za-z0-9._:/@+-]{1,120}$/.test(id) &&
  !id.split("/").some(part => !part || part === "." || part === "..");
const commonEfforts = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];
export const validTargetEffort = (agent: Placement["agent"], value: unknown): value is string =>
  agent !== "kimi" && typeof value === "string" && (commonEfforts.includes(value) || agent === "codex" && value === "persistent");

const uuid = (id: string) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(id)
  && id !== "00000000-0000-0000-0000-000000000000";

export function selection(row: Session | undefined): SelectedSession | undefined {
  if (!row?.tracked || row.state !== "running" || row.archiveId || row.backend ||
      catalog.computers[row.computer]?.status !== "live" ||
      !row.launchId || !row.sessionId || !row.runId || !row.conversationId) return;
  const pin = { launch_id: row.launchId, session_id: row.sessionId, run_id: row.runId, conversation_id: row.conversationId };
  const native = row.agent === "kimi" ? pin.conversation_id.startsWith("session_") && uuid(pin.conversation_id.slice(8))
    : (row.agent === "codex" || row.agent === "claude") && uuid(pin.conversation_id);
  if (native && uuid(pin.launch_id) && uuid(pin.session_id) && uuid(pin.run_id)) return pin;
}

export function existingRow(computer: string, agent: Placement["agent"], pin: SelectedSession) {
  if (!pin || Object.keys(pin).length !== 4) return;
  const rows = visitCandidates(computer, pin.session_id);
  const current = rows.length === 1 && rows[0].agent === agent ? selection(rows[0]) : undefined;
  if (current && current.run_id === pin.run_id && current.conversation_id === pin.conversation_id &&
      current.launch_id === pin.launch_id) return rows[0];
}

const alias = (name: unknown): name is string =>
  typeof name === "string" && /^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$/.test(name);

// Paths belong to one review. An existing session can also show its original label.
export function validPlacement(row: unknown): row is Placement {
  return !!row && typeof row === "object" && !Array.isArray(row) &&
    "agent" in row && (row.agent === "codex" || row.agent === "claude" ||
      row.agent === "kimi" && ("selected" in row || "name" in row)) &&
    "computer" in row && (row.computer === "" || alias(row.computer));
}

export function peerId(computer: string) {
  const card = machineCards[computer], id = card?.machine_id;
  if (alias(computer) && card?.ok === true && card.local_sessions !== false &&
      (card.platform === "linux" || card.platform === "macos") && catalog.computers[computer]?.status === "live" &&
      id && uuid(id) && id !== machineCards[""]?.machine_id) return id;
}

export function validRemoteFolder(folder: unknown): folder is string {
  return typeof folder === "string" && folder.length <= 1024 && folder.startsWith("/") &&
    folder === folder.trim() && !/\p{C}|(?! )\p{Z}/u.test(folder) &&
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

// hgs lists the canonical root. Keep its exact spelling through review.
function serverRoot(root: string) {
  if (typeof root !== "string" || root.length > 512 || !/^https?:\/\//.test(root) ||
      /[^\x21-\x7e]|[@?#\\%<>\x60]/.test(root) || root.endsWith("/") || root.endsWith("/v1")) return false;
  const parts = root.split("/"), authority = parts[2];
  if (!authority || authority.endsWith(":") || /["{}|^]/.test(authority) ||
      parts.some(part => part === "." || part === "..")) return false;
  try {
    const url = new URL(root);
    return !!url.hostname && url.port !== "0";
  } catch { return false; }
}

// Only direct servers support an exact model ID without service discovery.
// The workspace owns list reads. Never subscribe to status or run commands.
export function providerServers(agent: "codex" | "claude"): ProviderServer[] {
  const kind = agent === "codex" ? "openai" : "anthropic";
  const list = modelServers.configured(), counts = new Map<string, number>();
  for (const { name } of list) counts.set(name, (counts.get(name) ?? 0) + 1);
  return list.filter(server => server.session_preview === true && server.kind === kind &&
    (server.protocol === undefined || server.protocol === "") && typeof server.name === "string" &&
    counts.get(server.name) === 1 && /^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$/.test(server.name) &&
    serverRoot(server.base_url))
    .map(({ name, base_url }) => ({ name, root: base_url }));
}

// Group and profile keys only identify the catalog for this open editor.
// Refresh on profile changes, independent of other accounts' revisions.
// A replacement profile or machine under the same alias needs a fresh choice.
export function providerModelSource({ computer, agent, account, machine }: SessionTarget) {
  if (!account || (computer ? !machine || peerId(computer) !== machine : machine !== undefined)) return;
  let source;
  for (const group of accountsPage().accounts) for (const profile of group.members) {
    if (profile.host !== computer || profile.provider !== agent || profile.id !== account) continue;
    if (source || !group.key || !profile.key || !profile.model_supported ||
        !profile.online || !profile.installed || profile.state === "signed-out") return;
    const expected = { computer, ...(machine && { machine }), provider: agent, id: account,
      home: profile.home ?? "", auth_revision: profile.auth_revision ?? "" };
    const identity = JSON.stringify([group.key, profile.key, expected, machine ?? machineCards[""]?.machine_id]);
    const key = JSON.stringify([identity, profile.model, profile.effort, profile.state, profile.signed_in]);
    source = { account: group.key, profile: profile.key, expected, identity, key };
  }
  return source;
}

// Recheck at submission. An SSH alias may have moved while the form was open.
// The native owner verifies identity and binds the actual working folder.
export function checkedTargets(rows: SessionTarget[], count: number,
  catalogs?: readonly (ProviderModels | undefined)[]): SessionTarget[] | undefined {
  if (!Array.isArray(rows) || rows.length !== count || count < 1 || count > sessionTargetLimit) return;
  const checked: SessionTarget[] = [];
  for (const row of rows) {
    if (!validPlacement(row)) return;
    const { agent, computer, machine, folder, separateFolder, account, model, effort, server, selected } = row;
    if (computer) {
      if (!machine || peerId(computer) !== machine ||
          checked.some(prev => prev.machine === machine && prev.computer !== computer)) return;
    } else if (machine !== undefined || folder !== undefined) return;
    if (selected !== undefined) {
      if (server !== undefined || account !== undefined || model !== undefined || effort !== undefined ||
          folder !== undefined || separateFolder !== undefined || !existingRow(computer, agent, selected) ||
          Object.keys(row).length !== (computer ? 4 : 3) ||
          checked.some(prev => prev.computer === computer && prev.selected?.session_id === selected.session_id)) return;
      checked.push({ agent, computer, selected: { ...selected }, ...(machine && { machine }) });
      continue;
    }
    if (agent === "kimi" || separateFolder !== undefined && separateFolder !== true) return;
    if (server !== undefined) {
      if (computer || account !== undefined || effort !== undefined || !validServerModel(model) ||
          !server || typeof server !== "object" || Array.isArray(server) || Object.keys(server).length !== 2 ||
          !Object.hasOwn(server, "name") || !Object.hasOwn(server, "root") ||
          Object.keys(row).length !== 4 + Number(!!separateFolder)) return;
      const current = providerServers(agent).find(choice => choice.name === server.name && choice.root === server.root);
      if (!current) return;
      checked.push({ agent, computer, server: current, model, ...(separateFolder && { separateFolder }) });
      continue;
    }
    if (account !== undefined && !providerAccounts(computer, agent).has(account)) return;
    if (model !== undefined || effort !== undefined) {
      const source = providerModelSource(row), catalog = catalogs?.[checked.length];
      if (!validModelId(model) || accountsPage().catalog_loading || !source || !catalog ||
          catalog.key !== source.key || !catalog.choices.has(model)) return;
      if (effort !== undefined && (!validTargetEffort(agent, effort) || !catalog.efforts?.get(model)?.includes(effort))) return;
    }
    const identity: SessionTarget = { agent, computer, ...(account && { account }), ...(model && { model }),
      ...(effort && { effort }), ...(separateFolder && { separateFolder }) };
    if (Object.keys(row).length !== Object.keys(identity).length + (computer ? 2 : 0)) return;
    if (!computer) {
      checked.push(identity);
    } else {
      if (!validRemoteFolder(folder) || (!separateFolder && checked.some(prev =>
        prev.machine === machine && !prev.selected && !prev.separateFolder && prev.folder !== folder))) return;
      checked.push({ ...identity, machine, folder });
    }
  }
  if (new Set(checked.map(row => row.computer)).size > sessionOwnerLimit) return;
  return checked;
}
