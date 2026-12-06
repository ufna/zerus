import { continueList } from "../lib/list-edit";
import { replaceText, textComposing } from "../lib/text-edit";
import { TextArea } from "../lib/TextField";
import { Show, Suspense, createEffect, createMemo, createSignal, lazy, on, onCleanup, onMount } from "solid-js";
import { createVoice, voicePort } from "../../store/voice";
import { VoiceToolbar, VoicePreview } from "./VoiceControls";
import { pageHidden } from "../../store/visibility";
import { flag } from "../../store/settings";
import { subagentOpen } from "../../store/ui";
import { Icon } from "../lib/icons";
import { CHECKING_SESSION, composer } from "../../store/composer";
import { activity } from "../../store/session";
import { suggestions, suggestedInput } from "../../store/suggestions";
import { contentScale, selected } from "../../store/ui";
import { computerFresh, computerOffline } from "../../store/catalog";
import { detailsFor, followedFor } from "../../store/actions";
import { onCommand, platform } from "../../store/shortcuts";
import { clipboardFiles, clipboardImage } from "../../bridge";
import { pasteClipboardImage, pasteNative, pasteRoute, samePaste, type PasteBinding } from "./paste-files";
import { isRetiredAgy } from "./types";
import { actionEntries } from "./ActionDialogs";
import { snapshotOf } from "./actions-ui";
import { markReadChip, runMarkRead } from "./mark-entries";
import { ModelSettingsButton } from "./ModelSettings";
import { DeliveryHistoryHint, hasDeliveryHistoryHint } from "./DeliveryHistoryHint";
import { AttachmentsChip } from "./Attachments";
import { RecoveryChip } from "./RecoveryChip";
import { SessionUsageChip, UsageLimitChip } from "./UsageChips";
import { captionText, statusOf, workingTime } from "./SessionCard";
import { allowRetryShown, moveFocusOff } from "./composer-ui";
import { activityDetails, focusTranscript, following, jumpToLatest, setActivityDetails, shownSearchPreview, unseen } from "./Activity";
import { jumpButton } from "./search-hit";
import { OwnMessageNavigation } from "./OwnMessageNavigation";
import type { ChipTone } from "../../types";
import { tr } from "../../i18n";
import { CacheChip } from "./CacheChip";
import { ChipPopover } from "./ChipPopover";
import { trText } from "../../text";
import { machineCards } from "../../store/machines";
import type { ReferenceTarget } from "./FileReferenceDialog";
import { sameDraft, styleOfPlatform, withReference, type DraftBinding } from "./file-reference";

// The status and usage row sits above the editor. Draft, Activity and send
// controls are below it; the draft and action admission stay in the store.

// Editor height at 100% content scale, 76-720 px, remembered per viewer.
const EDITOR = { initial: 114, min: 76, max: 720 };
const HEIGHT_KEY = "zerus-client-editor-height";
const savedHeight = (() => { try { return Number(localStorage.getItem(HEIGHT_KEY)) || 0; } catch { return 0; } })();
// Reference an existing file loads with its first use (zerus-5wmh.13.5).
const FileReferenceDialog = lazy(() => import("./FileReferenceDialog").then((m) => ({ default: m.FileReferenceDialog })));
const [editorHeight, setEditorHeightRaw] = createSignal(savedHeight >= EDITOR.min ? Math.min(EDITOR.max, savedHeight) : EDITOR.initial);
const setEditorHeight = (h: number) => {
  const v = Math.round(Math.max(EDITOR.min, Math.min(EDITOR.max, h)));
  setEditorHeightRaw(v);
  try { localStorage.setItem(HEIGHT_KEY, String(v)); } catch { /* storage may be unavailable */ }
};
/** Qt's double-click reset removes the stored height (MessageComposer.cpp:288-290). */
const resetEditorHeight = () => {
  setEditorHeightRaw(EDITOR.initial);
  try { localStorage.removeItem(HEIGHT_KEY); } catch { /* storage may be unavailable */ }
};

const COMPACT_WIDTH = 690;
const STACKED_WIDTH = 520;

const USUAL_STOP = () => tr("Interrupt the current turn, like Escape in Terminal. The session stays open; queued messages follow the agent's native behavior.");
const CANCEL_SEND = () => tr("Cancel the pending send and unlock the message for editing. Compaction or startup continues; use Stop to interrupt the agent.");
const CANCEL_LOCKED = () => tr("The desktop service is finishing this send; it can't be cancelled here.");

/**
 * The center grip shares the status row. Drag up to grow the field,
 * double-click or Home to reset, Up and Down resize by 20 px. Activity keeps
 * at least 120 px.
 */
function ResizeHandle(props: { hidden: boolean }) {
  const [dragging, setDragging] = createSignal(false);
  let release: (() => void) | undefined;
  onCleanup(() => release?.());
  const limit = (el: HTMLElement) => {
    const pane = el.closest(".activity-wrap")?.getBoundingClientRect();
    const editor = el.closest(".composer")?.querySelector(".cmp-editor")?.getBoundingClientRect();
    if (!pane || !editor) return EDITOR.max;
    const activity = pane.height - (el.closest(".cmp-col")?.getBoundingClientRect().height ?? 0);
    return Math.max(EDITOR.min, Math.min(EDITOR.max, (editor.height + Math.max(0, activity - 120)) / contentScale()));
  };
  const down = (e: PointerEvent) => {
    if (e.button !== 0 || dragging()) return;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const startY = e.clientY, start = editorHeight(), max = limit(el);
    setDragging(true);
    const move = (m: PointerEvent) => setEditorHeight(Math.min(max, start + (startY - m.clientY) / contentScale()));
    const up = () => {
      release = undefined;
      setDragging(false);
      el.removeEventListener("pointermove", move);
      el.removeEventListener("lostpointercapture", up);
    };
    release = up;
    el.addEventListener("pointermove", move);
    el.addEventListener("lostpointercapture", up);
  };
  const key = (e: KeyboardEvent) => {
    const el = e.currentTarget as HTMLElement;
    if (e.key === "Home") resetEditorHeight();
    else if (e.key === "ArrowUp") setEditorHeight(Math.min(limit(el), editorHeight() + 20));
    else if (e.key === "ArrowDown") setEditorHeight(editorHeight() - 20);
    else return;
    e.preventDefault();
  };
  return (
    <div class="cmp-resize" classList={{ dragging: dragging() }} hidden={props.hidden} tabindex="0" role="separator" aria-orientation="horizontal"
      aria-label={tr("Message field height")} aria-valuemin={EDITOR.min} aria-valuemax={EDITOR.max} aria-valuenow={editorHeight()}
      onPointerDown={down} onDblClick={resetEditorHeight} onKeyDown={key}>
      <i class="cmp-grip" aria-hidden="true" />
    </div>
  );
}

export function Composer() {
  const s = () => selected()!;
  const v = () => composer.view();
  const voice = createVoice(voicePort);
  onCleanup(() => { void voice.close(); });
  const child = () => !!v()?.subagent;
  // Reference an existing file (zerus-5wmh.13.5): bound to the draft it opened on.
  const [reference, setReference] = createSignal<DraftBinding & { target: ReferenceTarget }>();
  const openReference = () => {
    const view = v(), session = s();
    if (!view || composer.locked()) return;
    const card = machineCards[session.computer];
    setReference({ handle: view.handle, key: view.key, epoch: view.text_epoch, target: {
      local: session.computer === "", machine: session.machine, host: session.computer, style: styleOfPlatform(card?.platform) } });
  };
  /**
   * The sentence goes in as an ordinary edit, only into the draft the dialog
   * opened on: the same composer and text, and no send, attach or remove
   * under way. Otherwise nothing is inserted, as Qt's current() check.
   */
  const insertReference = (bound: DraftBinding, sentence: string): string | undefined => {
    if (!sameDraft(composer.view(), bound, composer.locked())) return undefined;
    const selection = composer.selection();
    const placed = withReference(composer.text(), selection.start, selection.end, sentence);
    if (!placed) return tr("Message exceeds 64 KiB.");
    composer.input(placed.text, placed.cursor, placed.cursor);
    requestAnimationFrame(() => { if (!editor.isConnected) return; editor.focus(); editor.setSelectionRange(placed.cursor, placed.cursor); });
    return undefined;
  };
  const online = () => !computerOffline(s().computer);
  const details = createMemo(() => detailsFor(s(), online(), followedFor(s().key)));
  const retired = () => isRetiredAgy(s(), details());
  createEffect(() => {
    const view = v(), row = s(), d = details();
    voice.follow(view ? { handle: view.handle, key: view.key, visible: !pageHidden() && !subagentOpen() && view.input_visible,
      revision: JSON.stringify([view.loaded, view.sending, view.waiting, view.attaching, view.available, view.block_reason, view.inspect_error, row.runId, row.conversationId, d?.run_id, d?.conversation_id,
        flag("speech/video_mode"), flag("speech/preview_before_send")]) } : undefined);
  });
  const act = createMemo(() => actionEntries(s(), details()));
  const mark = createMemo(() => markReadChip(s(), computerFresh(s().computer)));
  const liveState = createMemo(() => {
    const row = s(), state = activity.currentSummary();
    return activity.target()?.id === row.key && row.runId && row.conversationId
      && state?.run_id === row.runId && state.conversation_id === row.conversationId ? state : undefined;
  });
  const liveChild = () => s().subagents?.find(agent => agent.id === subagentOpen());
  const kind = () => {
    const status = statusOf(s());
    return status === "offline" || !subagentOpen() ? status : liveChild()?.state ?? "unknown";
  };
  // Qt's compaction indicator (ActivityView.cpp 1899-1901) over the details it is given (3974-3975: an
  // offline host, a failed read or a session not running reads as unavailable).
  const compacting = createMemo(() => {
    const state = liveState();
    return !subagentOpen() && s().tracked && online() && !v()?.inspect_error && s().state === "running" && state?.phase === "compacting"
      && state.runtime_state === "live" && state.process_state === "running" && state.state !== "archived";
  });
  const active = () => kind() === "working" || kind() === "background" || compacting();
  const liveCaption = () => {
    const status = kind();
    if (status === "offline") return tr("Offline");
    if (compacting()) return tr("Compacting context…");
    if (status === "working") return tr("Working");
    if (status === "background") return tr("Background");
    if (!subagentOpen()) return captionText(s().caption);
    switch (status) {
      case "attention": return tr("Needs attention");
      case "error": return tr("Error");
      case "paused": return tr("Paused");
      case "ended": return tr("Stopped");
      case "ready": return tr("Ready");
      default: return tr("Status unknown");
    }
  };
  const detail = () => {
    if (!activityDetails() || !active()) return "";
    const state = liveState();
    const detail = subagentOpen() ? liveChild()?.summary : state?.current_tool || state?.activity_summary || s().summary;
    return typeof detail === "string" && detail !== liveCaption() ? detail : "";
  };
  const elapsed = () => subagentOpen() ? undefined : workingTime(s());
  createEffect(() => {
    const row = s(), state = followedFor(row.key).value ?? {};
    const raw = state.prompt_suggestion as { text?: unknown; at?: unknown } | undefined;
    const phase = typeof state.phase === "string" ? state.phase : row.phase;
    const active = !child() && phase === "idle" && online() && row.state === "running";
    suggestions.set(row.catalogKey, active && typeof raw?.text === "string" ? raw.text : "", typeof raw?.at === "number" ? raw.at : 0);
  });
  const suggestion = () => child() ? undefined : suggestions.get(s().catalogKey, !!v()?.sending || !!v()?.waiting);
  const [width, setWidth] = createSignal(Infinity);
  const compact = () => width() < COMPACT_WIDTH * contentScale();
  const stacked = () => width() < STACKED_WIDTH * contentScale();
  const narrowStatus = () => width() < 370;
  let root!: HTMLDivElement;
  let editor!: HTMLTextAreaElement;

  /** The cursor as Qt keeps it: the anchor and the position. */
  const caret = () => editor.selectionDirection === "backward"
    ? { anchor: editor.selectionEnd, position: editor.selectionStart }
    : { anchor: editor.selectionStart, position: editor.selectionEnd };
  const remember = () => { const c = caret(); composer.select(c.anchor, c.position); };
  // A text Rust hands back (a higher epoch, another composer) brings its cursor; other views leave the field alone.
  const handedBack = createMemo(() => `${v()?.handle ?? ""}:${v()?.text_epoch ?? ""}`);
  createEffect(on(handedBack, () => {
    const sel = composer.selection();
    const start = Math.min(sel.start, sel.end), end = Math.max(sel.start, sel.end);
    try { editor.setSelectionRange(start, end, sel.start <= sel.end ? "forward" : "backward"); } catch { /* not rendered */ }
  }));

  const stopTurn = () => {
    if (child()) return false;
    const stop = act().stop;
    if (!stop.shown || stop.disabled) return false;
    // A refused interrupt keeps its turn's prompt with the turn (Qt 1204), bound to this Stop.
    void composer.interrupted().then((stopped) => stop.interrupt().then((out) => { if (out && out.outcome !== "done") void composer.interruptFailed(stopped); }));
    return true;
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.isComposing || e.keyCode === 229 || textComposing(editor)) return;
    if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
      const next = suggestedInput(composer.text(), suggestion() ?? "", composer.locked());
      if (next && replaceText(editor, next)) {
        e.preventDefault();
        editor.setSelectionRange(next.length, next.length);
        composer.select(next.length, next.length);
      }
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void composer.send(); return; }
    // Like Escape in Terminal: stop a working turn, otherwise leave the field (ComposeEdit::keyPressEvent).
    if (e.key === "Escape") { e.preventDefault(); if (!stopTurn()) editor.blur(); }
  };
  /**
   * Qt's insertFromMimeData (MessageComposer.cpp 186-196): copied local files
   * are attached, otherwise an image is pasted, otherwise the text. A paste
   * without files stays the webview's own. Files without their paths ask the
   * native clipboard (bounded, off the UI thread); its answer applies only to
   * the draft the paste was made in. On Linux an empty event asks the native
   * clipboard for its image the same way: WebKitGTK passes no image.
   */
  const onPaste = (e: ClipboardEvent) => {
    if (!e.clipboardData) return;
    const route = pasteRoute(e.clipboardData, platform === "windows", platform === "linux");
    if (route.kind === "text") return;
    e.preventDefault();
    if (route.kind === "paths") { void composer.attachPasted(route.paths); return; }
    const view = v();
    if (!view) return;
    const at = composer.selection();
    const bound: PasteBinding = { handle: view.handle, key: view.key, epoch: view.text_epoch, text: composer.text(), start: at.start, end: at.end };
    const current = () => samePaste(composer.view(), bound, composer.locked(), composer.text(), composer.selection());
    if (route.kind === "image") {
      void pasteClipboardImage({ read: clipboardImage, current, image: (file) => { void composer.pasteImage(file); } });
      return;
    }
    void pasteNative(route, {
      native: clipboardFiles,
      current,
      attach: (paths) => { void composer.attachPasted(paths); },
      image: (file) => { void composer.pasteImage(file); },
      text: (text) => { if (document.activeElement === editor) document.execCommand("insertText", false, text); },
    });
  };

  onMount(() => {
    const stopVoice = (event: KeyboardEvent) => {
      if (!voice.shown()?.recording || event.isComposing || document.querySelector("dialog[open]")) return;
      if (event.code !== "Space" && event.key !== "Escape") return;
      event.preventDefault(); event.stopImmediatePropagation();
      void voice.input({ kind: "stop", forget_send: false });
    };
    const blurVoice = () => { if (voice.shown()?.recording) void voice.input({ kind: "stop", forget_send: true }); };
    addEventListener("keydown", stopVoice, true); addEventListener("blur", blurVoice);
    onCleanup(() => { removeEventListener("keydown", stopVoice, true); removeEventListener("blur", blurVoice); });
    // Composer chords go through the window router (store/shortcuts.ts) while the focus is in the field.
    const stops = [onCommand("message.send", () => { void composer.send(); }, () => editor)];
    if (root.clientWidth) setWidth(root.clientWidth);
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(() => setWidth(root.clientWidth));
    observer?.observe(root);
    onCleanup(() => { for (const stop of stops) stop(); observer?.disconnect(); void composer.flush(); });
  });
  createEffect(() => {
    if (!composer.pushEnabled()) return;
    // Remove the action when disabled, so Cut keeps its keys (Qt 841-853).
    const stop = onCommand("message.push", () => { void composer.push(); }, () => editor);
    onCleanup(stop);
  });

  const retired = () => isRetiredAgy(s(), details());
  const status = () => {
    const current = composer.status();
    return retired() && !current.text
      ? { ...current, text: tr("Antigravity integration has been retired from Zerus.") } : current;
  };
  const statusDetail = () => {
    const text = status().text, session = v()?.session_status ?? "";
    return session && session !== text ? `${text}\n${session}` : text;
  };
  // While a search hit shows, the button stays and goes back to the latest activity (ActivityView.cpp:1631-1636).
  const jump = () => jumpButton({ following: following(), unseen: unseen(), searchShown: !!shownSearchPreview() });
  const jumpCaption = () => jump().caption;
  const editorTip = () => v()?.waiting ?? (v()?.session_blocks_input ? v()!.session_status : undefined);
  // A required question card stands in for the editor, its grip and the action row; the toolbar stays (setInputVisible, 1126-1131).
  // They stay mounted and only hide, as Qt's setVisible: the editor's command, observer and flush need it.
  const input = () => v()?.input_visible !== false;
  const sendLabel = () => v()?.sending || v()?.waiting ? trText(v()!.send_label) : tr("Send");
  const outboxReserved = () => composer.sendAvailability() === "outbox-reserved";
  const checkingCaption = () => tr("Checking the session…");
  const checking = () => !status().error && (status().text === CHECKING_SESSION || status().text === checkingCaption());
  const historyHint = () => hasDeliveryHistoryHint(v(), composer.text());
  const draftStatus = () => input() && !checking() && (status().text || (historyHint() ? tr("This text may already have been delivered") : ""));
  const warning = () => !!v()?.waiting || !!v()?.ordinary_send_block || historyHint();
  const [noticeOpen, setNoticeOpen] = createSignal(false);
  const [noticeKeyboard, setNoticeKeyboard] = createSignal(false);
  let noticeButton!: HTMLButtonElement;
  createEffect(on([() => v()?.key, () => !!draftStatus()], () => setNoticeOpen(false)));
  return (
    <div class="composer session-composer" ref={root} data-shortcut-context="composer" classList={{ blocked: !!v()?.session_blocks_input, compact: compact(), stacked: stacked(), "narrow-status": narrowStatus() }}>
      <div class="cmp-status-row">
        <div class="cmp-session-status" classList={{
          attention: draftStatus() ? warning() && !status().error : kind() === "attention",
          error: draftStatus() ? status().error : kind() === "error",
        }}>
          <span class="cmp-work-indicator" aria-hidden="true">
            <Show when={active() && !draftStatus()} fallback={<i class="cmp-status-dot" />}>
              <span class="cmp-working-flower">✻</span>
            </Show>
          </span>
          <Show when={draftStatus()} fallback={
            <>
              <span class="cmp-live-label ell" role="status" title={liveCaption()}>{liveCaption()}</span>
              <Show when={elapsed()}>{time => <span class="cmp-elapsed" title={tr("Elapsed time")}>{time()}</span>}</Show>
              <Show when={detail()}>{label => <span class="cmp-live-detail ell" title={label()}>{label()}</span>}</Show>
            </>
          }>{notice => (
            <div class="cmp-draft-status" classList={{ "cmp-status": !status().multiline, error: status().error,
              waiting: !status().error && warning() }}>
              <button type="button" class="cmp-draft-notice" ref={noticeButton} title={statusDetail() || notice()}
                aria-haspopup="dialog" aria-expanded={noticeOpen()} onClick={(event) => {
                  setNoticeKeyboard(event.detail === 0);
                  setNoticeOpen(!noticeOpen());
                }}>
                <span class="ell" role="status">{notice()}</span>
              </button>
              <Show when={status().compactionNoticeId} keyed>{(requestId) =>
                <button type="button" class="icon-btn small" title={tr("Dismiss compaction notice")} aria-label={tr("Dismiss compaction notice")}
                  onClick={(event) => {
                    if (document.activeElement === event.currentTarget) editor.focus();
                    void composer.dismissCompactionNotice(requestId);
                  }}><Icon name="x" size={13} /></button>
              }</Show>
              <ChipPopover open={noticeOpen()} anchor={noticeButton} label={notice()} keyboard={noticeKeyboard()} class="cmp-notice-pop"
                onClose={(focus) => { setNoticeOpen(false); if (focus) noticeButton.focus(); }}>
                <p>{statusDetail() || notice()}</p>
                <Show when={status().text && historyHint()}><DeliveryHistoryHint view={v()} text={composer.text()} shown={input()} /></Show>
              </ChipPopover>
            </div>
          )}</Show>
        </div>
        <ResizeHandle hidden={!input()} />
        <div class="cmp-metrics">
          <Show when={!child() && v()}><CacheChip compact={false} /></Show>
          <SessionUsageChip />
        </div>
      </div>
      <VoicePreview voice={voice} />
      <TextArea ref={editor} historyKey={handedBack()} class="cmp-editor" hidden={!input()} style={{ height: `${editorHeight() * contentScale()}px` }} aria-label={tr("Message to selected agent")}
        placeholder={suggestion() || tr("Message this agent…")} readOnly={composer.locked()} disabled={!v()} value={composer.text()} title={editorTip()}
        onInput={(e) => { const c = caret(); composer.input(e.currentTarget.value, c.anchor, c.position); }}
        onSelect={remember} onKeyUp={remember} onMouseUp={remember}
        onBlur={() => { void composer.flush(); }} onKeyDown={onKey} onBeforeInput={continueList} onPaste={onPaste} />
      <Show when={input() && composer.hint()}><div class="cmp-hint" role="status">{composer.hint()}</div></Show>
      <Show when={reference()} keyed>{(bound) => (
        <Suspense><FileReferenceDialog target={bound.target} insert={(sentence) => insertReference(bound, sentence)} close={() => setReference(undefined)} /></Suspense>
      )}</Show>
      <div class="cmp-toolbar">
        <div class="cmp-toolbar-tools">
          <AttachmentsChip canPick={input()} />
          <span class="cmp-files" hidden={!input()}>
            <button type="button" class="icon-btn cmp-attach cmp-reference" disabled={!v() || composer.locked()} aria-label={tr("Reference an existing file")}
              title={tr("Reference an existing file")} onClick={openReference}><Icon name="file-text" size={16} /></button>
          </span>
          <VoiceToolbar voice={voice} />
          <button type="button" class="tchip icon" classList={{ accent: activityDetails() }} aria-pressed={activityDetails()}
            aria-label={tr("Detailed output")} title={tr("Detailed output")} onClick={() => setActivityDetails(!activityDetails())}>
            <Icon name={activityDetails() ? "eye" : "eye-off"} size={14} />
          </button>
          <OwnMessageNavigation />
          <Show when={jump().visible}>
            <button type="button" class="tchip icon" title={jumpCaption()} aria-label={jumpCaption()}
              onClick={(e) => { if (document.activeElement === e.currentTarget) moveFocusOff(focusTranscript, editor); jumpToLatest(); }}><Icon name="chevrons-down" size={14} /></button>
          </Show>
          <Show when={!child() && mark().active}>
            <button type="button" class="tchip accent" classList={{ icon: compact() }} title={mark().detail} aria-label={tr("Mark as read")}
              onClick={(e) => {
                if (document.activeElement === e.currentTarget) moveFocusOff(focusTranscript, editor);
                runMarkRead(snapshotOf(s()));
              }}>
              <Icon name="check-check" size={13} /><Show when={!compact()}>{tr("Mark as read")}</Show>
            </button>
          </Show>
          <Show when={!child() && v()?.cancel_send}>
            <button type="button" class="tchip link" disabled={v()?.cancel_locked} title={v()?.cancel_locked ? CANCEL_LOCKED() : CANCEL_SEND()} onClick={() => { void composer.cancelSend(); editor.focus(); }}>{tr("Cancel send")}</button>
          </Show>
          <Show when={!child()}>
            <RecoveryChip session={s()} compact={compact()} />
            <UsageLimitChip session={s()} compact={compact()} />
          </Show>
        </div>
        <div class="cmp-actions" hidden={!input()}>
          <Show when={v()?.session_status && v()!.session_status_error}>
            <button type="button" class="icon-btn cmp-attach" aria-label={tr("Refresh this session")} title={`${tr("Refresh this session")}\n${v()!.session_status}`}
              disabled={composer.operationLocked()} onClick={() => { void composer.refresh(); }}><Icon name="refresh-cw" size={17} /></button>
          </Show>
          <Show when={!retired() && allowRetryShown(v(), composer.operationLocked())}>
            <button type="button" class="btn ghost" title={tr("Check the terminal before sending again to avoid a duplicate message")}
              onClick={() => { void composer.allowRetry(); editor.focus(); }}><Icon name="refresh-cw" size={13} />{tr("Allow retry")}</button>
          </Show>
          <Show when={!child() && !retired()}><ModelSettingsButton /></Show>
          <Show when={!child() && act().stop.shown}>
            <button type="button" class="btn cmp-stop" aria-label={tr("Stop current turn")} title={act().stop.hint ?? USUAL_STOP()} disabled={act().stop.disabled}
              onClick={() => { stopTurn(); }}><Icon name="square" size={12} /><span>{tr("Stop")}</span></button>
          </Show>
          <button type="button" class="btn primary cmp-send" aria-label={tr("Send")} disabled={!composer.sendEnabled()}
            aria-busy={outboxReserved() || undefined} classList={{ "outbox-reserved": outboxReserved() }}
            title={v()?.waiting || (outboxReserved() ? tr("Sending…") : checking() ? checkingCaption()
              : v()?.ordinary_send_block || status().multiline ? status().text : sendLabel())}
            onClick={() => { void composer.send(); }}><span class="ell">{sendLabel()}</span><Icon name="arrow-up" size={17} stroke={2.4} /></button>
        </div>
      </div>
    </div>
  );
}
