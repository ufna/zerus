import { TextInput } from "../../lib/TextField";
import { For, Show, createEffect, createSignal, on as observe, onCleanup, onMount } from "solid-js";
import { createStore, reconcile, unwrap } from "solid-js/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "../../../bridge";
import { Icon } from "../../lib/icons";
import { openPriority, priorityTarget, setPage, type PriorityTarget } from "../../../store/ui";
import { Check, Group, Lines, SectionHead, Select } from "./ui";
import { saveOutcome } from "./recovery-wait";
import { tr, trNoop } from "../../../i18n";
import { desktopService } from "../../../store/desktopService";
import { maintenanceIntent, type RecoveryForm } from "../../../store/maintenance";
import { priorityOrigin } from "./priority";
import { AccountOrder } from "./AccountPriority";
import { MaintenanceStatus, observeMaintenanceReceipt } from "./MaintenanceStatus";

// Settings > Automatic recovery (tray/src/RecoverySettings.h) as the
// approved mockup lays it out (design/webui/src/screens/settings/Recovery.tsx).
// The policy lives in hgs and is shared by every connected machine; the
// core's recovery_settings keeps it in step in the background, and Save is
// checked against the policy this page loaded its form from.

/** `known`: this computer's machine card has arrived; until then the
 *  service reads nothing and the page offers nothing. */
interface RecoveryView { needs_setup?: boolean; order?: unknown; status: string; error: string; busy: boolean; can_save: boolean; known: boolean; has_machines: boolean; has_policy: boolean; saves: number }
type Form = RecoveryForm;

const RULES = [
  { id: "service", label: trNoop("Overload / server unavailable") },
  { id: "rate_limit", label: trNoop("Temporary rate limit") },
  { id: "session_limit", label: trNoop("Session usage limit") },
  { id: "network", label: trNoop("Connection / timeout") },
];
const HELP = trNoop("Each positive number is a delay before the next attempt. End with −1 to stop, or 0 to repeat the previous delay forever.\nExample: 300, 0 retries every 5 minutes until stopped.\n\nNew messages and Stop cancel recovery. Sign-in, balance, other quota and context errors require your action.");

/** Opening the section reads every machine again (Qt's openRecovery). */
export function refreshRecovery() {
  if (inTauri()) void invoke("recovery_reload").catch(() => {});
}

// Both sections edit the same revision. Keep a single unsaved draft across
// navigation, including its original base for conflict detection on Save.
let draft: { form: Form; base: Record<string, unknown>; request?: string } | undefined;

export function PrioritySection() {
  const target = priorityTarget() ?? { from: "accounts" };
  return <RecoveryEditor priority={target} />;
}
export function RecoverySection() { return <RecoveryEditor />; }
function RecoveryEditor(props: { priority?: PriorityTarget }) {
  const [view, setView] = createSignal<RecoveryView | undefined>();
  const [form, setForm] = createStore<Form>({ enabled: false, rules: {}, session_limit_mode: "reset", delays: {} });
  const [loaded, setLoaded] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [connecting, setConnecting] = createSignal(false);
  const needsSetup = () => desktopService.enabled() && view()?.needs_setup === true;
  async function connect() {
    if (!needsSetup() || connecting() || servicePending()) return;
    setConnecting(true);
    // Only the explicit click applies native update preferences. No priority
    // edit or retry rule accompanies this one-time connection.
    try { await maintenanceIntent.submit(); }
    catch { setConnecting(false); }
  }
  const [message, setMessage] = createSignal("");
  const [serviceSaveId, setServiceSaveId] = createSignal<string>();
  const servicePending = () => desktopService.enabled() && (maintenanceIntent.busy() || maintenanceIntent.blocked());
  // The form holds edits the policy has not taken yet; the policy it was
  // loaded from (Qt's base), which Save is checked against; and the answered
  // saves when ours was sent, so its answer is told from a read's.
  const [dirty, setDirty] = createSignal(!!draft);
  const [discard, setDiscard] = createSignal(false);
  const [review, setReview] = createSignal<Form>();
  const shown = () => review() ?? form;
  const [base, setBase] = createSignal<Record<string, unknown>>();
  const [awaitingOrder, waitForOrder] = createSignal(false);
  const conflict = () => dirty() && !!view()?.order && !!base()?.order && !servicePending() && !saving()
    && JSON.stringify(view()!.order) !== JSON.stringify(base()!.order);
  if (draft) {
    setForm(reconcile(draft.form));
    setBase(draft.base);
    setServiceSaveId(draft.request);
    setLoaded(true);
    draft = undefined;
  }
  onCleanup(() => {
    if ((dirty() || awaitingOrder()) && base()) draft = { form: structuredClone(unwrap(form)), base: base()!, request: serviceSaveId() };
  });
  let savesBefore = 0;

  // The service receipt and policy arrive independently. Defer the read
  // while a receipt is unresolved, including on the very first visit.
  const [formRequest, setFormRequest] = createSignal(0);
  const requestForm = () => setFormRequest((n) => n + 1);
  createEffect(observe([formRequest, servicePending], ([read, pending]) => {
    if (!read || pending || dirty() || saving()) return;
    let cancelled = false;
    onCleanup(() => { cancelled = true; });
    void invoke<{ form: Form | null; base: Record<string, unknown> | null }>("recovery_load").then((answer) => {
      if (cancelled || dirty() || saving() || servicePending() || !answer.form || !answer.base) return;
      // A receipt can beat the next service projection. Never roll the form
      // back to the revision just saved or edit against that old base.
      if (awaitingOrder() && base()?.order && JSON.stringify(answer.base.order) === JSON.stringify(base()?.order)) return;
      waitForOrder(false);
      setServiceSaveId(undefined);
      setForm(reconcile(answer.form));
      setBase(answer.base);
      setLoaded(true);
    }, () => {});
  }));
  // RecoverySettings' changed(): the status, a save's outcome, and the
  // newest policy while nothing is being edited.
  const apply = (next: RecoveryView) => {
    const changed = !next.order || JSON.stringify(next.order) !== JSON.stringify(view()?.order);
    if (changed) setReview(undefined);
    if (!next.needs_setup) setConnecting(false);
    setView(next);
    const outcome = saving() ? saveOutcome(savesBefore, next) : { done: false as const };
    if (outcome.done) {
      setSaving(false);
      if (outcome.saved) setDirty(false);
      setMessage(outcome.message);
    }
    if (!next.needs_setup && !dirty() && !saving() && (changed || outcome.done || !loaded())) requestForm();
  };
  const edit = (change: () => void) => { maintenanceIntent.clearError(); setDirty(true); setDiscard(false); setMessage(""); change(); };
  const save = async () => {
    if (!base() || !dirty() || conflict() || servicePending() || saving()) return;
    setDiscard(false);
    if (desktopService.enabled()) {
      setMessage("");
      const previous = maintenanceIntent.pending()?.id;
      const sent = maintenanceIntent.submit({ policy: unwrap(form), base: base()! });
      const current = maintenanceIntent.pending()?.id;
      if (current && current !== previous) setServiceSaveId(current);
      await sent.catch(() => { if (!maintenanceIntent.blocked()) setServiceSaveId(undefined); });
      return;
    }
    savesBefore = view()?.saves ?? 0;
    setSaving(true);
    const answer = await invoke<{ view: RecoveryView; message: string | null; sent: boolean }>("recovery_save", { form: unwrap(form), base: base()! })
      .catch((error) => { setMessage(String(error)); return undefined; });
    if (!answer?.sent || answer.message) setSaving(false);
    if (!answer) return;
    if (answer.message) { setMessage(answer.message); return; }
    if (!answer.sent) { setView(answer.view); setMessage(answer.view.error); return; }
    // The answer may already have arrived as an event: read it again.
    apply(await invoke<RecoveryView>("recovery_view"));
  };
  createEffect(observe(maintenanceIntent.result, (result) => {
    // Aggregate save counters or another view's intent cannot acknowledge ours.
    if (desktopService.enabled() && result?.id === serviceSaveId() && result?.recoveryEdit && result.state === "applied") {
      waitForOrder(true);
      setDirty(false);
      setMessage("Saved.");
      requestForm();
    }
  }));
  // Inspect the other version without rebasing or throwing away this draft.
  const compareSaved = async () => {
    if (review()) { setReview(undefined); return; }
    const order = JSON.stringify(view()?.order);
    const latest = await invoke<{ form?: Form; base?: Record<string, unknown> }>("recovery_load").catch(() => undefined);
    if (conflict() && latest?.form && order === JSON.stringify(view()?.order) && order === JSON.stringify(latest.base?.order)) {
      maintenanceIntent.clearError();
      setReview(latest.form);
    }
  };
  const reload = async () => {
    if (dirty() && !discard()) { maintenanceIntent.clearError(); setDiscard(true); return; }
    setDiscard(false);
    setMessage("");
    maintenanceIntent.clearError();
    setReview(undefined);
    setDirty(false);
    setLoaded(false);
    const next = await invoke<RecoveryView>("recovery_reload").catch((error) => { setMessage(String(error)); return undefined; });
    if (next) apply(next); else requestForm();
  };

  observeMaintenanceReceipt();
  onMount(() => {
    if (!inTauri()) return;
    refreshRecovery();
    let stop: (() => void) | undefined;
    let gone = false;
    // Subscribe before reading. An event overtaking the initial read wins.
    let received = false;
    const read = () => {
      if (!gone && !received) void invoke<RecoveryView>("recovery_view").then((next) => {
        if (!gone && !received) apply(next);
      }, () => {});
    };
    listen<RecoveryView>("recovery-changed", (e) => {
      received = true;
      if (!gone) apply(e.payload);
    }).then((off) => { if (gone) off(); else { stop = off; read(); } }, read);
    onCleanup(() => { gone = true; stop?.(); });
  });

  const usable = () => !review() && loaded() && !!view()?.has_machines && !servicePending() && !saving() && !awaitingOrder();
  const on = () => usable() && form.enabled;
  const syncStatus = () => {
    const status = view()?.status ?? "";
    const counts = /^(\d+) of (\d+) computers synced$/.exec(status);
    if (status === "Connect one computer that runs agents to save changes.") return tr("Connect one computer that runs agents to save changes.");
    if (status === "Could not read settings on this computer.") return tr("Could not read settings on this computer.");
    if (!counts) return tr(status);
    if (counts[1] === counts[2]) return tr("All computers synced");
    return tr("Synced on %1 of %2 computers. Others sync when connected.", counts[1], counts[2]);
  };
  const rule = (r: { id: string; label: string }) => {
    const session = r.id === "session_limit";
    const delaysOn = () => on() && !!shown().rules[r.id] && (!session || shown().session_limit_mode === "interval");
    return (
      <Group>
        <div class="rec-rule">
          <Check label={r.label} checked={!!shown().rules[r.id]} disabled={!on()} onChange={(v) => edit(() => setForm("rules", r.id, v))} />
          <Show when={session}>
            <div class="rec-mode">
              <Select value={shown().session_limit_mode} label={r.label} disabled={!on() || !shown().rules[r.id]}
                onChange={(v) => edit(() => setForm("session_limit_mode", v))}
                options={[{ value: "reset", label: trNoop("Wait for reset") }, { value: "interval", label: trNoop("Retry on a schedule") }]} />
              <p class="set-hint">{tr("Wait until the provider's reset time by default. If no reset time is available, recovery needs your attention. Choose a schedule to retry at your own intervals.")}</p>
            </div>
          </Show>
          <label class="rec-delays" classList={{ disabled: !delaysOn() }}>
            <span class="set-label">{tr("Retry after (seconds)")}</span>
            <TextInput class="field mono grow" placeholder="15, 30, 60, 300, -1" value={shown().delays[r.id] ?? ""} disabled={!delaysOn()}
              onInput={(e) => { const text = e.currentTarget.value; edit(() => setForm("delays", r.id, text)); }} />
          </label>
        </div>
      </Group>
    );
  };
  const feedback = () => {
    if (discard()) return tr("Discard unsaved priority and recovery changes?");
    if (saving()) return tr("Saving changes…");
    if (review()) return tr("Viewing saved settings. Your draft is unchanged.");
    if (conflict()) return tr("Settings changed on another computer. Review the saved version before saving.");
    if (message() && message() !== "Saved.") return tr(message());
    if (!view()?.has_machines || !loaded()) return syncStatus() || tr("Loading settings…");
    if (dirty()) return view()?.can_save ? tr("Unsaved changes") : syncStatus();
    return [message() && tr(message()), syncStatus()].filter(Boolean).join(" ");
  };
  const footer = () => <footer class="policy-actions">
    <div class="grow" role="status">
      <Show when={!desktopService.enabled() || (!maintenanceIntent.blocked() && !maintenanceIntent.error())}>
        <span classList={{ "priority-warn": conflict() || (!!message() && message() !== "Saved.") }}>
          {feedback()}
        </span>
      </Show>
      <Show when={desktopService.enabled()}><MaintenanceStatus /></Show>
    </div>
    <Show when={view()?.known && !view()!.has_machines}>
      <button type="button" class="btn" onClick={() => setPage("machines")}>{tr("Open Machines")}</button>
    </Show>
    <Show when={!discard()} fallback={<>
      <button class="btn ghost" onClick={() => setDiscard(false)}>{tr("Cancel")}</button>
      <button class="btn danger" onClick={() => void reload()}>{tr("Discard changes")}</button>
    </>}>
      <Show when={conflict()}>
        <button class="btn" onClick={() => void compareSaved()}>{review() ? tr("Show draft") : tr("Show saved")}</button>
      </Show>
      <button class="btn ghost" disabled={saving() || servicePending() || awaitingOrder() || (props.priority && !dirty() && loaded())}
        onClick={() => void reload()}>{(props.priority && loaded()) || conflict() ? tr("Discard") : tr("Reload")}</button>
      <button type="button" class="btn primary" disabled={!dirty() || !usable() || !view()?.can_save || conflict()}
        onClick={() => void save()}>{tr("Save changes")}</button>
    </Show>
  </footer>;
  const setup = () => <div class="policy-setup">
    <div class="priority-card">
      <Icon name="monitor" size={22} />
      <h2>{tr("Connect shared settings")}</h2>
      <p>{tr("Connect this computer to view and edit account priority and recovery rules. Other computers can be offline.")}</p>
      <p>{tr("Zerus will apply your current update preferences and sync settings in the background. Connecting does not change your rules.")}</p>
      <MaintenanceStatus />
      <Show when={!maintenanceIntent.blocked()}>
        <Show when={desktopService.ready("fleet")} fallback={<p>{tr("Waiting for the local desktop service…")}</p>}>
          <button type="button" class="btn primary" disabled={connecting() || servicePending()} onClick={() => void connect()}>
            {connecting() ? tr("Connecting…") : tr("Connect shared settings")}
          </button>
        </Show>
      </Show>
    </div>
  </div>;
  if (props.priority) return <div class="priority-page">
    <Show when={needsSetup() || !base()}>
      <button class="btn ghost priority-return" onClick={() => setPage(props.priority!.from)}>
        <Icon name="chevron-left" size={15} />{priorityOrigin(props.priority!.from)}
      </button>
    </Show>
    <Show when={!needsSetup()} fallback={setup()}>
      <Show when={!!base()} fallback={<div class="policy-setup">
        <h2>{tr("Account priority")}</h2>
        <p>{view()?.error ? tr(view()!.error) : syncStatus() || tr("Loading settings…")}</p>
        <Show when={desktopService.enabled()}><MaintenanceStatus /></Show>
        <Show when={view()?.known && !view()!.has_machines}>
          <button type="button" class="btn" onClick={() => setPage("machines")}>{tr("Open Machines")}</button>
        </Show>
        <Show when={view()?.error}><button type="button" class="btn" onClick={() => void reload()}>{tr("Retry")}</button></Show>
      </div>}>
        <AccountOrder target={props.priority} value={shown().account_priority} disabled={!usable()} recovery={shown().enabled && !!shown().rules.session_limit}
          change={(value) => edit(() => setForm("account_priority", reconcile(value)))} />
        {footer()}
      </Show>
    </Show>
  </div>;
  return (
    <Show when={!needsSetup()} fallback={setup()}>
        <SectionHead title={trNoop("Automatic recovery")} intro={tr("Shared by all connected machines. Agents finish their own retries first; recovery continues the same task.")} />
        <Group>
          <Check label={trNoop("Recover automatically after temporary failures")} checked={shown().enabled} disabled={!usable()} onChange={(v) => edit(() => setForm("enabled", v))} />
          <div class="set-actions"><button class="btn small" onClick={() => openPriority({ from: "settings" })}>{tr("Account priority")}</button></div>
        </Group>
        <div class="rec-rules"><For each={RULES}>{rule}</For></div>
        <div class="set-note"><Lines text={tr(HELP)} /></div>
      {footer()}
    </Show>
  );
}
