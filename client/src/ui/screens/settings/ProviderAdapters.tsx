import { For, Show } from "solid-js";
import { capabilities, type ProviderAdapter } from "../../../extensions/providerAdapters";
import { providerName } from "../../../extensions/providerPresentation";
import { launcherVisible, type LauncherId } from "../../../extensions/providerVisibility";
import { tr, trc, trNoop } from "../../../i18n";
import { targetAccountProvider } from "../../../store/accounts";
import { agentPreviews } from "../../../store/agyPreview";
import { settingsAvailable } from "../../../store/settings";
import { setPage } from "../../../store/ui";
import { AgentTile } from "../../components/AgentTile";
import { Icon } from "../../lib/icons";
import { ExtensionCard } from "./ExtensionCard";
import { openSettings } from "./sections";
import { Group, Switch } from "./ui";

// Account routing and preview membership are static. Search and expansion
// must not check sign-ins or ask any computer whether its preview is on.
function accountGroup(entry: ProviderAdapter) {
  if (!entry.accountProvider) return;
  return entry.agent === "grok" ? tr("Grok Build uses the Cursor account group.") : providerName(entry.accountProvider);
}

function previewRequirement(entry: ProviderAdapter) {
  if (Object.hasOwn(agentPreviews, entry.agent)) return tr("New sessions require the agent preview on the selected computer.");
}

export function providerRequirements(entry: ProviderAdapter): string[] {
  return [accountGroup(entry), previewRequirement(entry)].filter((value): value is string => !!value);
}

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
      const visible = () => settingsAvailable() && entry.launcher ? launcherVisible(entry.launcher) : undefined;
      const preview = () => previewRequirement(entry);
      return <ExtensionCard kind="provider" id={entry.id} title={entry.label}
        icon={<Show when={entry.kind} fallback={<span class="adapter-protocol"><Icon name="plug" size={17} /></span>}>
          {kind => <AgentTile agent={kind()} size={30} />}
        </Show>}
        status={visible() === undefined ? tr("Unknown") : visible() ? tr("Visible") : tr("Hidden")}
        tone={visible() === undefined ? "neutral" : visible() ? "active" : "muted"}
        summary={<span class="adapter-tags">
          <For each={entry.capabilities}>{key => <span class="chip">{tr(capabilities[key].label)}</span>}</For>
        </span>}
        control={<Show when={entry.launcher}>{id =>
          <span title={tr("Show %1 in New session", entry.label)}>
            <Switch checked={launcherVisible(id())} label={tr("Show %1 in New session", entry.label)}
              disabled={props.disabled} onChange={on => props.onChange(id(), on)} />
          </span>
        }</Show>}
        expanded={props.selected === entry.id} onExpand={value => props.select(value ? entry.id : undefined)}>
        <div class="adapter-info">
          <dl>
            <Show when={accountGroup(entry)}>{group => <><dt>{tr("Accounts")}</dt><dd>{group()}</dd></>}</Show>
            <Show when={preview()}>{hint => <><dt>{trc("agent release", "Preview")}</dt><dd>{hint()}</dd></>}</Show>
            <For each={entry.capabilities}>{key => <>
              <dt>{tr(capabilities[key].label)}</dt><dd>{tr(capabilities[key].hint)}</dd>
            </>}</For>
          </dl>
          <div class="set-actions">
            <Show when={entry.accountProvider}>{provider =>
              <button class="btn small" type="button" onClick={() => {
                targetAccountProvider(provider());
                setPage("accounts");
              }}>{tr("Open accounts")}</button>}
            </Show>
            <Show when={preview()}>
              <button class="btn small" type="button" onClick={() => openSettings("agents")}>{tr("Manage agent previews")}</button>
            </Show>
            <Show when={entry.agent === "claude"}>
              <button class="btn small" type="button" onClick={() => openSettings("claude-gateway")}>{tr("Claude Code backend")}</button>
            </Show>
          </div>
        </div>
      </ExtensionCard>;
    }}</For>
  </Group>;
}
