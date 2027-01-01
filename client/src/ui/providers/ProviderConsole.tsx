import { invoke } from "@tauri-apps/api/core";
import { For, Show, createSignal, onCleanup } from "solid-js";
import {
  attachConsole, consolePanel, disconnectConsole, releaseConsole, type ConsolePanel,
} from "../../extensions/providerConsole";
import { setPage } from "../../store/ui";
import { ProviderSurface } from "./ProviderSurface";
import type { Translate } from "./ProviderView";
import { opaque, providerNames } from "./provider";

const showProviders = () => setPage("providers");

export function ConsoleHeader(props: { active: ConsolePanel; tr: Translate }) {
  const { active, tr } = props;
  return <>
    <div class="provider-connect">
      <strong>{tr("Connected to a local console")}</strong>
      <button type="button" class="btn small" onClick={() => disconnectConsole(active)}
        disabled={active.pages.some(item => item.channel.busy())}>{tr("Disconnect")}</button>
    </div>
    <p>{tr("Actions and submitted files go to this console. Its groups and notices stay visible until you disconnect or quit Zerus.")}</p>
  </>;
}

export function ProviderConsole(props: { tr: Translate }) {
  const tr = props.tr;
  const [pending, setPending] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  let mounted = true;
  // The workspace owns an accepted connection. An outstanding folder picker
  // still belongs to this visit and cannot attach after the user leaves.
  onCleanup(() => { mounted = false; });
  async function connect() {
    if (!mounted || pending() || consolePanel()) return;
    setPending(true);
    setFailed(false);
    try {
      const reply = await invoke<unknown>("provider_console_connect");
      if (reply === null) return;
      if (!reply || typeof reply !== "object" || !("connection" in reply) || !opaque(reply.connection)) {
        setFailed(true);
        return;
      }
      const { connection } = reply;
      const names = Object.keys(reply).length === 2 && "providers" in reply
        ? providerNames({ providers: reply.providers }) : [];
      if (!mounted || !names.length) {
        void releaseConsole(connection);
        if (mounted) setFailed(true);
        return;
      }
      attachConsole(connection, names, showProviders);
    } catch { if (mounted) setFailed(true); }
    finally { if (mounted) setPending(false); }
  }
  return <section class="provider-console">
    <Show when={consolePanel()} keyed fallback={
      <div class="provider-connect">
        <span>{tr("Choose the folder of a running console to open it here.")}</span>
        <button type="button" class="btn small" disabled={pending()} onClick={connect}>
          {pending() ? tr("Connecting…") : tr("Connect local console…")}
        </button>
        <Show when={failed()}><p role="alert" class="set-foot">
          {tr("Could not connect. Check that the console is running and its folder is private.")}
        </p></Show>
      </div>
    }>{active =>
      <div class="provider-panel">
        <header><ConsoleHeader active={active} tr={tr} /></header>
        <div class="provider-picker" role="group" aria-label={tr("Console pages")}>
          <For each={active.pages}>{item =>
            <button type="button" class="btn" aria-pressed={active.page() === item} onClick={() => active.choose(item)}>
              <bdi dir="ltr">{item.id}</bdi>
            </button>
          }</For>
        </div>
        <Show when={active.page()} keyed>{item =>
          <ProviderSurface binding={{ provider: item.id, surface: "page", selection: null }}
            pageChannel={item.channel} current={() => mounted && active === consolePanel() && item === active.page()}
            tr={tr} />
        }</Show>
      </div>
    }</Show>
  </section>;
}
