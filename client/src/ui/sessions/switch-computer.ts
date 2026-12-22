import { createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { accountFiltersView } from "../../bridge";
import { tr } from "../../i18n";
import { notify, perform } from "../../store/actions";
import { catalog, computerConnected } from "../../store/catalog";
import { machineCards } from "../../store/machines";
import { now } from "../../store/ui";
import type { ActionRow } from "./actions-ui";
import { moveProfiles } from "./move-computer";
import { launchAccountText } from "./newsession-ui";
import { visibleName } from "./session-address";

/** The original computer uses the regular Switch account picker. Only load
 * cross-computer login identities after the person chooses a destination. */
export function createComputerSwitch(row: ActionRow, close: () => void) {
  const { computer: source } = row;
  const agent = row.cmd ?? "";
  const sourceAccount = catalog.rows[row.key]?.accountId || `native-${agent}`;
  const sourceMachine = machineCards[source]?.machine_id;
  const label = (host: string) => host || machineCards[""]?.host || tr("This computer");
  const [host, setHost] = createSignal(source);
  const moving = () => host() !== source;
  const restriction = () => {
    if (agent !== "claude" && agent !== "codex") return tr("Moving history is available for Claude and Codex.");
    const session = catalog.rows[row.key];
    if (!row.runId || session?.runId !== row.runId || (row.state === "running" && session.status !== "ready"))
      return tr("Wait for a ready or saved conversation before moving.");
    if (!sourceMachine || machineCards[source]?.machine_id !== sourceMachine || !computerConnected(source))
      return tr("Computer unavailable or changed. Reopen this dialog.");
    return "";
  };
  const computers = createMemo(() => {
    // Keep an unavailable selection visible, including a removed SSH alias.
    const peers = new Set(Object.keys(catalog.computers));
    peers.delete(source);
    if (moving()) peers.add(host());
    const targets = [...peers].sort().flatMap(peer => {
      const card = machineCards[peer];
      const excluded = card?.local_sessions === false || (sourceMachine && card?.machine_id === sourceMachine);
      if (excluded && peer !== host()) return [];
      const offline = !!excluded || !computerConnected(peer) || !card?.machine_id;
      return [{ value: peer, label: offline ? tr("%1 (unavailable)", label(peer)) : label(peer), disabled: offline || !!restriction() }];
    });
    return [{ value: source, label: label(source), disabled: false }, ...targets];
  });
  const [targetMachine, setTargetMachine] = createSignal<string>();
  const [folder, setFolder] = createSignal("");
  const [changes, setChanges] = createSignal(false);
  const [profiles, setProfiles] = createSignal<ReturnType<typeof moveProfiles>>([]);
  const [selection, select] = createSignal(-1);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const [refresh, reload] = createSignal(0);
  const available = () => moving() && computers().some(c => c.value === host() && !c.disabled)
    && !!targetMachine() && targetMachine() === machineCards[host()]?.machine_id;
  const chosen = () => profiles()[selection()];
  const blocked = () => !available() || !folder().trim() || loading() || !chosen() || chosen()?.disabled || !!error();

  createEffect(on(host, destination => {
    setFolder("");
    setChanges(false);
    setTargetMachine(machineCards[destination]?.machine_id);
  }));
  createEffect(on([host, refresh], ([destination]) => {
    setProfiles([]); select(-1); setError(""); setLoading(false);
    if (destination === source) return;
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
  const submit = (tag: string) => {
    const destination = host(), destinationMachine = targetMachine();
    if (blocked() || !destinationMachine || !sourceMachine) return;
    const profile = chosen().profile;
    close();
    notify("info", tr("Moving %1 to %2…", visibleName(row), label(destination)));
    void perform(row, { kind: "move_computer", source_machine: sourceMachine, destination,
      destination_machine: destinationMachine, agent, source_account: sourceAccount, account_id: profile.id,
      auth_revision: profile.auth_revision, tag, folder: folder().trim(), changes: changes() });
  };
  const warning = () => row.state === "running"
    ? tr("Zerus will pause %1 on %2 and keep the original in Saved.", visibleName(row), label(source))
    : tr("The original %1 will stay in Saved on %2.", visibleName(row), label(source));
  return {
    host, setHost, computers, moving, restriction, available, warning,
    rows, selection, select, loading, error, refresh: () => reload(n => n + 1),
    folder, setFolder, changes, setChanges, blocked, submit,
  };
}
