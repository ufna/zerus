import { Show, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { accountFiltersView, createDirectory, listDirectories, pickLocalFolder } from "../../bridge";
import { tr } from "../../i18n";
import { notify, perform } from "../../store/actions";
import { catalog, computerConnected } from "../../store/catalog";
import { machineCards } from "../../store/machines";
import { now } from "../../store/ui";
import { FolderBrowserDialog } from "../components/FolderBrowser";
import { Dropdown } from "../lib/Dropdown";
import { Icon } from "../lib/icons";
import { TextInput } from "../lib/TextField";
import { AccountPicker } from "./AccountPicker";
import { tagProblem, type ActionRow } from "./actions-ui";
import { moveProfiles } from "./move-computer";
import { launchAccountText } from "./newsession-ui";
import { visibleName } from "./session-address";
import { defaultTag } from "./switch-ui";

export default function MoveComputerDialog(props: { row: ActionRow; close(): void }) {
  const { computer: source } = props.row;
  const name = visibleName(props.row);
  const agent = props.row.cmd ?? "";
  const sourceAccount = catalog.rows[props.row.key]?.accountId || `native-${agent}`;
  const sourceMachine = machineCards[source]?.machine_id;
  const label = (host: string) => host || machineCards[""]?.host || tr("This computer");
  const computers = createMemo(() => Object.keys(catalog.computers)
    .filter(host => host !== source && machineCards[host]?.local_sessions !== false
      && (!sourceMachine || machineCards[host]?.machine_id !== sourceMachine))
    .sort().map(host => {
      const disabled = !computerConnected(host) || !machineCards[host]?.machine_id;
      return { value: host, label: disabled ? tr("%1 (unavailable)", label(host)) : label(host), disabled };
    }));
  const [host, setHost] = createSignal<string>();
  const [targetMachine, setTargetMachine] = createSignal<string>();
  const [tag, setTag] = createSignal(defaultTag(name));
  const [folder, setFolder] = createSignal("");
  const [changes, setChanges] = createSignal(false);
  const [browsing, setBrowsing] = createSignal<string>();
  const [profiles, setProfiles] = createSignal<ReturnType<typeof moveProfiles>>([]);
  const [selection, select] = createSignal(-1);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const [refresh, reload] = createSignal(0);
  const available = () => sourceMachine && machineCards[source]?.machine_id === sourceMachine
    && computerConnected(source) && computers().some(c => c.value === host() && !c.disabled)
    && targetMachine() && targetMachine() === machineCards[host()!]?.machine_id;
  const chosen = () => profiles()[selection()];
  const blocked = () => !available() || !folder().trim() || !!tagProblem(tag()) || loading()
    || !chosen() || chosen()?.disabled || !!error();

  createEffect(() => {
    if (host() === undefined) setHost(computers().find(c => !c.disabled)?.value);
  });
  createEffect(on(host, () => { setFolder(""); setBrowsing(undefined); }));
  createEffect(on([host, refresh], ([destination]) => {
    setProfiles([]); select(-1); setError("");
    if (destination === undefined) return;
    setTargetMachine(machineCards[destination]?.machine_id);
    setLoading(true);
    let stale = false;
    onCleanup(() => { stale = true; });
    const load = async () => {
      const hosts = [source, destination];
      let view = await accountFiltersView(true, hosts);
      for (let n = 0; n < 64 && view.catalog_loading && !stale; n++) {
        await new Promise(resolve => setTimeout(resolve, 250));
        if (stale) return;
        view = await accountFiltersView(false, hosts);
      }
      if (stale) return;
      const options = moveProfiles(view.accounts, source, sourceAccount, agent, destination);
      setProfiles(options);
      select(options.findIndex(o => o.same && !o.disabled));
      if (!options.some(o => !o.disabled)) setError(tr("No available account on %1. Sign in there and refresh.", label(destination)));
    };
    void load().catch(e => { if (!stale) setError(String(e)); }).finally(() => { if (!stale) setLoading(false); });
  }));
  const minute = createMemo(() => Math.floor(now() / 60) * 60);
  const rows = createMemo(() => profiles().map(({ profile, disabled, same, distinct }) => ({
    key: profile.key, provider: agent, shell: false, usage: profile.usage, disabled,
    mark: disabled ? (profile.state === "signed-out" ? tr("Signed out") : tr("Unavailable")) : same ? tr("Same account") : "",
    ...launchAccountText(profile, profile.usage, { now: minute(), visibleName: distinct ? profile.label : undefined }),
  })));
  const browse = () => {
    if (host() === "") {
      void pickLocalFolder(folder()).then(path => { if (host() === "" && path) setFolder(path); })
        .catch(e => notify("error", String(e)));
    } else setBrowsing(host());
  };
  let form!: HTMLFormElement;
  const submit = (event: Event) => {
    event.preventDefault();
    const destination = host(), destinationMachine = targetMachine();
    if (blocked() || destination === undefined || !destinationMachine || !sourceMachine) return;
    const profile = chosen().profile;
    props.close();
    notify("info", tr("Moving %1 to %2…", name, label(destination)));
    void perform(props.row, { kind: "move_computer", source_machine: sourceMachine, destination,
      destination_machine: destinationMachine, agent, source_account: sourceAccount, account_id: profile.id,
      auth_revision: profile.auth_revision, tag: tag(), folder: folder().trim(), changes: changes() });
  };
  return <>
    <form class="ns-form move-session" ref={form} onSubmit={submit}>
      <div class="dlg-head"><Icon name="monitor" size={18} class="accent" />
        <h2 id="action-dlg-title">{tr("Move to another computer")}</h2><span class="grow" />
        <button type="button" class="icon-btn" title={tr("Close")} aria-label={tr("Close")} onClick={props.close}><Icon name="x" size={15} /></button>
      </div>
      <div class="dlg-body">
        <p class="muted">{props.row.state === "running"
          ? tr("Zerus will pause %1 on %2 and keep the original in Saved.", name, label(source))
          : tr("The original %1 will stay in Saved on %2.", name, label(source))}</p>
        <Show when={host() !== undefined} fallback={<p class="hint">{tr("Connect another computer that can run sessions to move this conversation.")}</p>}>
          <div class="form-row"><label for="move-host">{tr("Computer")}</label>
            <Dropdown id="move-host" class="field" data-initial options={computers()} value={host()} onChange={setHost} /></div>
          <div class="form-row"><label for="move-tag">{tr("New session name")}</label>
            <TextInput id="move-tag" class="field" value={tag()} onInput={e => setTag(e.currentTarget.value)} /></div>
          <Show when={tagProblem(tag())}><div class="hint dlg-error">{tagProblem(tag())}</div></Show>
          <div class="form-row switch-account-row">
            <div class="move-line"><label>{tr("Account on %1", label(host()!))}</label><span class="grow" />
              <button type="button" class="btn small" disabled={loading()} onClick={() => reload(n => n + 1)}>{tr("Refresh")}</button></div>
            <Show when={profiles().length}>
              <AccountPicker id="move-account" rows={rows()} selected={selection()} enabled={!loading() && !!available()}
                onChoose={select} onSubmit={() => form.requestSubmit()} />
              <Show when={!chosen() && !error()}><div class="hint">{tr("Choose an account to continue. Login credentials stay on their computers.")}</div></Show>
            </Show>
            <Show when={loading()}><div class="hint" role="status">{tr("Loading accounts…")}</div></Show>
            <Show when={error() || !available()}><div class="hint dlg-error" role="alert">{error() || tr("Computer unavailable or changed. Reopen this dialog.")}</div></Show>
          </div>
          <div class="form-row"><label for="move-mode">{tr("Working folder")}</label>
            <Dropdown id="move-mode" class="field" value={changes() ? "git" : "folder"} onChange={v => setChanges(v === "git")}
              options={[{ value: "folder", label: tr("Use an existing folder") }, { value: "git", label: tr("Include Git changes") }]} /></div>
          <div class="form-row"><label for="move-path">{changes() ? tr("Repository root") : tr("Destination folder")}</label>
            <div class="move-line"><TextInput id="move-path" class="field" value={folder()} onInput={e => setFolder(e.currentTarget.value)} />
              <button type="button" class="btn" disabled={!available()} onClick={browse}>{tr("Browse…")}</button></div></div>
          <p class="hint">{changes()
            ? tr("Choose a repository with the source commit. A new detached worktree beside it receives staged and unstaged changes and new files, excluding ignored files.")
            : tr("Only the conversation history moves. Files in both folders stay as they are.")}</p>
        </Show>
      </div>
      <div class="dlg-foot"><span class="spacer" /><button type="button" class="btn" onClick={props.close}>{tr("Cancel")}</button>
        <button type="submit" class="btn primary" disabled={blocked()}>{props.row.state === "running" ? tr("Pause and move") : tr("Move session")}</button>
      </div>
    </form>
    <Show when={browsing()} keyed>{target => <FolderBrowserDialog computer={label(target)} start={folder()}
      calls={{ list: (path, hidden) => listDirectories(target, path, hidden), create: path => createDirectory(target, path) }}
      onChoose={setFolder} onClose={() => setBrowsing(undefined)} />}</Show>
  </>;
}
