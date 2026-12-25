import { For, Show } from "solid-js";
import { capabilities, type ProviderAdapter } from "../../../extensions/providerAdapters";
import { tr, trNoop } from "../../../i18n";
import { targetAccountProvider } from "../../../store/accounts";
import { agentPreviews } from "../../../store/agyPreview";
import { setPage } from "../../../store/ui";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";
import { openSettings } from "./sections";
import { Group } from "./ui";

export function ProviderAdapters(props: {
  entries: ProviderAdapter[];
  selected?: string;
  select(id?: string): void;
}) {
  return <Group anchor="provider-adapters" title={trNoop("Provider adapters")}
    hint={trNoop("These adapters ship with Zerus and stay available for existing sessions. Check Accounts for installations and sign-in on each computer.")}>
    <For each={props.entries}>{entry => {
      const open = () => props.selected === entry.id;
      const preview = Object.hasOwn(agentPreviews, entry.agent);
      return <article class="adapter-row" data-setting={entry.id}>
        <button type="button" class="adapter-toggle" aria-expanded={open()} onClick={() => props.select(open() ? undefined : entry.id)}>
          <Show when={entry.kind} fallback={<span class="adapter-protocol"><Icon name="plug" size={17} /></span>}>
            {kind => <AgentTile agent={kind()} size={30} />}
          </Show>
          <strong>{entry.label}</strong>
          <span class="adapter-tags">
            <For each={entry.capabilities}>{key => <span class="chip">{tr(capabilities[key].label)}</span>}</For>
          </span>
          <Icon name="chevron-down" size={15} />
        </button>
        <Show when={open()}>
          <div class="adapter-info">
            <code>{entry.id}</code>
            <Show when={entry.agent === "grok"}>
              <p>{tr("Grok Build uses the Cursor account group.")}</p>
            </Show>
            <dl><For each={entry.capabilities}>{key => <>
              <dt>{tr(capabilities[key].label)}</dt><dd>{tr(capabilities[key].hint)}</dd>
            </>}</For></dl>
            <div class="set-actions">
              <Show when={entry.accountProvider}>{provider =>
                <button class="btn small" type="button" onClick={() => {
                  targetAccountProvider(provider());
                  setPage("accounts");
                }}>{tr("Open accounts")}</button>}
              </Show>
              <Show when={preview}>
                <button class="btn small" type="button" onClick={() => openSettings("agents")}>{tr("Manage agent previews")}</button>
              </Show>
              <Show when={entry.agent === "claude"}>
                <button class="btn small" type="button" onClick={() => openSettings("claude-gateway")}>{tr("Claude Code backend")}</button>
              </Show>
            </div>
          </div>
        </Show>
      </article>;
    }}</For>
  </Group>;
}
