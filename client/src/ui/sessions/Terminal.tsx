import { Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import type { Terminal as XTerm } from "@xterm/xterm";
import type { FitAddon } from "@xterm/addon-fit";
import { Icon } from "../lib/icons";
import { contentScale, selected, setMenu, toast } from "../../store/ui";
import { composer } from "../../store/composer";
import { clearInput, clearableText, composerTarget, recoverableInput } from "../../store/clearInput";
import type { PendingInput } from "../../bridge";
import { clipboardImage, copyVerbatim, pasteText } from "../../bridge";
import { platform } from "../../store/shortcuts";
import { clipboardKeyHandler, normalizeTerminalImage, terminalMenu, terminalPasteSource } from "./terminal-clipboard";
import { skin } from "../../skin/runtime";
import { OPENCODE_TERMINAL_CLOSED, screenShowsLatest, terminal, type Screen } from "../../store/terminal";
import { tr } from "../../i18n";

// xterm.js 6 loads when Terminal first opens. Linux keeps the DOM renderer;
// macOS and Windows add the WebGL addon and fall back to DOM when its
// context is lost. Scrollback is Qt's MaxHistoryLines (5000).

const encoder = new TextEncoder();
const webgl = typeof navigator !== "undefined" && /Mac|Windows/.test(navigator.userAgent);
const SCROLLBACK = 5000;
// Below this size Codex can clip its composer. Scroll the tab while reserving
// enough terminal cells for the composer and tmux's status bar.
const CODEX_MIN_COLS = 28;
const CODEX_MIN_ROWS = 8;

function imagePasteFailure(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  switch (message) {
    case "Pasting an image needs the desktop app.": return tr("Pasting an image needs the desktop app.");
    case "Pasting image files into Terminal is not supported on this computer.": return tr("Pasting image files into Terminal is not supported on this computer.");
    case "Terminal changed or image bytes changed before transfer; nothing was pasted.": return tr("Terminal changed or image bytes changed before transfer; nothing was pasted.");
    default: return message;
  }
}

function theme() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return { background: v("--z-color-terminal-bg"), foreground: v("--z-color-terminal-fg"), cursor: v("--z-color-accent") };
}

export function TerminalTab() {
  let host!: HTMLDivElement;
  const isCodex = () => selected()?.agent === "codex";
  const [live, setLive] = createSignal<{ term: XTerm; measure: () => void } | undefined>();
  const [imagePasteError, setImagePasteError] = createSignal("");
  let inputScreen: Screen | undefined;
  let gone = false;
  let teardown: (() => void) | undefined;
  // Registered synchronously: the owner is gone once the imports below resolve.
  onCleanup(() => { gone = true; inputScreen = undefined; teardown?.(); });

  // Reactive inputs apply once the terminal exists.
  createEffect(() => {
    const l = live();
    if (!l) return;
    skin();
    queueMicrotask(() => { l.term.options.theme = theme(); });
  });
  createEffect(() => {
    const l = live();
    if (!l) return;
    l.term.options.fontSize = Math.round(13 * contentScale());
    l.measure();
  });

  const imageLease = () => inputScreen && !gone ? terminal.captureImage(inputScreen) : undefined;
  const pasteImage = async (lease: ReturnType<typeof imageLease>, source: "native" | File | undefined) => {
    setImagePasteError("");
    if (!lease || !source) { setImagePasteError(tr("Could not read the pasted image.")); return; }
    if (!lease.current()) return;
    try {
      const file = source === "native" ? await clipboardImage() : source;
      if (gone || !lease.current()) return;
      if (!file) { setImagePasteError(tr("Could not read the pasted image.")); return; }
      await lease.paste(await normalizeTerminalImage(file));
    } catch (error) {
      if (!gone && lease.current()) setImagePasteError(imagePasteFailure(error));
    }
  };

  // Qt's pasteText: the clipboard's text is cleaned by the store and goes
  // through xterm's own paste; xterm's default handler never sees the event.
  const onPaste = (event: ClipboardEvent) => {
    event.preventDefault();
    event.stopPropagation();
    try {
      const source = terminalPasteSource(event, platform);
      if (source.kind === "text") terminal.paste(source.text);
      else void pasteImage(imageLease(), source.kind === "native" ? "native" : source.image);
    } catch { setImagePasteError(tr("Could not read the pasted image.")); }
  };

  // Qt's copySelection and pasteClipboard: the selection exactly as shown,
  // and the clipboard's text through the same cleaned paste as a paste event.
  const copySelection = () => {
    const text = live()?.term.getSelection() ?? "";
    if (text) void copyVerbatim(text).catch((error) => toast(tr("Terminal"), tr("Could not copy: %1", String(error)), "error"));
  };
  // The clipboard is read off the UI thread: its text goes only to the attach
  // the menu opened on, never to a session the retained tab moved to since,
  // before the click or during the read (zerus-q4ayu).
  const pasteClipboard = (attach: number, lease: ReturnType<typeof imageLease>) => {
    if (!attach) return;
    // Only a delivered paste takes the focus: a refused one leaves it where the person moved it (zerus-mp3c9).
    void pasteText().catch((error) => {
      // GTK can report an image-only clipboard as unavailable text.
      if (platform === "linux" && lease) return "";
      throw error;
    }).then((text) => {
      if (!text && platform === "linux" && lease) {
        if (!gone && attach === terminal.generation() && lease.current()) void pasteImage(lease, "native");
      } else if (terminal.paste(text, attach)) live()?.term.focus();
    })
      .catch((error) => toast(tr("Terminal"), tr("Could not paste: %1", String(error)), "error"));
  };
  const onContextMenu = (event: MouseEvent) => {
    event.preventDefault();
    const term = live()?.term;
    if (!term) return;
    const attach = terminal.generation();
    const lease = imageLease();
    const items = terminalMenu({ selection: term.hasSelection(), mouseApp: term.modes.mouseTrackingMode !== "none", shift: event.shiftKey, on: platform },
      copySelection, () => pasteClipboard(attach, lease));
    if (items) setMenu({ x: event.clientX, y: event.clientY, items });
  };

  onMount(async () => {
    host.addEventListener("paste", onPaste, true);
    onCleanup(() => host.removeEventListener("paste", onPaste, true));
    const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit"), import("@xterm/xterm/css/xterm.css")]);
    if (gone) return;
    const css = getComputedStyle(document.documentElement);
    const term = new Terminal({ fontFamily: css.getPropertyValue("--z-font-mono"), fontSize: Math.round(13 * contentScale()), cursorBlink: true, scrollback: SCROLLBACK, theme: theme() });
    const fit: FitAddon = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    if (webgl) {
      try {
        const { WebglAddon } = await import("@xterm/addon-webgl");
        const gl = new WebglAddon();
        gl.onContextLoss(() => gl.dispose());
        term.loadAddon(gl);
      } catch { /* the DOM renderer stays */ }
    }
    if (gone) { term.dispose(); return; }
    const measure = () => {
      if (host.clientWidth <= 0 || host.clientHeight <= 0) return;
      if (isCodex()) {
        const fitted = fit.proposeDimensions();
        if (fitted && (fitted.cols < CODEX_MIN_COLS || fitted.rows < CODEX_MIN_ROWS)) {
          term.resize(Math.max(fitted.cols, CODEX_MIN_COLS), Math.max(fitted.rows, CODEX_MIN_ROWS));
          return;
        }
      }
      fit.fit();
    };
    measure();
    const screen: Screen = {
      write: (bytes, done) => term.write(bytes, done), paste: (text) => term.paste(text), reset: () => term.reset(), size: () => ({ cols: term.cols, rows: term.rows }),
      latest: () => screenShowsLatest(term),
    };
    // The copy key never reaches the agent (Qt's copyKey); paste keys arrive as onPaste.
    term.attachCustomKeyEventHandler(clipboardKeyHandler(platform, copySelection));
    term.onData((data) => terminal.input(encoder.encode(data), screen));
    term.onBinary((data) => terminal.input(Uint8Array.from(data, (c) => c.charCodeAt(0) & 255), screen));
    term.onResize(({ cols, rows }) => terminal.resized(cols, rows));
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    inputScreen = screen;
    teardown = () => { inputScreen = undefined; terminal.hide(); observer.disconnect(); term.dispose(); };
    setLive({ term, measure });
    terminal.show(screen);
    term.focus();
  });

  // zerus-wkj9l: Clear input, for text left in the agent's own composer. It
  // shows only for a recognized non-empty composer with nothing being sent,
  // and clears only after the person confirms the exact text.
  createEffect(() => {
    const s = selected();
    clearInput.follow(s?.key, composerTarget(s));
  });
  const reading = setInterval(() => { if (!document.hidden) void clearInput.refresh(); }, 2500);
  onCleanup(() => { clearInterval(reading); clearInput.follow(undefined); });
  const clearable = () => clearableText(clearInput.state(), selected(), composer.view(), clearInput.clearing());
  const recoverable = () => recoverableInput(clearInput.state(), selected(), composer.view(), clearInput.clearing());
  const [reviewing, setReviewing] = createSignal<{ key: string; pending: PendingInput; origin: HTMLElement }>();
  const confirmAcknowledgment = async (key: string, pending: PendingInput) => {
    setReviewing(undefined);
    const outcome = await clearInput.acknowledge(key, pending, recoverable);
    if (outcome?.status === "person-acknowledged-unknown") {
      toast(tr("Terminal"), tr("Previous input marked as handled. Delivery remains unconfirmed."));
    } else {
      toast(tr("Terminal"), tr("Input was not released. Check Terminal and review it again."), "error", outcome?.status === "unknown");
    }
  };
  const [confirming, setConfirming] = createSignal<{ key: string; text: string; origin: HTMLElement }>();
  const confirmClear = async (key: string, text: string) => {
    setConfirming(undefined);
    const outcome = await clearInput.clear(key, text, clearable);
    if (!outcome) {
      toast(tr("Terminal"), tr("Input not cleared: %1", tr("The input changed or a message is being sent.")), "error");
      return;
    }
    if (outcome.status === "cleared") toast(tr("Terminal"), tr("Input cleared."));
    else if (outcome.status === "failed") toast(tr("Terminal"), tr("Input not cleared: %1", outcome.error), "error");
    else toast(tr("Terminal"), tr("Clearing the input is not confirmed: %1 Check Terminal.", outcome.error), "error", true);
  };

  const connected = () => terminal.connected();
  // Qt's updateButtons tooltips; unavailable shows the reason.
  const reason = () => terminal.texts()?.reason ?? "";
  const available = () => !!terminal.texts()?.available;
  const openCode = () => selected()?.cmd === "opencode";
  const toggleTip = () => connected()
    ? openCode() ? tr("Disconnect terminal") : tr("Disconnect terminal. The session keeps running")
    : available() ? tr("Connect terminal") : reason();
  const reconnectTip = () => available()
    ? openCode() ? tr("Reconnect terminal") : tr("Reconnect terminal. The session keeps running")
    : reason();
  const status = () => {
    const text = terminal.status();
    if (text === OPENCODE_TERMINAL_CLOSED) return tr("Terminal closed. Select Connect to reopen.");
    if (text === "Terminal is no longer attached. Select Connect to reopen.") {
      return tr("Terminal is no longer attached. Select Connect to reopen.");
    }
    return text;
  };
  return (
    <div class="term-tab">
      <div class="term-bar">
        <span class="ell" title={status()}>{status()}</span>
        <span class="grow" />
        <Show when={recoverable()}>{(pending) => (
          <button class="icon-btn term-release-input" data-tip={tr("Release unconfirmed input")} aria-label={tr("Release unconfirmed input")}
            onClick={(event) => { const s = selected(); if (s) setReviewing({ key: s.key, pending: pending(), origin: event.currentTarget }); }}>
            <Icon name="check" size={15} />
          </button>
        )}</Show>
        <Show when={clearable()}>{(text) => (
          <button class="icon-btn term-clear-input" data-tip={tr("Clear input")} aria-label={tr("Clear input")}
            onClick={(event) => { const s = selected(); if (s) setConfirming({ key: s.key, text: text(), origin: event.currentTarget }); }}>
            <Icon name="eraser" size={15} />
          </button>
        )}</Show>
        <button class="icon-btn" data-tip={reconnectTip()} aria-label={tr("Reconnect terminal")} disabled={!terminal.ready()} onClick={() => { void terminal.reconnect(); }}>
          <Icon name="refresh-cw" size={15} />
        </button>
        <button class="icon-btn" data-tip={toggleTip()} aria-label={connected() ? tr("Disconnect terminal") : tr("Connect terminal")} disabled={!connected() && !terminal.ready()}
          onClick={() => { void terminal.toggle(); }}>
          <Icon name={connected() ? "unplug" : "plug"} size={15} />
        </button>
      </div>
      <Show when={imagePasteError()}>
        <div class="term-image-paste" role="status">
          <span>{imagePasteError()}</span>
          <button class="icon-btn small" aria-label={tr("Dismiss")} onClick={() => setImagePasteError("")}><Icon name="x" size={14} /></button>
        </div>
      </Show>
      <div class="term-host" classList={{ "term-host--codex": isCodex() }} data-shortcut-context="terminal" ref={host} onContextMenu={onContextMenu} />
      <Show when={confirming()}>{(item) => <ClearInputConfirm text={item().text} origin={item().origin}
        cancel={() => setConfirming(undefined)} confirm={() => void confirmClear(item().key, item().text)} />}</Show>
      <Show when={reviewing()}>{(item) => <InputAcknowledgmentConfirm origin={item().origin}
        cancel={() => setReviewing(undefined)} confirm={() => void confirmAcknowledgment(item().key, item().pending)} />}</Show>
    </div>
  );
}

/** A person decision about an unknown delivery, never an instruction to send it again. */
export function InputAcknowledgmentConfirm(props: { origin: HTMLElement; cancel(): void; confirm(): void }) {
  const origin = props.origin;
  let dialog!: HTMLDialogElement, cancel!: HTMLButtonElement;
  onMount(() => { dialog.showModal(); cancel.focus(); });
  onCleanup(() => {
    if (dialog.open) dialog.close();
    queueMicrotask(() => { if (origin.isConnected) origin.focus(); });
  });
  return <dialog ref={dialog} class="dlg" style={{ width: "520px" }} aria-labelledby="release-input-title"
    onCancel={(event) => { event.preventDefault(); props.cancel(); }} onClose={props.cancel}>
    <div class="dlg-head"><h2 id="release-input-title">{tr("Release unconfirmed input")}</h2></div>
    <div class="dlg-body"><div class="confirm-body">
      <p>{tr("The previous input may or may not have reached the agent. Nothing will be sent again. Only continue after checking Terminal.")}</p>
      <p>{tr("A later identical message can also remain unconfirmed; check Terminal before releasing it.")}</p>
    </div></div>
    <div class="dlg-foot"><span class="spacer" />
      <button type="button" class="btn solid-danger" onClick={props.confirm}>{tr("I checked Terminal: mark the previous input as handled")}</button>
      <button ref={cancel} type="button" class="btn primary" onClick={props.cancel}>{tr("Cancel")}</button>
    </div>
  </dialog>;
}

/** The exact text Clear input discards, confirmed before any key is sent. */
export function ClearInputConfirm(props: { text: string; origin: HTMLElement; cancel(): void; confirm(): void }) {
  // Read once: after the parent's <Show> unmounts this, its props are stale.
  const text = props.text, origin = props.origin;
  let dialog!: HTMLDialogElement, cancel!: HTMLButtonElement;
  onMount(() => { dialog.showModal(); cancel.focus(); });
  onCleanup(() => {
    if (dialog.open) dialog.close();
    queueMicrotask(() => { if (origin.isConnected) origin.focus(); });
  });
  return <dialog ref={dialog} class="dlg" style={{ width: "520px" }} aria-labelledby="clear-input-title"
    onCancel={(event) => { event.preventDefault(); props.cancel(); }} onClose={props.cancel}>
    <div class="dlg-head"><h2 id="clear-input-title">{tr("Clear input")}</h2></div>
    <div class="dlg-body"><div class="confirm-body">
      <p>{tr("Discard this text from the agent's input? It is not sent.")}</p>
      <pre class="clear-input-text">{text}</pre>
    </div></div>
    <div class="dlg-foot"><span class="spacer" />
      <button type="button" class="btn solid-danger" onClick={props.confirm}>{tr("Clear input")}</button>
      <button ref={cancel} type="button" class="btn primary" onClick={props.cancel}>{tr("Cancel")}</button>
    </div>
  </dialog>;
}
