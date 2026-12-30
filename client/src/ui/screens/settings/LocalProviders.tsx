import { For, Show, onCleanup } from "solid-js";
import { extensionsPaused } from "../../../extensions/diagnostics";
import {
  providerLimit, providerRegistry, type InstalledProvider, type ProviderIssue,
} from "../../../extensions/localProviders";
import { openInstalledProvider } from "../../../extensions/providerWorkspace";
import { tr, trNoop } from "../../../i18n";
import { Icon } from "../../lib/icons";
import { ExtensionCard } from "./ExtensionCard";
import { Group, Status } from "./ui";

const { inventory, pending, issue } = providerRegistry;
export const localProviderKey = (item: InstalledProvider) => "local-provider:" + item.id + ":" + item.generation;

function providerHint() {
  const state = inventory();
  if (!state) return;
  switch (state.reason) {
    case "operator": return trNoop("An external service provides the current views. Restart Zerus without it to use local providers.");
    case "platform": return trNoop("This platform cannot run local Python providers.");
    case "runtime": return trNoop("Zerus could not start the Python sandbox. Check your installation and refresh.");
  }
  if (!state.available) return trNoop("Local providers are unavailable on this computer.");
  if (state.providers.length >= providerLimit) return trNoop("You can install up to four providers. Remove one to add another.");
  return trNoop("Add a Python file (.py) for a workspace page and a session tab. Providers start disabled.");
}

function providerError(reason: ProviderIssue) {
  switch (reason) {
    case "invalid": return tr("Choose a valid Zerus provider file (.py).");
    case "duplicate": return tr("A provider with this ID is already installed.");
    case "limit": return tr("The file is too large or the provider limit has been reached.");
    case "stale": return tr("The provider changed. Refresh and review it again.");
    case "busy": return tr("Another module operation is in progress. Try again shortly.");
    case "unavailable": return tr("Local providers are unavailable on this computer.");
    case "store": return tr("Zerus could not access the provider files. Check your permissions and refresh.");
    case "read": return tr("Could not load the local provider list. Refresh to try again.");
    case "unknown": return tr("Change unconfirmed. Refresh the list before continuing.");
  }
}

export function LocalProviders(props: {
  entries: InstalledProvider[];
  selected?: string;
  select(id?: string): void;
  added(item: InstalledProvider): void;
}) {
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const add = async () => {
    if (!mounted) return;
    const item = await providerRegistry.add();
    if (item && mounted) props.added(item);
  };
  const canAdd = () => {
    const current = inventory();
    return current?.available && current.providers.length < providerLimit;
  };
  return <Group anchor="local-providers" class="local-providers" title={trNoop("Local providers")} hint={providerHint()}
    aside={<div class="extension-actions">
      <button type="button" class="icon-btn small" aria-label={tr("Refresh local providers")} title={tr("Refresh")}
        disabled={!!pending()} onClick={() => mounted && providerRegistry.refresh()}><Icon name="refresh-cw" size={15} /></button>
      <button type="button" class="btn small" disabled={!!pending() || !canAdd()} onClick={add}>
        <Icon name="plus" size={15} />{tr("Add provider…")}
      </button>
    </div>}>
    <Show when={pending()}>{op =>
      <Status kind="busy">{op() === "list" ? tr("Loading…") : tr("Working…")}</Status>
    }</Show>
    <Show when={issue()}>{reason => <p role="alert" class="set-foot">{providerError(reason())}</p>}</Show>
    <For each={props.entries}>{item => {
      let current = true;
      onCleanup(() => { current = false; });
      const active = () => item.enabled && inventory()?.available && !extensionsPaused();
      const key = localProviderKey(item);
      return <ExtensionCard kind="local-provider" id={item.id} title={item.name} location="provider.view/1"
        icon={<Icon name="layers" size={18} />} summary={<bdi dir="ltr">{item.id}</bdi>}
        status={!item.enabled ? tr("Disabled") : !inventory()?.available ? tr("Unavailable") :
          extensionsPaused() ? tr("Paused for diagnostics") : tr("Enabled")}
        tone={active() ? "active" : item.enabled ? "neutral" : "muted"}
        expanded={props.selected === key} onExpand={open => props.select(open ? key : undefined)}
        control={<>
          <Show when={active()}>
            <button type="button" class="btn small" disabled={!!pending()}
              onClick={() => current && !pending() && openInstalledProvider(item)}>{tr("Open")}</button>
          </Show>
          <button type="button" class="btn small" disabled={!!pending() || (!item.enabled && (!inventory()?.available || extensionsPaused()))}
            onClick={() => current && providerRegistry.change(item.enabled ? "disable" : "enable", item)}>
            {item.enabled ? tr("Disable") : tr("Enable…")}
          </button>
        </>}>
        <p>{tr("Only enable code you trust. Zerus does not verify the publisher.")}</p>
        <p>{tr("This provider can use its own files and what you enter here. It cannot read your conversations or use the network.")}</p>
        <p>SHA-256 <code dir="ltr">{item.digest}</code></p>
        <p>{tr("Disabling keeps this provider’s private data. Removing it deletes that data.")}</p>
        <div class="set-actions">
          <button type="button" class="btn small" disabled={!!pending()}
            onClick={() => current && providerRegistry.change("remove", item)}>{tr("Remove…")}</button>
        </div>
      </ExtensionCard>;
    }}</For>
  </Group>;
}
