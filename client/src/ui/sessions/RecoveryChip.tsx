import { createEffect, createMemo, createSignal, onCleanup, Show } from "solid-js";
import { Icon } from "../lib/icons";
import { ChipPopover } from "./ChipPopover";
import { useNow } from "../../store/latest";
import { computerOffline } from "../../store/catalog";
import { followedFor, notify } from "../../store/actions";
import { recoveryError, recoveryPending, runRecoveryAction } from "../../store/recovery";
import { refreshSessionUsage, sessionUsage } from "../../store/sessionUsage";
import { composer } from "../../store/composer";
import { setDetailTab } from "../../store/ui";
import { terminal } from "../../store/terminal";
import { recoveryInspection, recoveryUsageNotice, recoveryView, type RecoveryView } from "./recovery-ui";
import { nativeRoute } from "./native-entry";
import type { Session } from "./types";
import { tr } from "../../i18n";

export function createRecoveryView(session: () => Session) {
  const now = useNow(1000);
  return createMemo(() => {
    const row = session();
    const online = !computerOffline(row.computer);
    const details = recoveryInspection(row, followedFor(row.key));
    const job = details.recovery as { id?: unknown } | undefined;
    const jobId = typeof job?.id === "string" ? job.id : "";
    const notice = recoveryUsageNotice(row, details, sessionUsage(), online, now());
    return recoveryView(details, online, now(), recoveryPending(row, jobId), recoveryError(row, jobId), notice);
  });
}

type RecoveryProps = { session: Session; view: RecoveryView };

/** A scheduled retry has no live turn to interrupt. Keep its own Stop visible. */
export function RetryBar(props: RecoveryProps) {
  return (
    <Show when={props.view.cancel.visible}>
      <div class="cmp-retry" role="group" aria-label={tr("Automatic recovery")}>
        <div class="cmp-retry-info">
          <strong role="timer" title={props.view.status}>{props.view.countdown}</strong>
          <span class="ell" title={props.view.detailFull}>{props.view.detail}</span>
        </div>
        <Show when={props.view.now.visible}>
          <button type="button" class="btn small" disabled={!props.view.now.enabled}
            onClick={() => void runRecoveryAction(props.session, props.view, "now")}>{tr("Retry now")}</button>
        </Show>
        <button type="button" class="btn small cmp-stop-retries" disabled={!props.view.cancel.enabled}
          onClick={() => void runRecoveryAction(props.session, props.view, "cancel")}>
          <Icon name="square" size={12} />{tr("Stop retries")}
        </button>
      </div>
    </Show>
  );
}

export function RecoveryChip(props: RecoveryProps & { compact: boolean; statusLabel?: string }) {
  const [open, setOpen] = createSignal(false);
  const [keyboard, setKeyboard] = createSignal(false);
  const [historyOpen, setHistoryOpen] = createSignal(false);
  let chip!: HTMLButtonElement;
  let historyDialog: HTMLDialogElement | undefined;
  const online = () => !computerOffline(props.session.computer);
  const view = () => props.view;
  const repeatsStatus = () => view().cancel.visible || (view().failure && props.statusLabel === view().label);
  createEffect(() => { if (!view().active) { setOpen(false); setHistoryOpen(false); } });
  createEffect(() => {
    if (historyOpen() && historyDialog && !historyDialog.open) historyDialog.showModal();
    if (!historyOpen() && historyDialog?.open) historyDialog.close();
  });
  onCleanup(() => { if (historyDialog?.open) historyDialog.close(); });
  const historyText = () => view().attempts.map((entry) => `${tr("%1  %2 (%3 attempts)", entry.at, entry.label, entry.attempts)}${entry.reason ? `\n${entry.reason}` : ""}`).join("\n");
  const openTerminal = () => {
    setOpen(false);
    if (!online()) return;
    if (props.session.cmd === "dsh") { nativeRoute(props.session)(); return; }
    if (!terminal.texts()?.supported) { notify("error", terminal.texts()?.reason || tr("Terminal is unavailable for this session."), true); return; }
    terminal.opened();
    setDetailTab("terminal");
  };
  const openRecoverySettings = () => {
    setOpen(false);
    void import("../screens/settings/sections").then(({ openSettings }) => openSettings("recovery"));
  };
  return (
    <Show when={view().active}>
      <span class="att-anchor cmp-alert">
        <button ref={chip} type="button" class={`tchip ${view().tone === "danger" ? "danger" : "warn"}`} classList={{ on: open() }} aria-haspopup="dialog" aria-expanded={open()}
          aria-label={repeatsStatus() ? `${view().label} — ${tr("Details")}` : view().label} title={`${view().status}\n${view().detail}`.trim()}
          onClick={(event) => { setKeyboard(event.detail === 0); setOpen(!open()); }}>
          <Icon name="rotate-ccw" size={13} />
          {repeatsStatus() ? tr("Details") : props.compact ? view().shortLabel : view().label}
        </button>
        <ChipPopover fitComposer open={open()} anchor={chip} label={tr("Automatic recovery")} keyboard={keyboard()} class="recovery-pop" width={560} onClose={(focus) => { setOpen(false); if (focus) chip.focus(); }}>
          <p class="recovery-status">{view().status}</p>
          <Show when={view().detail}><p class="recovery-detail" title={view().detailFull}>{view().detail}</p></Show>
          <Show when={view().help}><p class="recovery-help">{view().help}</p></Show>
          <div class="recovery-actions">
            <Show when={view().now.visible}><button type="button" class="btn small" disabled={!view().now.enabled} onClick={() => void runRecoveryAction(props.session, view(), "now")}>{tr("Retry now")}</button></Show>
            <Show when={view().cancel.visible}><button type="button" class="btn small" disabled={!view().cancel.enabled} onClick={() => void runRecoveryAction(props.session, view(), "cancel")}>{tr("Cancel retry")}</button></Show>
            <Show when={view().history.visible}><button type="button" class="btn small" disabled={!view().history.enabled} onClick={() => { setOpen(false); setHistoryOpen(true); }}>{tr("Attempts…")}</button></Show>
            <Show when={view().terminal.visible}><button type="button" class="btn small" disabled={!view().terminal.enabled} onClick={openTerminal}>{tr("Open Terminal")}</button></Show>
            <Show when={view().usage.visible}><button type="button" class="btn small" disabled={!view().usage.enabled} onClick={() => { void refreshSessionUsage(true); void composer.refresh(); }}>{tr("Refresh usage")}</button></Show>
            <span class="grow" />
            <Show when={view().settingsVisible}><button type="button" class="btn small" onClick={openRecoverySettings}>{tr("Settings…")}</button></Show>
          </div>
        </ChipPopover>
      </span>
      <dialog ref={historyDialog} class="dlg recovery-history-dialog" aria-labelledby="recovery-history-title" onCancel={(event) => { event.preventDefault(); setHistoryOpen(false); }} onClose={() => setHistoryOpen(false)}>
        <div class="dlg-head"><h2 id="recovery-history-title">{tr("Recovery attempts — Zerus")}</h2></div>
        <div class="dlg-body"><textarea class="recovery-history" readonly aria-label={tr("Recovery attempts")} value={historyText()} /></div>
        <div class="dlg-foot"><span class="spacer" /><button type="button" class="btn" data-initial onClick={() => setHistoryOpen(false)}>{tr("Close")}</button></div>
      </dialog>
    </Show>
  );
}
