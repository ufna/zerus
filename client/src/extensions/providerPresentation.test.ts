// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { expect, it } from "vitest";
import { agentKind } from "../store/catalog";
import { ProviderGlyph } from "../ui/components/AgentTile";
import { AGENT_LABEL, AgentGlyph, Icon } from "../ui/lib/icons";
import { providerName } from "../ui/lib/usage";
import { AccountPicker } from "../ui/sessions/AccountPicker";
import { SWITCH_AGENTS, agentLabel } from "../ui/sessions/switch-ui";
import { MEMBER_AGENTS } from "../ui/teams/member-edit";
import { providers } from "../ui/usage/report";
import { providerPresentation, providerPresentations } from "./providerPresentation";

const expected = [
  ["codex", "codex", "Codex"],
  ["claude", "claude", "Claude"],
  ["kimi", "kimi", "Kimi"],
  ["qwen", "qwen", "Qwen Code"],
  ["hermes", "hermes", "Hermes Agent"],
  ["cursor", "cursor", "Cursor"],
  ["agy", "agy", "Google Antigravity"],
  ["dsh", "deepseek", "DeepSeek"],
  ["opencode", "opencode", "OpenCode"],
] as const;

it("keeps New session order and maps command and badge identities to the same entry", () => {
  expect(providerPresentations.map(({ id, kind, label }) => [id, kind, label])).toEqual(expected);
  for (const [id, kind, label] of expected) {
    const entry = providerPresentation(id);
    expect(entry?.kind).toBe(kind);
    expect(providerPresentation(kind)).toBe(entry);
    expect(agentKind(id.toUpperCase())).toBe(kind);
    expect(agentKind(kind)).toBe(kind);
    expect(AGENT_LABEL[kind]).toBe(label);
    expect(providerName(id)).toBe(label);
    expect(providerName(kind)).toBe(label);
  }
});

it("resolves terminal aliases only for catalog badges and leaves unknown providers alone", () => {
  for (const shell of ["sh", "BASH", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "shell"]) {
    expect(providerPresentation(shell)).toBeUndefined();
    expect(agentKind(shell)).toBe("sh");
    expect(providerName(shell)).toBe(shell === "sh" ? "Shell" : shell);
  }
  for (const id of ["unknown", "grok", "future", "__proto__", "constructor", "dsh "]) {
    expect(providerPresentation(id)).toBeUndefined();
    expect(providerName(id)).toBe(id);
    expect(agentKind(id)).toBe("unknown");
  }
  expect(agentKind(undefined)).toBe("unknown");
  expect(AGENT_LABEL.unknown).toBe("Unknown");
  expect(AGENT_LABEL.sh).toBe("Shell");
});

it("preserves the narrower Switch, Teams and usage report identities", () => {
  expect(SWITCH_AGENTS).toEqual(["claude", "codex", "kimi"]);
  expect(SWITCH_AGENTS.map(agentLabel)).toEqual(["Claude", "Codex", "Kimi"]);
  expect(agentLabel("dsh")).toBe("dsh");
  expect(agentLabel(undefined)).toBe("");
  expect(MEMBER_AGENTS.map(providerName)).toEqual(["Claude", "Codex", "Kimi", "DeepSeek", "Cursor"]);
  expect(Object.entries(providers)).toEqual([
    ["codex", "Codex"], ["claude", "Claude"], ["agy", "Antigravity"], ["kimi", "Kimi"],
    ["dsh", "DeepSeek"], ["qwen", "Qwen Code"], ["hermes", "Hermes"], ["opencode", "OpenCode"],
  ]);
});

it("renders each command's two glyphs and preserves the account picker's terminal fallback", () => {
  const host = document.createElement("div");
  const rows = [...expected.map(([id]) => String(id)), "deepseek", "CODEX", "future", "sh"].map(provider => ({
    provider, key: provider, name: provider, shell: provider === "sh", summary: "", usage: undefined,
    tone: undefined, tooltip: "", accessible: provider,
  }));
  const dispose = render(() => createComponent(AccountPicker, {
    id: "agents", rows, selected: 0, enabled: true, onChoose() {}, onSubmit() {},
  }), host);
  const markup = (renderGlyph: () => ReturnType<typeof Icon>) => {
    const target = document.createElement("div");
    const release = render(renderGlyph, target);
    try { return target.innerHTML; } finally { release(); }
  };
  try {
    const logos = [...host.querySelectorAll(".ns-acc-logo")];
    expect(logos).toHaveLength(rows.length);
    for (const [index, [, kind]] of expected.entries()) {
      expect(logos[index].innerHTML).toBe(markup(() => createComponent(AgentGlyph, { agent: kind, size: 26 })));
      expect(logos[index].querySelector("svg")?.childElementCount).toBeGreaterThan(0);
      expect(markup(() => createComponent(ProviderGlyph, { agent: kind }))).toContain("<path");
    }
    const terminal = markup(() => createComponent(Icon, { name: "terminal", size: 26 }));
    for (const fallback of logos.slice(expected.length)) expect(fallback.innerHTML).toBe(terminal);
  } finally { dispose(); }
});
