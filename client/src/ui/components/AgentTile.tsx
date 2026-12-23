import { For, Show, createSignal } from "solid-js";
import { AGENT_LABEL } from "../lib/icons";
import type { LogoPath } from "../lib/agent-logos";
import type { AgentKind } from "../sessions/types";

// Provider glyphs from IdentityBadges::paint (pen 1.4), centred at x+10.
const PROVIDER_GLYPH: Record<AgentKind, string> = {
  unknown: `<path d="M3.5 4a2.5 2.5 0 1 1 4 2C6.5 6.5 6 7 6 8M6 10h.01"/>`,
  claude: Array.from({ length: 8 }, (_, i) => `<path transform="rotate(${i * 45} 6 6)" d="M6 8V11"/>`).join(""),
  kimi: `<path d="M3 2V10M3 6L9 2M3 6L9 10"/>`,
  cursor: `<path d="M2.5 1.5L10 6L6.5 7L5 10.5Z"/>`,
  qwen: `<path d="M9 9L10.5 10.5M6 2.5A3.5 3.5 0 1 0 6 9.5A3.5 3.5 0 1 0 6 2.5Z"/>`,
  hermes: `<path d="M6 1.5V10.5M6 4C4.5 2.5 2.5 3 1.5 4C3 4 4 4.5 6 5.5C8 4.5 9 4 10.5 4C9.5 3 7.5 2.5 6 4"/>`,
  opencode: `<path d="M4 3L1 6L4 9M8 3L11 6L8 9"/>`,
  agy: `<path d="M1.5 9l3-4.5a1.8 1.8 0 0 1 3 0L10.5 9"/>`,
  codex: `<path d="M2 3L5 6L2 9M7 9H10"/>`,
  deepseek: `<path d="M2 3L5 6L2 9M7 9H10"/>`,
  sh: `<path d="M2 3L5 6L2 9M7 9H10"/>`,
};

/** The provider glyph alone (IdentityBadges::paint), for menus and filter chips. */
export function ProviderGlyph(props: { agent: AgentKind; size?: number }) {
  return (
    <svg width={props.size ?? 12} height={props.size ?? 12} viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" innerHTML={PROVIDER_GLYPH[props.agent]} />
  );
}

// The prototype's agent artwork loads once, outside the entry chunk; until
// then, and for agents without artwork, tiles show the provider glyph.
const [agentLogos, setAgentLogos] = createSignal<Readonly<Record<string, readonly LogoPath[]>>>();
let logosRequested = false;
function logoOf(agent: AgentKind): readonly LogoPath[] | undefined {
  if (agent === "sh" || agent === "unknown") return undefined;
  if (!logosRequested) {
    logosRequested = true;
    void import("../lib/agent-logos").then((module) => setAgentLogos(module.AGENT_LOGOS)).catch(() => {});
  }
  return agentLogos()?.[agent];
}

/** The large agent mark at the card's left, on a bordered tile (spec 3.1, the owner's prototype). */
export function AgentTile(props: { agent: AgentKind; size?: number }) {
  const size = () => props.size ?? 34;
  // 20 px artwork on the 34 px tile, 14 px on the compact row's 22 px tile.
  const mark = () => (size() <= 24 ? 14 : Math.round(size() * 0.59));
  return (
    <span class="agent-tile" style={{ "--agent": `var(--z-agent-${props.agent})`, "--tile": `${size()}px` }} title={AGENT_LABEL[props.agent]}>
      <Show when={logoOf(props.agent)} fallback={
        <ProviderGlyph agent={props.agent} size={mark()} />
      }>
        {(paths) => (
          <svg class="agent-logo" width={mark()} height={mark()} viewBox="0 0 24 24" aria-hidden="true">
            <For each={paths()}>{(path) => <path d={path[0]} fill={path[1]} />}</For>
          </svg>
        )}
      </Show>
    </span>
  );
}
