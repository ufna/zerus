import { For, Show } from "solid-js";
import { capabilities, type ProviderAdapter } from "../../../extensions/providerAdapters";
import { launcherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { tr, trNoop } from "../../../i18n";
import { targetAccountProvider } from "../../../store/accounts";
import { agentPreviews } from "../../../store/agyPreview";
import { setPage } from "../../../store/ui";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";
import { openSettings } from "./sections";
import { Group, Switch } from "./ui";

export function ProviderAdapters(props: {
  entries: ProviderAdapter[];
  selected?: string;
  disabled: boolean;
  onChange(id: LauncherId, on: boolean): void;
  select(id?: string): void;
}) {
  return <Group anchor="provider-adapters" title={trNoop("Provider adapters")}
    aside={<span class="dim">{tr("Show in New session")}</span>}
    hint={trNoop("Choose which agents appear in New session on this device. Existing sessions and account priorities stay unchanged.")}>
    <For each={props.entries}>{entry => {
      const open = () => props.selected === entry.id;
      const preview = Object.hasOwn(agentPreviews, entry.agent);
      return <article class="adapter-row" data-setting={entry.id}>
        <div class="adapter-head">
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
          <Show when={entry.launcher}>{id =>
            <span title={tr("Show %1 in New session", entry.label)}>
              <Switch checked={launcherVisible(id())} label={tr("Show %1 in New session", entry.label)}
                disabled={props.disabled} onChange={on => props.onChange(id(), on)} />
            </span>
          }</Show>
        </div>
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
