import { invoke } from "@tauri-apps/api/core";
import { For, Show, createSignal, onCleanup } from "solid-js";
import { ProviderSurface } from "./ProviderSurface";
import type { Translate } from "./ProviderView";
import { createProviderChannel, opaque, providerNames, type ProviderChannel } from "./provider";

type ConsolePage = { id: string; channel: ProviderChannel };
type Panel = { connection: string; pages: ConsolePage[] };

// Neither the installed provider inventory nor the session tabs change when
// an operator connects. Its page names may even match installed providers.
async function release(connection: string) {
  try { await invoke("provider_console_disconnect", { connection }); }
  catch { /* The handle dies on replacement or desktop exit. */ }
}

export function ProviderConsole(props: { tr: Translate }) {
  const tr = props.tr;
  const [panel, setPanel] = createSignal<Panel>();
  const [pending, setPending] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  let mounted = true;
  function disconnect() {
    const active = panel();
    setPanel(undefined);
    if (active) void release(active.connection);
  }
  onCleanup(() => {
    mounted = false;
    disconnect();
  });
  async function connect() {
    if (!mounted || pending() || panel()) return;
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
        void release(connection);
        if (mounted) setFailed(true);
        return;
      }
      setPanel({ connection, pages: names.map(id => ({ id, channel: createProviderChannel(connection) })) });
    } catch { if (mounted) setFailed(true); }
    finally { if (mounted) setPending(false); }
  }
  return <section class="provider-console">
    <Show when={panel()} keyed fallback={
      <div class="provider-connect">
        <span>{tr("Choose the folder of a running console to open it here.")}</span>
        <button type="button" class="btn small" disabled={pending()} onClick={connect}>
          {pending() ? tr("Connecting…") : tr("Connect local console…")}
        </button>
        <Show when={failed()}><p role="alert" class="set-foot">
          {tr("Could not connect. Check that the console is running and its folder is private.")}
        </p></Show>
      </div>
    }>{active => {
      const [page, choose] = createSignal(active.pages[0]);
      return <div class="provider-panel">
        <header>
          <div class="provider-connect">
            <strong>{tr("Connected to a local console")}</strong>
            <button type="button" class="btn small" onClick={disconnect}
              disabled={active.pages.some(item => item.channel.busy())}>{tr("Disconnect")}</button>
          </div>
          <p>{tr("Actions and submitted files go to this console. Closing this panel leaves its work running.")}</p>
        </header>
        <div class="provider-picker" role="group" aria-label={tr("Console pages")}>
          <For each={active.pages}>{item =>
            <button type="button" class="btn" aria-pressed={page() === item} onClick={() => choose(item)}>
              <bdi dir="ltr">{item.id}</bdi>
            </button>
          }</For>
        </div>
        <Show when={page()} keyed>{item =>
          <ProviderSurface binding={{ provider: item.id, surface: "page", selection: null }}
            pageChannel={item.channel} current={() => mounted && active === panel() && item === page()}
            tr={tr} />
        }</Show>
      </div>;
    }}</Show>
  </section>;
}
