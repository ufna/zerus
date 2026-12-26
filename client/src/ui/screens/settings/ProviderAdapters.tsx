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
import { BuiltinVersions } from "./PackageCompatibility";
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

// Describe what the person can do, leaving the full protocol and capability
// inventory in the disclosure. This is safe to index without opening a card.
export function providerSummary(entry: ProviderAdapter): string {
  if (Object.hasOwn(agentPreviews, entry.agent)) return tr("Enable the preview on the computer running the agent.");
  if (entry.agent === "claude") return tr("Use Claude Code directly or through a gateway.");
  if (entry.agent === "grok") return tr("Find Grok Build under Cursor accounts.");
  if (entry.agent === "cursor") return tr("Start sessions with the Cursor agent.");
  if (entry.capabilities.includes("catalog")) return tr("Choose a model and reasoning level for new sessions.");
  if (entry.capabilities.includes("binding")) return tr("Matches saved sessions to the right agent.");
  return tr("Show in New session");
}

export function ProviderAdapters(props: {
  entries: ProviderAdapter[];
  selected?: string;
  disabled: boolean;
  onChange(id: LauncherId, on: boolean): void;
  select(id?: string): void;
}) {
  return <Group anchor="provider-adapters" title={trNoop("Providers")} class="adapter-list"
    aside={<span class="adapter-scope">{tr("Show in New session")}</span>}
    hint={trNoop("Choose which agents appear in New session on this device. Existing sessions and account priorities stay unchanged.")}>
    <For each={props.entries}>{entry => {
      const visible = () => settingsAvailable() && entry.launcher ? launcherVisible(entry.launcher) : undefined;
      const preview = () => previewRequirement(entry);
      return <ExtensionCard kind="provider" id={entry.id} title={entry.label}
        icon={<Show when={entry.kind} fallback={<Icon name="plug" size={18} />}>
          {kind => <AgentTile agent={kind()} size={34} />}
        </Show>}
        status={visible() === undefined ? tr("Unknown") : visible() ? tr("Visible") : tr("Hidden")}
        tone={visible() === undefined ? "neutral" : visible() ? "active" : "muted"}
        summary={providerSummary(entry)}
        control={<Show when={entry.launcher}>{id =>
          <span class="adapter-visibility" title={tr("Show %1 in New session", entry.label)}>
            <Switch checked={visible() === true} label={tr("Show %1 in New session", entry.label)}
              disabled={props.disabled || visible() === undefined} onChange={on => props.onChange(id(), on)} />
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
        <BuiltinVersions contracts={entry.contracts} />
      </ExtensionCard>;
    }}</For>
  </Group>;
}
