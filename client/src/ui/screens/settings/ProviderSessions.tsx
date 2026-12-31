import { For, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from "solid-js";
import { createStore } from "solid-js/store";
import { providerRegistry, type InstalledProvider } from "../../../extensions/localProviders";
import { existingRow, peerId, providerAccounts, selection, sessionOwnerLimit, validRemoteFolder,
  type Placement, type SelectedSession } from "../../../extensions/providerTargets";
import { tr } from "../../../i18n";
import { loadMarkCatalogs } from "../../../store/accounts";
import { catalog } from "../../../store/catalog";
import { machineCards } from "../../../store/machines";
import { Dropdown } from "../../lib/Dropdown";
import { TextInput } from "../../lib/TextField";

const agents = [{ value: "codex", label: "Codex" }, { value: "claude", label: "Claude" }] as const;
export function SessionPlacements(props: { rows: readonly Placement[] }) {
  return <ol class="provider-placements">
    <For each={props.rows}>{row => {
      const agent = row.agent === "codex" ? "Codex" : "Claude";
      return <li>{row.computer ? tr("%1 on %2", agent, row.computer) : tr("%1 on this computer", agent)}
        <Show when={row.name}>{name => <> — <bdi dir="ltr">{name()}</bdi></>}</Show></li>;
    }}</For>
  </ol>;
}

type Slot = { agent: Placement["agent"]; route: string; account: string; reuse?: boolean; pin?: SelectedSession };
const computerOf = (slot: Slot) => slot.route.split("/")[0];
const current = (slot: Slot) => slot.pin && existingRow(computerOf(slot), slot.agent, slot.pin);

function SessionPicker(props: { slot: Slot; index: number; disabled: boolean; pick(pin?: SelectedSession): void }) {
  const [query, setQuery] = createSignal("");
  const [refresh, setRefresh] = createSignal(0);
  const [candidates, setCandidates] = createSignal<{ name: string; pin: SelectedSession }[]>([]);
  const [searching, setSearching] = createSignal(false);
  createEffect(() => {
    const computer = computerOf(props.slot), agent = props.slot.agent, q = query().trim().toLowerCase();
    refresh();
    if (props.slot.pin) return;
    // Sample bounded slices without subscribing to each session. Old
    // searches stop as soon as the user types, chooses or closes the editor.
    const results: { name: string; pin: SelectedSession }[] = [];
    let timer: ReturnType<typeof setTimeout> | undefined, index = 0;
    const end = untrack(() => catalog.order.length);
    onCleanup(() => clearTimeout(timer));
    setCandidates([]);
    setSearching(true);
    function sample() {
      const last = Math.min(end, index + 256);
      for (; index < last; ++index) {
        const row = catalog.rows[catalog.order[index]];
        if (row?.computer !== computer || row.agent !== agent || !row.name.toLowerCase().includes(q)) continue;
        const pin = selection(row);
        if (pin && existingRow(computer, agent, pin) && !results.some(r => r.pin.session_id === pin.session_id))
          results.push({ name: row.name, pin });
        if (results.length === 6) break;
      }
      if (results.length < 6 && index < end) timer = setTimeout(sample, 0);
      else { setCandidates(results); setSearching(false); }
    }
    untrack(sample);
  });
  return <div class="provider-picker">
    <Show when={props.slot.pin} fallback={<>
      <TextInput class="field" placeholder={tr("Search running sessions")} aria-label={tr("Find session %1", props.index)}
        disabled={props.disabled} value={query()} onInput={e => setQuery(e.currentTarget.value)}
        onFocus={() => setRefresh(n => n + 1)} autocomplete="off" spellcheck={false} />
      <For each={candidates()} fallback={<span>{searching() ? tr("Loading…") : tr("No matching sessions. Check the agent and computer.")}</span>}>{choice =>
        <button type="button" class="btn small" disabled={props.disabled} onClick={() => props.pick(choice.pin)}>
          <bdi dir="ltr">{choice.name}</bdi><small>{choice.pin.session_id.slice(0, 8)}</small>
        </button>
      }</For>
    </>}>
      <Show when={current(props.slot)} fallback={<span role="alert">{tr("This session changed. Choose it again.")}</span>}>
        {row => <bdi dir="ltr">{row().name}</bdi>}
      </Show>
      <button type="button" class="btn small" disabled={props.disabled} onClick={() => props.pick()}>{tr("Choose another session")}</button>
    </Show>
  </div>;
}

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
  const selected = createMemo(() => [...new Set(slots.filter(slot => !slot.reuse).map(slot => slot.route).filter(Boolean))]);
  const missing = () => slots.some(slot => !!slot.route && !peers().has(slot.route));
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
  // Count existing sessions as well as launches. Replacing the sole slot
  // on one computer can still free a place for a different computer.
  const options = slots.map((_, index) => createMemo(() => {
    const other = new Set(slots.filter((_, i) => i !== index).map(slot => slot.route));
    const full = (route: string) => other.size >= sessionOwnerLimit && !other.has(route);
    return [
      { value: "", label: tr("This computer"), disabled: full("") },
      ...Array.from(peers(), ([value, peer]) => ({ value, label: peer.computer,
        disabled: full(value) || [...other].some(key => key !== value && peers().get(key)?.machine === peer.machine) })),
      ...selected().filter(key => !peers().has(key)).map(value =>
        ({ value, label: tr("%1 (unavailable)", value.split("/")[0]), disabled: true })),
    ];
  }));
  function update(i: number, patch: Partial<Slot>) {
    setSlots(i, { account: "", pin: undefined, ...patch });
    if (patch.route !== undefined) setFolders(previous => new Map([...previous].filter(([key]) => selected().includes(key))));
  }
  const duplicate = () => slots.some((s, i) => s.pin && slots.some((other, j) => i !== j && s.route === other.route &&
    other.pin?.session_id === s.pin?.session_id));
  const invalid = () => missing() || selected().some(key => !validRemoteFolder(folders().get(key))) ||
    accounts.some(choice => !!choice.unavailable()) || duplicate() || slots.some(slot => slot.reuse && !current(slot));
  function submit() {
    if (!mounted || props.disabled || invalid()) return;
    void providerRegistry.change("enable", props.item, slots.map(({ agent, route, account, reuse, pin }) => reuse ? ({
      agent, ...(route ? peers().get(route)! : { computer: "" }), selected: pin,
    }) : ({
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
        options={options[i()]()} value={slot.route} onChange={route => update(i(), { route })} />
      <Show keyed when={!slot.reuse && slot.route + "/" + slot.agent + "/" + loading()}>{_identity =>
        <Dropdown class="field set-select" aria-label={tr("Account for session %1", i() + 1)}
          disabled={props.disabled || !!slot.route && !peers().has(slot.route)}
          value={slot.account} options={accounts[i()].options()}
          onChange={account => update(i(), { account })} />
      }</Show>
      <button type="button" class="btn small provider-reuse" disabled={props.disabled}
        onClick={() => update(i(), { reuse: !slot.reuse })}>
        {slot.reuse ? tr("Start a new session") : tr("Use an existing session")}
      </button>
      <Show when={slot.reuse}>
        <SessionPicker slot={slot} index={i() + 1} disabled={props.disabled || missing()} pick={pin => update(i(), { pin })} />
      </Show>
    </div>}</For>
    <Show when={slots.some(slot => slot.reuse)}>
      <p>{tr("Choose a session with an active conversation that has never been resumed or forked.")}</p>
    </Show>
    <Show when={duplicate()}><p role="alert">{tr("Choose a different session for each slot.")}</p></Show>
    <Show when={loading()}><p role="status">{tr("Loading accounts…")}</p></Show>
    <Show when={readFailed()}><p role="alert">{tr("Accounts are unavailable.")}</p></Show>
    <Show when={missing()}>
      <p role="alert">{tr("A selected computer is offline or has changed. Reconnect it or choose another computer.")}</p>
    </Show>
    <Show when={slots.some(slot => !slot.route && !slot.reuse)}>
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
