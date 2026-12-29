import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, useContext } from "solid-js";
import { tr } from "../../i18n";
import { pageHidden } from "../../store/visibility";
import type { SessionVoice, VoiceClip } from "../../store/voice";
import { Icon } from "../lib/icons";
import { ChipPopover } from "./ChipPopover";
import { mediaTime, RecordingStrip } from "./RecordingStrip";
import { VideoRecording } from "./VideoRecording";
import { VoiceFeed } from "./voice-draft";

/** Draft players only exist while this composer's recording list is open.
 * Closing the list also releases the active player and its local media URL. */
export function RecordingList(props: { voice: SessionVoice; clips: VoiceClip[]; issue?: string }) {
  let anchor!: HTMLButtonElement;
  let closeButton: HTMLButtonElement | undefined;
  const [open, setOpen] = createSignal(false);
  const [expanded, setExpanded] = createSignal<string>();
  const feed = useContext(VoiceFeed);
  let listen: { id: string; seconds: number } | undefined;
  if (feed) onCleanup(feed.onReview((id, seconds) => {
    if (props.voice.shown()?.id !== id || !props.clips.some(c => c.id === id)) return;
    listen = { id, seconds };
    setOpen(true);
  }));
  const count = () => props.clips.length;
  const video = () => props.voice.shown()?.video_preview;
  const unavailable = () => {
    const current = props.voice.shown();
    return current?.recording || (current?.video_preview && !["preview","uncertain"].includes(current.state));
  };
  const title = () => video() ? tr("Video recording") : tr("Voice recordings");
  const label = () => count() === 1 ? tr("%n recording", 1) : tr("%n recordings", count());
  const duration = createMemo(() => mediaTime(video() ? props.voice.shown()?.duration_ms ?? 0 : props.clips.reduce((ms, c) => ms + c.duration_ms, 0)));
  const summary = () => tr("%1, %2", video() ? title() : label(), duration());
  const close = (focus = false) => {
    setOpen(false);
    listen = undefined;
    setExpanded(undefined);
    if (focus) anchor.focus({ preventScroll: true });
  };
  const toggle = () => {
    if (open()) return close();
    props.voice.stopCountdown();
    setOpen(true);
  };
  createEffect(on(createMemo(() => props.voice.shown()?.key), () => close(), { defer: true }));
  // The dialog normally restores focus to the trash button. If that row was
  // removed, keep keyboard navigation in the list without selecting Delete.
  createEffect(on(count, (size, previous) => {
    if (!open() || !size || previous === undefined || size >= previous) return;
    queueMicrotask(() => {
      if (closeButton?.isConnected && document.activeElement === document.body)
        closeButton.focus({ preventScroll: true });
    });
  }));
  // A new warning must not be hidden under the open list.
  createEffect(on(createMemo(() => props.issue), issue => { if (issue) close(); }, { defer: true }));
  createEffect(() => {
    const checking = props.voice.shown()?.clips?.[0]?.checking;
    if (pageHidden() || (unavailable() && !checking)) close();
  });

  return <>
    <button ref={anchor} type="button" class="tchip accent" classList={{ on:open(), "cmp-clips":!video(), "rec-slot":video(), "cmp-video-chip":video() }}
      disabled={unavailable()} aria-haspopup="dialog"
      aria-expanded={open()} aria-label={summary()} title={summary()} onClick={toggle}>
      <Show when={!video()} fallback={<><Icon name="play" size={14}/><span class="rec-label">{tr("Video")}</span><span class="tabular">{duration()}</span></>}>
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
          stroke-width="2" stroke-linecap="round" aria-hidden="true">
          <path d="M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4"/>
        </svg>
        <span class="tabular">{count()}</span>
      </Show>
    </button>
    <ChipPopover open={open()} anchor={anchor} fitComposer width={video() ? 292 : 456} keyboard
      suspendOutsideDismiss={props.voice.ask()?.kind === "discard"}
      label={title()} class="cmp-clip-pop" onClose={close}>
      <div class="att-head">
        <b>{title()}</b>
        <span class="dim tabular">{video() ? duration() : summary()}</span>
        <button ref={closeButton} type="button" class="icon-btn" aria-label={tr("Close")} onClick={() => close(true)}>
          <Icon name="x" size={15}/>
        </button>
      </div>
      <div class="cmp-recordings">
        <Show when={video() && props.voice.shown()?.id} keyed>{id =>
          <VideoRecording id={id} voice={props.voice}/>
        }</Show>
        <For each={props.clips.map(c => c.id)}>{(id, index) =>
          <RecordingStrip clip={props.clips.find(c => c.id === id)!} voice={props.voice}
            playAt={listen?.id === id ? listen.seconds : undefined}
            number={index() + 1} expanded={expanded() === id} onExpand={show => setExpanded(show ? id : undefined)}/>
        }</For>
      </div>
    </ChipPopover>
  </>;
}
