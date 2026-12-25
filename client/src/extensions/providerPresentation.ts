// Trusted presentation contributions, ordered as in New session. The kind
// selects the existing glyphs, logo and theme color. Availability, account
// eligibility and native commands belong to their respective hosts.
export const providerPresentations = Object.freeze([
  { id: "codex",    kind: "codex",    label: "Codex" },
  { id: "claude",   kind: "claude",   label: "Claude" },
  { id: "kimi",     kind: "kimi",     label: "Kimi" },
  { id: "qwen",     kind: "qwen",     label: "Qwen Code" },
  { id: "hermes",   kind: "hermes",   label: "Hermes Agent" },
  { id: "cursor",   kind: "cursor",   label: "Cursor" },
  { id: "agy",      kind: "agy",      label: "Google Antigravity" },
  { id: "dsh",      kind: "deepseek", label: "DeepSeek" },
  { id: "opencode", kind: "opencode", label: "OpenCode" },
] as const);

export type ProviderPresentation = typeof providerPresentations[number];
export type ProviderId = ProviderPresentation["id"];
export type AgentKind = ProviderPresentation["kind"] | "sh" | "unknown";

const byIdentity = new Map<string, ProviderPresentation>();
for (const entry of providerPresentations) {
  Object.freeze(entry);
  byIdentity.set(entry.id, entry);
  byIdentity.set(entry.kind, entry);
}

/** Match only exact provider IDs and badge kinds. Shell is a separate badge. */
export const providerPresentation = (id: string) => byIdentity.get(id);
export const providerName = (id: string) => id === "sh" ? "Shell" : providerPresentation(id)?.label ?? id;

export const AGENT_LABEL = Object.freeze(Object.fromEntries([
  ...providerPresentations.map(entry => [entry.kind, entry.label]),
  ["sh", providerName("sh")], ["unknown", "Unknown"],
]) as Record<AgentKind, string>);

// Only catalog rows accept case differences and terminal program aliases.
const shells = new Set(["sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "shell"]);
export function agentKind(agent: string | undefined): AgentKind {
  const key = (agent ?? "").toLowerCase();
  return providerPresentation(key)?.kind ?? (shells.has(key) ? "sh" : "unknown");
}
