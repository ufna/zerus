import { For, Show, createEffect, createMemo, createSignal, onCleanup, untrack } from "solid-js";
import { createStore } from "solid-js/store";
import { accountProfileModels } from "../../../bridge";
import { providerRegistry, type InstalledProvider } from "../../../extensions/localProviders";
import { existingRow, peerId, providerAccounts, providerModelSource, providerServers, selection, sessionOwnerLimit,
  validModelId, validRemoteFolder, validServerModel, validTargetEffort, type Placement, type ProviderModels,
  type ProviderServer, type SelectedSession } from "../../../extensions/providerTargets";
import { tr } from "../../../i18n";
import { accountsPage, loadMarkCatalogs } from "../../../store/accounts";
import { catalog } from "../../../store/catalog";
import { machineCards } from "../../../store/machines";
import { Dropdown } from "../../lib/Dropdown";
import { TextInput } from "../../lib/TextField";
import { Switch } from "./ui";

const agents = [{ value: "codex", label: "Codex" }, { value: "claude", label: "Claude" },
  { value: "kimi", label: "Kimi" }] as const;
export function SessionPlacements(props: { rows: readonly Placement[] }) {
  return <ol class="provider-placements">
    <For each={props.rows}>{row => {
      const agent = agents.find(option => option.value === row.agent)!.label;
      return <li>{row.computer ? tr("%1 on %2", agent, row.computer) : tr("%1 on this computer", agent)}
        <Show when={row.name}>{name => <> — <bdi dir="ltr">{name()}</bdi></>}</Show></li>;
    }}</For>
  </ol>;
}

type Slot = {
  agent: Placement["agent"]; route: string; account: string; reuse?: boolean; pin?: SelectedSession;
  server?: { target: ProviderServer; model: string };
  model?: { id: string; identity: string };
  effort?: { value: string; identity: string };
  // Undefined shares the computer's folder. An empty string requests a native
  // local picker or awaits an explicit remote path for this slot.
  individualFolder?: string;
};
const computerOf = (slot: Slot) => slot.route.split("/")[0];
const current = (slot: Slot) => slot.pin && existingRow(computerOf(slot), slot.agent, slot.pin);
// Profile IDs cannot contain a colon. Include the root so changing a server
// while the dropdown is open cannot transfer the choice to a new endpoint.
const serverValue = ({ name, root }: ProviderServer) => "server:" + name + "/" + root;
const serverLabel = ({ name, root }: ProviderServer) => tr("Model server %1", name) + " (" + root + ")";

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

function RemoteFolder(props: { label: string; value: string; disabled: boolean; edit(value: string): void }) {
  let mounted = true;
  onCleanup(() => { mounted = false; });
  const invalid = () => !!props.value && !validRemoteFolder(props.value);
  return <label class="provider-folder">
    {props.label}
    <TextInput class="field" dir="ltr" autocomplete="off" spellcheck={false} disabled={props.disabled}
      aria-label={props.label} placeholder="/path/to/project" value={props.value} aria-invalid={invalid()}
      onInput={event => { if (mounted && !props.disabled) props.edit(event.currentTarget.value); }} />
    <Show when={invalid()}>
      <span role="alert">{tr("Use an absolute path such as /home/user/project with no trailing slash.")}</span>
    </Show>
  </label>;
}

// Each read owns one signal. A reply received after its last slot goes
// away cannot update a later read, even if it is for the same profile.
function readModels({ account, profile, expected, key }: NonNullable<ReturnType<typeof providerModelSource>>) {
  const [catalog, setCatalog] = createSignal<ProviderModels>();
  void accountProfileModels(account, profile, expected).then(reply => {
    const choices = new Map<string, string>(), efforts = new Map<string, string[]>();
    if (!reply.catalog_unavailable) for (const { id, label, effort_options } of reply.models.slice(0, 256)) {
      if (!validModelId(id)) continue;
      // An ambiguous model row cannot establish a unique set of levels.
      if (choices.has(id)) { efforts.delete(id); continue; }
      choices.set(id, label && label !== id ? label + " (" + id + ")" : id);
      if (reply.effort_supported === true && Array.isArray(effort_options))
        efforts.set(id, [...new Set(effort_options.slice(0, 32).filter(value => validTargetEffort(expected.provider, value)))]);
    }
    setCatalog({ key, choices, efforts });
  }).catch(() => setCatalog({ key, choices: new Map() }));
  return catalog;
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
  const selected = createMemo(() => [...new Set(slots.map(slot => slot.route).filter(Boolean))]);
  const shared = createMemo(() => [...new Set(slots.filter(slot => !slot.reuse && slot.individualFolder === undefined)
    .map(slot => slot.route).filter(Boolean))]);
  const localPicks = createMemo(() => {
    const local = slots.filter(slot => !slot.route && !slot.reuse);
    return local.filter(slot => slot.individualFolder !== undefined).length +
      Number(local.some(slot => slot.individualFolder === undefined));
  });
  createEffect(() => {
    const routes = shared();
    setFolders(previous => [...previous.keys()].every(key => routes.includes(key))
      ? previous : new Map([...previous].filter(([key]) => routes.includes(key))));
  });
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
  const direct = {
    codex: createMemo(() => providerServers("codex")),
    claude: createMemo(() => providerServers("claude")),
  };
  // Keep the available choices independent of normal selection changes.
  // A vanished account or server remains visible until replaced.
  const accounts = slots.map((slot, index) => {
    const profiles = createMemo(() => providerAccounts(slot.route.split("/")[0], slot.agent));
    const servers = () => slot.route || slot.reuse || slot.agent === "kimi" ? [] : direct[slot.agent]();
    const value = () => slot.server ? serverValue(slot.server.target) : slot.account;
    const unavailable = createMemo(() => slot.server ? !servers().some(server => serverValue(server) === value())
      : !!slot.account && !profiles().has(slot.account));
    const options = createMemo(() => [
      { value: "", label: tr("Automatic at launch") },
      ...Array.from(profiles(), ([value, label]) => ({ value, label })),
      ...servers().map(server => ({ value: serverValue(server), label: serverLabel(server) })),
      ...(unavailable() ? [{ value: value(), disabled: true,
        label: tr("%1 (unavailable)", slot.server ? serverLabel(slot.server.target) : slot.account) }] : []),
    ]);
    function choose(id: string) {
      if (!mounted || props.disabled || slot.reuse) return;
      const target = servers().find(server => serverValue(server) === id);
      if (target) update(index, { server: { target, model: "" } });
      else if (!id || profiles().has(id)) update(index, { account: id });
    }
    return { options, unavailable, value, choose, withServers: () => !!slot.server || !!servers().length };
  });
  const sources = slots.map(slot => createMemo(() => {
    if (slot.reuse || !slot.account) return;
    return providerModelSource({ agent: slot.agent, computer: computerOf(slot), account: slot.account,
      machine: peers().get(slot.route)?.machine });
  }, undefined, { equals: (a, b) => a?.key === b?.key }));
  // Share pending and finished reads only among active slots in this editor.
  const [catalogs, setCatalogs] = createSignal(new Map<string, ReturnType<typeof readModels>>());
  const refreshing = () => loading() || !!accountsPage().catalog_loading;
  createEffect(() => {
    const previous = untrack(catalogs);
    const active = new Map<string, ReturnType<typeof readModels>>();
    for (const source of sources) {
      const request = source();
      if (!request || active.has(request.key)) continue;
      const existing = previous.get(request.key);
      if (existing) active.set(request.key, existing);
      else if (!refreshing() && !readFailed()) active.set(request.key, readModels(request));
    }
    setCatalogs(active);
  });
  const models = slots.map((slot, index) => {
    const source = sources[index];
    const catalog = () => refreshing() || readFailed() ? undefined : catalogs().get(source()?.key ?? "")?.();
    const unavailable = () => !!slot.model &&
      (slot.model.identity !== source()?.identity || !catalog()?.choices.has(slot.model.id));
    const value = () => slot.model ? (unavailable() ? "!" : "") + slot.model.id : "";
    const options = createMemo(() => [
      { value: "", label: tr("Account defaults") },
      ...Array.from(catalog()?.choices ?? [], ([value, label]) => ({ value, label })),
      ...(unavailable() ? [{ value: value(), label: tr("%1 (unavailable)", slot.model!.id), disabled: true }] : []),
    ]);
    const pending = () => refreshing() || !readFailed() && !!source() && !catalog();
    const levels = () => slot.model && !unavailable() ? catalog()?.efforts?.get(slot.model.id) ?? [] : [];
    const staleEffort = () => !!slot.effort &&
      (slot.effort.identity !== source()?.identity || !levels().includes(slot.effort.value));
    const effort = () => slot.effort ? (staleEffort() ? "!" : "") + slot.effort.value : "";
    const effortOptions = createMemo(() => [
      { value: "", label: tr("Default effort") },
      ...levels().map(value => ({ value, label: value })),
      ...(staleEffort() ? [{ value: effort(), label: tr("%1 (unavailable)", slot.effort!.value), disabled: true }] : []),
    ]);
    // Changing a parent choice also clears its dependent fields. Never
    // accept a highlighted fallback just by tabbing away from a stale row.
    const stale = () => accounts[index].unavailable() || unavailable() || staleEffort();
    return { source, catalog, value, options, unavailable, loading: pending, levels, stale, staleEffort, effort, effortOptions };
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
    let individualFolder = slots[i].individualFolder;
    if (patch.reuse !== undefined) individualFolder = undefined;
    else if (individualFolder !== undefined && (patch.route !== undefined || patch.agent !== undefined)) individualFolder = "";
    setSlots(i, { account: "", server: undefined, model: undefined, effort: undefined, pin: undefined, individualFolder, ...patch });
  }
  const duplicate = () => slots.some((s, i) => s.pin && slots.some((other, j) => i !== j && s.route === other.route &&
    other.pin?.session_id === s.pin?.session_id));
  const invalid = () => missing() || shared().some(key => !validRemoteFolder(folders().get(key))) ||
    models.some(choice => choice.stale()) || slots.some(slot => slot.server && !validServerModel(slot.server.model)) ||
    duplicate() || slots.some(slot => slot.reuse ? !current(slot) :
      slot.route && slot.individualFolder !== undefined && !validRemoteFolder(slot.individualFolder));
  function submit() {
    if (!mounted || props.disabled || invalid()) return;
    void providerRegistry.change("enable", props.item, slots.map(({ agent, route, account, server, model, effort, reuse, pin, individualFolder }) => reuse ? ({
      agent, ...(route ? peers().get(route)! : { computer: "" }), selected: pin,
    }) : ({
      agent, ...(route ? { ...peers().get(route)!, folder: individualFolder ?? folders().get(route) } : { computer: "" }),
      ...(server && { server: server.target, model: server.model }),
      ...(account && { account }),
      ...(model && { model: model.id }),
      ...(effort && { effort: effort.value }),
      ...(individualFolder !== undefined && { separateFolder: true as const }),
    })), models.map(model => model.catalog()));
  }
  return <div class="provider-setup">
    <p>{tr("New sessions share one folder per computer by default.")} {accounts.some(choice => choice.withServers())
      ? tr("Select an account or a model server to choose a model.") : tr("Select an account to choose a model.")}</p>
    <For each={slots}>{(slot, i) => <div class="provider-slot">
      <span>{tr("Session %1", i() + 1)}</span>
      <Dropdown class="field set-select" aria-label={tr("Agent for session %1", i() + 1)} disabled={props.disabled}
        commitOnTab={!models[i()].stale()}
        options={agents} value={slot.agent} onChange={agent => {
          if (agent === "kimi") update(i(), { agent, reuse: true });
          else if (agent === "codex" || agent === "claude") update(i(), { agent });
        }} />
      <Dropdown class="field set-select" aria-label={tr("Computer for session %1", i() + 1)} disabled={props.disabled}
        commitOnTab={!models[i()].stale()}
        options={options[i()]()} value={slot.route} onChange={route => update(i(), { route })} />
      <Show keyed when={!slot.reuse && slot.route + "/" + slot.agent + "/" + loading()}>{_identity =>
        <Dropdown class="field set-select provider-account" aria-label={accounts[i()].withServers()
          ? tr("Account or model server for session %1", i() + 1) : tr("Account for session %1", i() + 1)}
          commitOnTab={!models[i()].stale()}
          disabled={props.disabled || !!slot.route && !peers().has(slot.route)}
          value={accounts[i()].value()} options={accounts[i()].options()} onChange={accounts[i()].choose} />
      }</Show>
      <Show keyed when={!slot.reuse && slot.server}>{server =>
        <label class="provider-folder">
          {tr("Exact model ID")}
          <TextInput class="field mono" dir="ltr" autocomplete="off" spellcheck={false} required
            aria-label={tr("Model for session %1", i() + 1)} placeholder="owner/model:tag"
            disabled={props.disabled || accounts[i()].unavailable()} value={server.model}
            aria-invalid={!!server.model && !validServerModel(server.model)}
            onInput={event => {
              if (mounted && !props.disabled && slot.server === server && !accounts[i()].unavailable())
                setSlots(i(), "server", "model", event.currentTarget.value);
            }} />
          <Show when={accounts[i()].unavailable()}>
            <span role="alert">{tr("This server changed or is unavailable. Choose a server or account again.")}</span>
          </Show>
          <Show when={server.model && !validServerModel(server.model)}>
            <span role="alert">{tr("Use a model ID like owner/model:tag, up to 120 characters.")}</span>
          </Show>
        </label>
      }</Show>
      <Show when={!slot.reuse && slot.account}>
        <div class="provider-folder provider-model">
          <div class="provider-setting">
            <span>{tr("Model")}</span>
            <Dropdown class="field set-select" aria-label={tr("Model for session %1", i() + 1)}
              commitOnTab={!models[i()].stale()}
              disabled={props.disabled || models[i()].loading() || !slot.model && !models[i()].catalog()?.choices.size}
              value={models[i()].value()} options={models[i()].options()} onChange={id => {
                const model = models[i()], identity = model.source()?.identity;
                if (!mounted || props.disabled || slot.reuse) return;
                if (!id) setSlots(i(), { model: undefined, effort: undefined });
                else if (identity && model.catalog()?.choices.has(id)) setSlots(i(), "model", { id, identity });
              }} />
            <Show when={models[i()].loading()}><span role="status">{tr("Reading the account's models…")}</span></Show>
            <Show when={!models[i()].loading() && models[i()].unavailable()}>
              <span role="alert">{tr("Choose a model this account offers, or Account defaults.")}</span>
            </Show>
            <Show when={!models[i()].loading() && !slot.model && !models[i()].catalog()?.choices.size}>
              <span role="status">{tr("Models are unavailable for this account.")}</span>
            </Show>
          </div>
          <Show when={slot.model && (!!slot.effort || models[i()].levels().length > 0)}>
            <div class="provider-setting">
              <span>{tr("Effort")}</span>
              <Dropdown class="field set-select" aria-label={tr("Effort for session %1", i() + 1)}
                commitOnTab={!models[i()].stale()}
                disabled={props.disabled || models[i()].loading() || models[i()].unavailable()}
                value={models[i()].effort()} options={models[i()].effortOptions()} onChange={value => {
                  const model = models[i()];
                  if (!mounted || props.disabled || slot.reuse || !slot.model || model.loading() || model.unavailable()) return;
                  if (!value) setSlots(i(), "effort", undefined);
                  else if (model.levels().includes(value)) setSlots(i(), "effort", { value, identity: slot.model.identity });
                }} />
              <Show when={!models[i()].loading() && !models[i()].unavailable() && models[i()].staleEffort()}>
                <span role="alert">{tr("Effort is unavailable for the selected model.")}</span>
              </Show>
            </div>
          </Show>
        </div>
      </Show>
      <Show when={!slot.reuse}>
        <label class="provider-separate">
          <Switch label={tr("Separate folder for session %1", i() + 1)} checked={slot.individualFolder !== undefined}
            disabled={props.disabled} onChange={on => setSlots(i(), "individualFolder", on ? "" : undefined)} />
          {tr("Separate folder")}
        </label>
      </Show>
      <Show when={slot.agent !== "kimi"}>
        <button type="button" class="btn small provider-reuse" disabled={props.disabled}
          onClick={() => update(i(), { reuse: !slot.reuse })}>
          {slot.reuse ? tr("Start a new session") : tr("Use an existing session")}
        </button>
      </Show>
      <Show when={slot.reuse}>
        <SessionPicker slot={slot} index={i() + 1} disabled={props.disabled || missing()} pick={pin => update(i(), { pin })} />
      </Show>
      <Show keyed when={!slot.reuse && slot.individualFolder !== undefined && peers().has(slot.route) &&
          slot.route + "/" + slot.agent}>{_identity =>
        <RemoteFolder label={tr("Folder for session %1 on %2", i() + 1, computerOf(slot))}
          value={slot.individualFolder ?? ""} disabled={props.disabled}
          edit={value => setSlots(i(), "individualFolder", value)} />
      }</Show>
    </div>}</For>
    <Show when={slots.some(slot => slot.reuse)}>
      <p>{tr("Choose a session with an active conversation that has never been resumed or forked.")}</p>
    </Show>
    <Show when={slots.some(slot => slot.server)}>
      <p>{tr("Zerus does not check or start the model. The server can receive prompts and project data.")}</p>
    </Show>
    <Show when={duplicate()}><p role="alert">{tr("Choose a different session for each slot.")}</p></Show>
    <Show when={loading()}><p role="status">{tr("Loading accounts…")}</p></Show>
    <Show when={readFailed()}><p role="alert">{tr("Accounts are unavailable.")}</p></Show>
    <Show when={missing()}>
      <p role="alert">{tr("A selected computer is offline or has changed. Reconnect it or choose another computer.")}</p>
    </Show>
    <Show when={localPicks()}>
      <p>{localPicks() === 1 ? tr("You’ll choose the local folder in the next step.") :
        tr("You’ll choose the local folders in the next step.")}</p>
    </Show>
    <Show when={slots.some(slot => !!slot.route)}>
      <p>{tr("Remote computers need a working SSH connection with a confirmed host key.")}</p>
    </Show>
    <Show when={slots.some(slot => slot.route && !slot.reuse)}>
      <p>{tr("Enter the full path of an existing folder on each remote computer.")}</p>
      <For each={shared()}>{key => <Show when={peers().has(key)}>
        <RemoteFolder label={tr("Folder on %1", peers().get(key)!.computer)} value={folders().get(key) ?? ""}
          disabled={props.disabled} edit={value => setFolders(old => new Map(old).set(key, value))} />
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
