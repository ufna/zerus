import { For, Show, createEffect, createSignal, createUniqueId, onCleanup } from "solid-js";
import { extensionsPaused } from "../../../extensions/diagnostics";
import {
  canRemoveProvider, canRenewProvider, defaultOperationLimit, providerAction, providerLimit, providerRegistry,
  type InstalledProvider, type ProviderIssue,
} from "../../../extensions/localProviders";
import { providerTools, watchToolReceipt } from "../../../extensions/providerTools";
import {
  activeProvider, openInstalledProvider, resultNoteNotice, sessionDocumentNotice, sessionInterruptNotice,
} from "../../../extensions/providerWorkspace";
import { tr, trNoop, uiLanguage } from "../../../i18n";
import { platform } from "../../../store/shortcuts";
import { Icon } from "../../lib/icons";
import { ProviderConsole } from "../../providers/ProviderConsole";
import { ProviderToolReceipt } from "../../providers/ProviderToolReceipt";
import { ExtensionCard } from "./ExtensionCard";
import { SessionPlacements, SessionSetup } from "./ProviderSessions";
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
    case "destination": return tr("Check the selected computers, folders and sessions. Choose another session if its agent has restarted.");
    case "server_destination": return tr("Check the selected computers, folders and sessions. Verify the server address in Settings > Model servers.");
    case "enrolling": return tr("Setup stopped before all computers confirmed access. Check their SSH connections and Zerus versions, then select Finish disabling.");
    case "settings_unsupported": return tr("A selected computer does not support one of the requested settings. Select Finish disabling, then update Zerus on that computer.");
    case "renew_unavailable": return tr("Could not extend access. Check that all computers are online and the attached sessions have not changed. The current deadline still applies.");
    case "renew_unsupported": return tr("A selected computer does not support extending access. Update Zerus on that computer before trying again.");
    case "closing": return tr("New work has stopped. Reconnect any offline computers and select Finish disabling to close access everywhere.");
    case "recovered": return tr("The change could not be confirmed directly. Check the refreshed access status before continuing.");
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

function sessionSummary(session: NonNullable<InstalledProvider["session"]>) {
  const summary = session.documentBytes
    ? session.resultTextBytes ? tr("Agent sessions (%1) with text documents and result notes", session.targets)
      : tr("Agent sessions (%1) with text documents", session.targets)
    : session.resultTextBytes ? tr("Agent sessions (%1) with result notes", session.targets)
      : tr("Agent sessions (%1)", session.targets);
  return session.interrupt ? tr("%1 — can interrupt Codex turns it started", summary) : summary;
}

function providerStatus(item: InstalledProvider) {
  switch (item.session?.phase) {
    case "ready": return tr("Disabled");
    case "enrolling": return tr("Setup incomplete");
    case "active": return tr("Session access active");
    case "renewing": return tr("Access extension incomplete");
    case "closing": return tr("Disabling");
    case "expired": return tr("Access expired");
    case "ended": return tr("Access ended");
    case "unavailable": return tr("Access unverified");
    default: return !item.enabled ? tr("Disabled") : !inventory()?.available ? tr("Unavailable") :
      extensionsPaused() ? tr("Paused for diagnostics") : tr("Enabled");
  }
}

function AccessDeadline(props: { item: InstalledProvider }) {
  const { item } = props;
  const access = item.session;
  if (!access?.expires || (access.phase !== "active" && access.phase !== "renewing")) return;
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const hint = createUniqueId();
  const previous = access.expires;
  const next = access.renewUntil;
  const date = (stamp: number) => new Date(stamp * 1000).toLocaleString(uiLanguage());
  const extendable = () => inventory()?.providers.includes(item) && canRenewProvider(item);
  return <div class="session-access-deadline">
    <div id={hint}>
      <Show when={next} fallback={tr("Expires %1", date(previous))}>{until =>
        <div role="alert">
          {tr("New work is paused. Some computers may already allow access until %1.", date(until()))}{" "}
          {extendable() ? tr("Reconnect them and finish the extension before %1, or disable access.", date(previous))
            : tr("The original deadline has passed. Disable access to close any remaining grants.")}
        </div>
      }</Show>
    </div>
    <Show when={extendable()}>
      <button type="button" class="btn small" aria-describedby={hint}
        disabled={!!pending() || !inventory()?.available || extensionsPaused()}
        onClick={() => mounted && providerRegistry.change("renew", item)}>
        {next ? tr("Finish extension…") : tr("Extend access…")}
      </button>
    </Show>
  </div>;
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
    <Show when={platform === "linux" && !extensionsPaused() && inventory()?.reason !== "operator"}>
      <ProviderConsole tr={tr} />
    </Show>
    <For each={props.entries}>{item => {
      let current = true;
      onCleanup(() => { current = false; });
      const active = () => item.enabled && inventory()?.available && !extensionsPaused();
      const action = providerAction(item);
      const session = item.session;
      const tools = session && activeProvider(item.id) === item ? providerTools(item) : undefined;
      const history = session && watchToolReceipt(item, () => tools?.pending() === "run");
      const warning = createUniqueId();
      const key = localProviderKey(item);
      const [editing, setEditing] = createSignal(false);
      const cannotEnable = () => !!pending() || !inventory()?.available || extensionsPaused();
      createEffect(() => { if (props.selected !== key) setEditing(false); });
      return <ExtensionCard kind="local-provider" id={item.id} title={item.name}
        location={session ? undefined : "provider.view/1"}
        icon={<Icon name="layers" size={18} />}
        summary={session ? sessionSummary(session) : <bdi dir="ltr">{item.id}</bdi>}
        status={providerStatus(item)}
        tone={active() || session?.phase === "active" ? "active" :
          action === "disable" || session?.phase === "unavailable" ? "neutral" : "muted"}
        expanded={props.selected === key} onExpand={open => props.select(open ? key : undefined)}
        footer={history && <>
          <AccessDeadline item={item} />
          <ProviderToolReceipt history={history} warningId={warning} />
        </>}
        control={<>
          <Show when={active()}>
            <button type="button" class="btn small" disabled={!!pending()}
              onClick={() => current && !pending() && openInstalledProvider(item)}>{tr("Open")}</button>
          </Show>
          <Show when={!editing() && action}>{op =>
            <button type="button" class="btn small" disabled={op() === "enable" ? cannotEnable() : !!pending()}
              aria-describedby={op() === "disable" && history?.pending() ? warning : undefined}
              onClick={() => current && !editing() && providerRegistry.change(op(), item)}>
              {op() === "enable" ? tr("Enable…") : item.enabled || session?.phase === "renewing" ? tr("Disable") : tr("Finish disabling")}
            </button>
          }</Show>
        </>}>
        <p>{tr("Only enable code you trust. Zerus does not verify the publisher.")}</p>
        <Show when={session} fallback={<>
          <p>{tr("This provider can use its own files and what you enter here. It cannot read your conversations or use the network.")}</p>
          <p>{tr("Disabling keeps this provider’s private data. Removing it deletes that data.")}</p>
        </>}>{access => <>
          <Show when={access().phase === "unavailable"}>
            <p role="alert">{tr("Zerus cannot read the operation log. The provider may still have access.")}</p>
            <AccessHelp />
          </Show>
          <Show when={access().placements}>{rows => <SessionPlacements rows={rows()} />}</Show>
          <Show when={!access().placements && access().expires}>
            <p>{tr("All sessions use Codex on this computer.")}</p>
          </Show>
          <div class="session-permissions">
            <strong>{tr("Permissions")}</strong>
            <ul>
              <li>{tr("This provider can start agents and send instructions without asking again. Agents use normal account permissions and can act outside the selected folders.")}</li>
              <Show when={access().resultTextBytes}>{bytes => <li>{resultNoteNotice(bytes())}</li>}</Show>
              <Show when={access().documentBytes}>{bytes => <li>{sessionDocumentNotice(bytes())}</li>}</Show>
              <Show when={access().interrupt}><li>{sessionInterruptNotice()}</li></Show>
              <li>{tr("Initial access lasts 24 hours. The combined limit for launches and messages is %1. Extending access does not reset it.",
                access().operationLimit ?? defaultOperationLimit)}</li>
            </ul>
          </div>
          <Show when={access().phase === "ready"}>
            <Show when={editing()} fallback={<>
              <p>{tr("By default, all sessions use Codex on this computer.")}</p>
              <button type="button" class="btn small" disabled={cannotEnable()}
                onClick={() => setEditing(true)}>{tr("Choose agents and computers")}</button>
            </>}>
              <SessionSetup item={item} disabled={cannotEnable()} cancel={() => setEditing(false)} />
            </Show>
          </Show>
          <Show when={access().phase === "ended"}>
            <p>{tr("To start fresh, remove this provider and add its file again.")}</p>
          </Show>
          <details class="session-provider-help">
            <summary>{tr("How it works")}</summary>
            <p>{tr("Automatic account selection uses each computer’s settings and priorities at launch.")}</p>
            <p>{tr("Disabling stops new work. Existing sessions stay open. Removing the provider keeps session history and the operation log.")}</p>
            <Show when={access().phase === "ready" || access().placements?.some(row => !!row.computer)}>
              <p>{tr("Zerus does not copy files between computers. Each folder is separate unless you share it.")}</p>
              <p>{tr("If a computer is offline, disabling stays pending. Reconnect it and select Finish disabling.")}</p>
            </Show>
            <p><code dir="ltr">{item.id}</code> <code dir="ltr">provider.session/1</code></p>
            <p>SHA-256 <code dir="ltr">{item.digest}</code></p>
          </details>
        </>}</Show>
        <Show when={!session}><p>SHA-256 <code dir="ltr">{item.digest}</code></p></Show>
        <Show when={!editing() && canRemoveProvider(item)}>
          <div class="set-actions">
            <button type="button" class="btn small" disabled={!!pending()}
              onClick={() => current && providerRegistry.change("remove", item)}>{tr("Remove…")}</button>
          </div>
        </Show>
      </ExtensionCard>;
    }}</For>
  </Group>;
}
