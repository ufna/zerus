import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import { createStore } from "solid-js/store";
import { providerRegistry, type InstalledProvider } from "../../../extensions/localProviders";
import { peerId, providerAccounts, validRemoteFolder, type Placement } from "../../../extensions/providerTargets";
import { tr } from "../../../i18n";
import { loadMarkCatalogs } from "../../../store/accounts";
import { machineCards } from "../../../store/machines";
import { Dropdown } from "../../lib/Dropdown";
import { TextInput } from "../../lib/TextField";

const agents = [{ value: "codex", label: "Codex" }, { value: "claude", label: "Claude" }] as const;
export function SessionPlacements(props: { rows: readonly Placement[] }) {
  return <ol class="provider-placements">
    <For each={props.rows}>{row => {
      const agent = row.agent === "codex" ? "Codex" : "Claude";
      return <li>{row.computer ? tr("%1 on %2", agent, row.computer) : tr("%1 on this computer", agent)}</li>;
    }}</For>
  </ol>;
}

type Slot = { agent: Placement["agent"]; route: string; account: string };

// Keep paths inside the mounted editor, keyed by both SSH alias and computer
// identity. A replacement under the same alias must be chosen from scratch.
export function SessionSetup(props: { item: InstalledProvider; disabled: boolean; cancel(): void }) {
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const count = props.item.session!.targets;
  const [slots, setSlots] = createStore<Slot[]>(Array.from({ length: count }, () => ({ agent: "codex", route: "", account: "" })));
  const [folders, setFolders] = createSignal(new Map<string, string>());
  const peers = createMemo(() => {
    const choices = new Map<string, { computer: string; machine: string }>();
    for (const computer of Object.keys(machineCards).sort()) {
      const machine = peerId(computer);
      if (machine) choices.set(computer + "/" + machine, { computer, machine });
    }
    return choices;
  });
  const selected = createMemo(() => [...new Set(slots.map(slot => slot.route).filter(Boolean))]);
  const missing = () => selected().some(key => !peers().has(key));
  const [loading, setLoading] = createSignal(false);
  const [readFailed, setReadFailed] = createSignal(false);
  const computers = createMemo(() => [...new Set(slots.filter(slot => !slot.route || peers().has(slot.route))
    .map(slot => slot.route))].sort(), [], { equals: (a, b) => a.length === b.length && a.every((v, i) => v === b[i]) });
  createEffect(() => {
    let current = true;
    onCleanup(() => { current = false; });
    const hosts = computers().map(route => route.split("/")[0]);
    setReadFailed(false);
    setLoading(!!hosts.length);
    if (hosts.length) void loadMarkCatalogs(hosts)
      .catch(() => { if (current) setReadFailed(true); })
      .finally(() => { if (current) setLoading(false); });
  });
  // Keep the available choices independent of normal selection changes.
  // A vanished account remains visible until a replacement is chosen.
  const accounts = slots.map(slot => {
    const profiles = createMemo(() => providerAccounts(slot.route.split("/")[0], slot.agent));
    const unavailable = createMemo(() => slot.account && !profiles().has(slot.account) ? slot.account : "");
    const options = createMemo(() => [
      { value: "", label: tr("Automatic at launch") },
      ...Array.from(profiles(), ([value, label]) => ({ value, label })),
      ...(unavailable() ? [{ value: unavailable(), label: tr("%1 (unavailable)", unavailable()), disabled: true }] : []),
    ]);
    return { options, unavailable };
  });
  const options = createMemo(() => [
    { value: "", label: tr("This computer") },
    ...Array.from(peers(), ([value, peer]) => ({ value, label: peer.computer,
      disabled: selected().some(key => key !== value && peers().get(key)?.machine === peer.machine) })),
    ...selected().filter(key => !peers().has(key)).map(value =>
      ({ value, label: tr("%1 (unavailable)", value.split("/")[0]), disabled: true })),
  ]);
  function update(i: number, patch: Partial<Slot>) {
    setSlots(i, { account: "", ...patch });
    if (patch.route !== undefined) setFolders(previous => new Map([...previous].filter(([key]) => selected().includes(key))));
  }
  const invalid = () => missing() || selected().some(key => !validRemoteFolder(folders().get(key))) ||
    accounts.some(choice => !!choice.unavailable());
  function submit() {
    if (!mounted || props.disabled || invalid()) return;
    void providerRegistry.change("enable", props.item, slots.map(({ agent, route, account }) => ({
      agent, ...(route ? { ...peers().get(route)!, folder: folders().get(route) } : { computer: "" }),
      ...(account && { account }),
    })));
  }
  return <div class="provider-setup">
    <For each={slots}>{(slot, i) => <div class="provider-slot">
      <span>{tr("Session %1", i() + 1)}</span>
      <Dropdown class="field set-select" aria-label={tr("Agent for session %1", i() + 1)} disabled={props.disabled}
        options={agents} value={slot.agent} onChange={agent => {
          if (agent === "codex" || agent === "claude") update(i(), { agent });
        }} />
      <Dropdown class="field set-select" aria-label={tr("Computer for session %1", i() + 1)} disabled={props.disabled}
        options={options()} value={slot.route} onChange={route => update(i(), { route })} />
      <Show keyed when={slot.route + "/" + slot.agent + "/" + loading()}>{_identity =>
        <Dropdown class="field set-select" aria-label={tr("Account for session %1", i() + 1)}
          disabled={props.disabled || !!slot.route && !peers().has(slot.route)}
          value={slot.account} options={accounts[i()].options()}
          onChange={account => update(i(), { account })} />
      }</Show>
    </div>}</For>
    <Show when={loading()}><p role="status">{tr("Loading accounts…")}</p></Show>
    <Show when={readFailed()}><p role="alert">{tr("Accounts are unavailable.")}</p></Show>
    <Show when={missing()}>
      <p role="alert">{tr("A selected computer is offline or has changed. Reconnect it or choose another computer.")}</p>
    </Show>
    <Show when={slots.some(slot => !slot.route)}>
      <p>{tr("You’ll choose the local folder in the next step.")}</p>
    </Show>
    <p>{tr("Remote computers need a working SSH connection with a confirmed host key.")}</p>
    <Show when={selected().length}>
      <p>{tr("Enter the full path of an existing folder on each remote computer.")}</p>
      <For each={selected()}>{key => <Show when={peers().has(key)}>
        <label class="provider-folder">
          {tr("Folder on %1", peers().get(key)!.computer)}
          <TextInput class="field" dir="ltr" autocomplete="off" spellcheck={false} disabled={props.disabled}
            aria-label={tr("Folder on %1", peers().get(key)!.computer)} placeholder="/path/to/project"
            value={folders().get(key) ?? ""}
            aria-invalid={!!folders().get(key) && !validRemoteFolder(folders().get(key))}
            onInput={event => setFolders(old => new Map(old).set(key, event.currentTarget.value))} />
          <Show when={!!folders().get(key) && !validRemoteFolder(folders().get(key))}>
            <span role="alert">{tr("Use an absolute path such as /home/user/project with no trailing slash.")}</span>
          </Show>
        </label>
      </Show>}</For>
    </Show>
    <div class="set-actions">
      <button type="button" class="btn small primary" disabled={props.disabled || invalid()} onClick={submit}>
        {tr("Review and enable…")}
      </button>
      <button type="button" class="btn small" disabled={!!providerRegistry.pending()} onClick={props.cancel}>{tr("Cancel")}</button>
    </div>
  </div>;
}
