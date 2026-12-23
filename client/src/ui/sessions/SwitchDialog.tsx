import { machineCards } from "../../store/machines";
import { Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { Dropdown } from "../lib/Dropdown";
import { FolderBrowserDialog } from "../components/FolderBrowser";
import { createComputerSwitch } from "./switch-computer";
import { visibleName } from "./session-address";
import { Icon } from "../lib/icons";
import { TextInput } from "../lib/TextField";
import { AccountPicker } from "./AccountPicker";
import { launchAccountText } from "./newsession-ui";
import type { ActionRow } from "./actions-ui";
import { tagProblem } from "./actions-ui";
import { notify, perform } from "../../store/actions";
import { createDirectory, listDirectories, pickLocalFolder, launchAccountRows, launchAccounts, launchAccountsClose, onLaunchAccountsChanged } from "../../bridge";
import type { Account, LaunchAccounts } from "../../types";
import { groupOf } from "../../store/organization";
import { catalog } from "../../store/catalog";
import { now } from "../../store/ui";
import { SWITCH_AGENTS, agentLabel, defaultTag, initialAccount, switchAccounts, switchMoves } from "./switch-ui";
import { tr } from "../../i18n";

/** Both paths share the name and picker. Keep the source account choice and
 * its live sign-in updates when a person looks at another computer. */
export default function SwitchDialog(props: { row: ActionRow; close(): void }) {
  const move = createComputerSwitch(props.row, props.close);
  const name = visibleName(props.row);
  const current = props.row.cmd ?? "";
  const currentAccount = catalog.rows[props.row.key]?.accountId ?? "";
  const [tag, setTag] = createSignal(defaultTag(name));
  const [selection, select] = createSignal({ provider: SWITCH_AGENTS.find((a) => a === current) ?? SWITCH_AGENTS[0], id: "" });
  // New session's account rows of the session's computer: its catalog, then
  // the limits that tell which accounts are signed out, followed while open.
  const [groups, setGroups] = createSignal<Account[]>();
  const [error, setError] = createSignal("");
  let priorities: LaunchAccounts["account_choices"];
  let closed = false;
  let generation = 0;
  const failureText = (failure: unknown) => String(failure) || tr("Accounts are unavailable.");
  const arrived = (answer: LaunchAccounts) => {
    priorities = answer.account_choices;
    if (answer.error) { setGroups(answer.loaded ? answer.groups : []); setError(answer.error); }
    else if (answer.loaded) { setGroups(answer.groups); setError(""); }
  };
  const loadAccounts = () => {
    const currentGeneration = ++generation;
    setGroups(undefined);
    setError("");
    void launchAccounts(props.row.computer, false, null).then(
      (answer) => { if (!closed && generation === currentGeneration) arrived(answer); },
      (failure) => { if (!closed && generation === currentGeneration) { setGroups([]); setError(failureText(failure)); } },
    );
  };
  onMount(() => {
    const computer = props.row.computer;
    const stop = onLaunchAccountsChanged((changed) => {
      if (changed === computer) {
        const currentGeneration = ++generation;
        void launchAccountRows(computer).then(
          (answer) => { if (!closed && generation === currentGeneration) arrived(answer); },
          (failure) => { if (!closed && generation === currentGeneration) setError(failureText(failure)); },
        );
      }
    });
    loadAccounts();
    onCleanup(() => { closed = true; stop(); void launchAccountsClose().catch(() => {}); });
  });
  const accounts = createMemo(() => {
    const groupsNow = groups();
    if (!groupsNow || (!groupsNow.length && error())) return [];
    return SWITCH_AGENTS.flatMap((provider) => {
      const options = switchAccounts(groupsNow, provider, { agent: current, account: currentAccount });
      if (!options.length) {
        // Keep the provider's default launch choice if the catalog has no
        // profiles for it. For the source agent there is no proven alternative.
        options.push({ id: "", label: tr("Default account"), signedOut: false, isDefault: true, current: provider === current });
      }
      return options.map((account) => ({ ...account, provider }));
    });
  });
  const selected = () => accounts().findIndex((a) => a.provider === selection().provider && a.id === selection().id);
  const chosen = () => accounts()[selected()];
  const agent = () => selection().provider;
  const [archive, setArchive] = createSignal(true);
  const background = () => (catalog.rows[props.row.key]?.backgroundJobs ?? 0) > 0;
  // If work ends while this dialog is open, never silently opt back into archiving.
  createEffect(() => { if (background()) setArchive(false); });
  const canArchive = () => !background() && current === "codex" && agent() === current && machineCards[props.row.computer]?.platform === "linux";
  createEffect(on(accounts, (list) => {
    if (!chosen() || chosen()?.signedOut) {
      const provider = agent();
      const options = list.filter((a) => a.provider === provider);
      const project = priorities?.projects[groupOf(props.row.key)];
      const order = project && Object.hasOwn(project, provider) ? project[provider] : priorities?.global[provider];
      const id = order ? order.find((id) => options.some(a => a.id === id && !a.current && !a.signedOut))
        ?? options.find(a => a.current)?.id ?? "" : initialAccount(options);
      select({ provider, id });
    }
  }));
  const minute = createMemo(() => Math.floor(now() / 60) * 60);
  const accountRows = createMemo(() => accounts().map((account) => ({
    key: `${account.provider}\n${account.id}`,
    provider: account.provider,
    shell: false,
    usage: account.usage,
    disabled: account.signedOut,
    mark: [
      account.current ? tr("Current account") : "",
      account.signedOut ? tr("Signed out") : "",
    ].filter(Boolean).join("\n"),
    ...launchAccountText(account, account.usage, {
      now: minute(), visibleName: !account.id || account.useLabel ? account.label : undefined,
    }),
  })));
  const loading = () => move.moving() ? move.loading() : groups() === undefined;
  const refusal = () => chosen()?.current ? tr("This session already uses this account.")
    : chosen()?.signedOut ? tr("%1 has no signed-in account on this computer.", agentLabel(agent())) : "";
  const accountError = () => move.moving()
    ? move.restriction() || (!move.available() ? tr("Computer unavailable or changed. Reopen this dialog.") : move.error())
    : error() || refusal();
  const choose = (index: number) => {
    if (move.moving()) return move.select(index);
    const { provider, id } = accounts()[index];
    select({ provider, id });
  };
  const problem = () => tagProblem(tag());
  const blocked = () => !!problem() || (move.moving() ? move.blocked() : loading() || !chosen() || !!accountError());
  let form!: HTMLFormElement;
  const submit = (event: Event) => {
    event.preventDefault();
    if (blocked()) return;
    if (move.moving()) return move.submit(tag());
    const { provider, id } = selection();
    props.close();
    notify("info", tr("Starting %1 for %2…", agentLabel(provider), name));
    void perform(props.row, { kind: "switch", agent: provider, account_id: id || null, tag: tag(), archive: canArchive() && archive() });
  };
  const [browsing, setBrowsing] = createSignal<string>();
  const browse = () => {
    if (move.host() === "") {
      void pickLocalFolder(move.folder()).then(path => { if (move.host() === "" && path) move.setFolder(path); })
        .catch(e => notify("error", String(e)));
    } else setBrowsing(move.host());
  };
  return <>
    <form class="ns-form switch-session" classList={{ moving: move.moving() }} ref={form} onSubmit={submit}>
      <div class="dlg-head"><Icon name="user-round-cog" size={18} class="accent" />
        <h2 id="action-dlg-title">{tr("Switch agent, account or computer")}</h2><span class="grow" />
        <button type="button" class="icon-btn" title={tr("Close")} aria-label={tr("Close")} onClick={props.close}><Icon name="x" size={15} /></button></div>
      <div class="dlg-body">
        <div class="form-row"><label for="switch-computer">{tr("Computer")}</label>
          <Dropdown id="switch-computer" options={move.computers()} value={move.host()} onChange={move.setHost}
            disabled={move.computers().length === 1} /></div>
        <Show when={!move.moving() && move.computers().length > 1 && move.restriction()}>
          <div class="hint">{move.restriction()}</div>
        </Show>
        <div class="form-row switch-account-row">
          <div class="move-line"><span id="switch-account-label">
            {move.moving() ? tr("%1 account", agentLabel(current)) : tr("Agent & Account")}
          </span><span class="grow" />
            <Show when={move.moving()}>
              <button type="button" class="btn small" disabled={loading() || !move.available()} onClick={move.refresh}>{tr("Refresh")}</button>
            </Show>
          </div>
          <Show when={!move.moving() || move.rows().length}>
            <AccountPicker id="switch-account" labelledBy="switch-account-label" rows={move.moving() ? move.rows() : accountRows()}
              selected={move.moving() ? move.selection() : selected()} enabled={!loading() && (move.moving() ? move.available() : !error())}
              onChoose={choose} onSubmit={() => form.requestSubmit()} />
          </Show>
          <Show when={loading()}><div class="hint" role="status">{tr("Loading accounts…")}</div></Show>
          <Show when={move.moving() && !loading() && move.selection() < 0 && !accountError()}>
            <div class="hint">{tr("Choose an account to continue. Login credentials stay on their computers.")}</div>
          </Show>
          <Show when={accountError()}><div class="hint dlg-error" role="alert">{accountError()}</div></Show>
          <Show when={!move.moving() && error()}><button type="button" class="btn" onClick={loadAccounts}>{tr("Retry")}</button></Show>
        </div>
        <div class="form-row"><label for="switch-tag">{tr("Session name")}</label>
          <TextInput id="switch-tag" class="field" data-initial autofocus value={tag()} onInput={(event) => setTag(event.currentTarget.value)} /></div>
        <Show when={problem()}><div class="hint dlg-error">{problem()}</div></Show>
        <Show when={move.moving()} fallback={<>
          <Show when={agent() !== current}>
            <div class="agent-change-note" role="note">
              <strong class="priority-warn"><Icon name="triangle-alert" size={16} />{tr("Agent change from %1 to %2", agentLabel(current), agentLabel(agent()))}</strong>
              <p>{tr("A different agent starts a new conversation in this folder and receives a link to read the original. The original stays open.")}</p>
            </div>
          </Show>
          <Show when={agent() === current}>
          <p class="muted">{switchMoves(agent(), current) ? tr("This conversation continues in a new session with the other account, with all its history.")
            : tr("A new session continues this work in the same folder. Its agent first studies what this session's agent did.")}</p>
          <Show when={canArchive()} fallback={<span class="muted">{background() && switchMoves(agent(), current)
            ? tr("The original session stays open with its running background commands.")
            : tr("The original stays open.")}</span>}>
          <label class="check-row"><input type="checkbox" checked={archive()} onChange={(event) => setArchive(event.currentTarget.checked)} /> {tr("Archive original session")}</label>
          </Show></Show>
        </>}>
          <div class="form-row"><label for="move-mode">{tr("Working folder")}</label>
            <Dropdown id="move-mode" class="field" value={move.changes() ? "git" : "folder"} onChange={v => move.setChanges(v === "git")}
              options={[{ value: "folder", label: tr("Use an existing folder") }, { value: "git", label: tr("Include Git changes") }]} /></div>
          <div class="form-row"><label for="move-path">{move.changes() ? tr("Repository root") : tr("Destination folder")}</label>
            <div class="move-line"><TextInput id="move-path" class="field" value={move.folder()} onInput={e => move.setFolder(e.currentTarget.value)} />
              <button type="button" class="btn" disabled={!move.available()} onClick={browse}>{tr("Browse…")}</button></div></div>
          <p class="hint">{move.changes()
            ? tr("Choose a repository with the source commit. A new detached worktree beside it receives staged and unstaged changes and new files, excluding ignored files.")
            : tr("Only the conversation history moves. Files in both folders stay as they are.")}</p>
          <p class="muted">{move.warning()}</p>
        </Show>
      </div>
      <div class="dlg-foot"><span class="spacer" /><button type="button" class="btn" onClick={props.close}>{tr("Cancel")}</button>
        <button type="submit" class="btn primary" disabled={blocked()}>
          {move.moving() ? props.row.state === "running" ? tr("Pause and move") : tr("Move session") : tr("Switch")}
        </button>
      </div>
    </form>
    <Show when={browsing()} keyed>{target => <FolderBrowserDialog computer={target} start={move.folder()}
      calls={{ list: (path, hidden) => listDirectories(target, path, hidden), create: path => createDirectory(target, path) }}
      onChoose={move.setFolder} onClose={() => setBrowsing(undefined)} />}</Show>
  </>;
}
