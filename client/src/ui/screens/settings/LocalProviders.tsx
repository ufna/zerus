import { For, Show, onCleanup } from "solid-js";
import { extensionsPaused } from "../../../extensions/diagnostics";
import {
  canRemoveProvider, providerAction, providerLimit, providerRegistry, type InstalledProvider, type ProviderIssue,
} from "../../../extensions/localProviders";
import { openInstalledProvider } from "../../../extensions/providerWorkspace";
import { tr, trNoop, uiLanguage } from "../../../i18n";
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

function AccessHelp() {
  return <p>{tr("In a local terminal, list approvals with %1. Use %2 with the matching owner and grant to suspend access.",
    "echo '{}' | hgs extension provider access --json", "hgs extension provider suspend --json")}</p>;
}

function providerStatus(item: InstalledProvider) {
  switch (item.session?.phase) {
    case "ready": return tr("Disabled");
    case "enrolling": return tr("Setup incomplete");
    case "active": return tr("Session access active");
    case "closing": return tr("Disabling");
    case "expired": return tr("Access expired");
    case "ended": return tr("Access ended");
    case "unavailable": return tr("Access unverified");
    default: return !item.enabled ? tr("Disabled") : !inventory()?.available ? tr("Unavailable") :
      extensionsPaused() ? tr("Paused for diagnostics") : tr("Enabled");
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
    <Show when={issue() === "store" || issue() === "read"}><AccessHelp /></Show>
    <For each={props.entries}>{item => {
      let current = true;
      onCleanup(() => { current = false; });
      const active = () => item.enabled && inventory()?.available && !extensionsPaused();
      const action = providerAction(item);
      const session = item.session;
      const key = localProviderKey(item);
      return <ExtensionCard kind="local-provider" id={item.id} title={item.name}
        location={session ? "provider.session/1" : "provider.view/1"}
        icon={<Icon name="layers" size={18} />}
        summary={session ? tr("Codex sessions (%1)", session.targets) : <bdi dir="ltr">{item.id}</bdi>}
        status={providerStatus(item)}
        tone={active() || session?.phase === "active" ? "active" :
          action === "disable" || session?.phase === "unavailable" ? "neutral" : "muted"}
        expanded={props.selected === key} onExpand={open => props.select(open ? key : undefined)}
        control={<>
          <Show when={active()}>
            <button type="button" class="btn small" disabled={!!pending()}
              onClick={() => current && !pending() && openInstalledProvider(item)}>{tr("Open")}</button>
          </Show>
          <Show when={action}>{op =>
            <button type="button" class="btn small" disabled={!!pending() || (op() === "enable" && (!inventory()?.available || extensionsPaused()))}
              onClick={() => current && providerRegistry.change(op(), item)}>
              {op() === "enable" ? tr("Enable…") : item.enabled ? tr("Disable") : tr("Finish disabling")}
            </button>
          }</Show>
        </>}>
        <p>{tr("Only enable code you trust. Zerus does not verify the publisher.")}</p>
        <Show when={session} fallback={<>
          <p>{tr("This provider can use its own files and what you enter here. It cannot read your conversations or use the network.")}</p>
          <p>{tr("Disabling keeps this provider’s private data. Removing it deletes that data.")}</p>
        </>}>{access => <>
          <p><code dir="ltr">{item.id}</code></p>
          <Show when={access().phase === "unavailable"}>
            <p role="alert">{tr("Zerus cannot read the operation log. The provider may still have access.")}</p>
            <AccessHelp />
          </Show>
          <p>{tr("This provider can start Codex sessions in one local folder you choose and send instructions to them. Agents use your default settings and account permissions.")}</p>
          <p>{tr("One approval covers up to 128 starts and messages combined over 24 hours.")}</p>
          <Show when={access().phase === "active" && access().expires}>{stamp =>
            <p>{tr("Expires %1", new Date(stamp() * 1000).toLocaleString(uiLanguage()))}</p>
          }</Show>
          <p>{tr("Disabling ends access. Agents keep running. Removing the provider keeps the session history and operation log.")}</p>
          <Show when={access().phase === "ended"}>
            <p>{tr("To start fresh, remove this provider and add its file again.")}</p>
          </Show>
        </>}</Show>
        <p>SHA-256 <code dir="ltr">{item.digest}</code></p>
        <Show when={canRemoveProvider(item)}>
          <div class="set-actions">
            <button type="button" class="btn small" disabled={!!pending()}
              onClick={() => current && providerRegistry.change("remove", item)}>{tr("Remove…")}</button>
          </div>
        </Show>
      </ExtensionCard>;
    }}</For>
  </Group>;
}
