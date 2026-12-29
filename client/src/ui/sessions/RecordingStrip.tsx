import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { attachmentMedia, voicePreview } from "../../bridge";
import { tr } from "../../i18n";
import { mediaPlayback } from "../../store/mediaPlayback";
import type { SessionVoice, VoiceClip } from "../../store/voice";
import { pageHidden } from "../../store/visibility";
import { Icon } from "../lib/icons";
import type { cardTarget } from "./attachment-card";
import { recordingBlob } from "./voice-playback";

export const mediaTime = (ms: number) => {
  const s = Math.floor(Math.max(0, ms) / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};

/** 32×32 transcript toggle: a down arrow beside an "A", or a chevron when open. */
export function TranscriptButton(props: { open: boolean; onToggle: () => void }) {
  return (
    <button class="vm-tbtn" data-tip={props.open ? tr("Hide transcript") : tr("Show transcript")} aria-label={props.open ? tr("Hide transcript") : tr("Show transcript")}
      aria-expanded={props.open} onClick={props.onToggle}>
      <svg width="32" height="32" viewBox="0 0 32 32" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <Show when={props.open} fallback={<path d="M10 8V19M6 15L10 19L14 15M16 24L20.5 12L25 24M17.5 20H23.5" />}><path d="M10 19L16 13L22 19" /></Show>
      </svg>
    </button>
  );
}

export function Waveform(props: { values: number[] }) {
  const bars = () => (props.values.length === 64 ? props.values : []);
  const layer = (cls: string) => (
    <span class={`vp-bars ${cls}`}>
      <Show when={bars().length} fallback={<i class="flat" />}>
        <For each={bars()}>{(v) => <i style={{ height: `${Math.max(2, (27 * v) / 255)}px` }} />}</For>
      </Show>
    </span>
  );
  return <>{layer("rest")}{layer("played")}</>;
}

/** One player for both the editable recording and the attachment in history.
 * Only the selected recording is fetched, on demand, from its original owner. */
export function RecordingStrip(props: {
  clip: VoiceClip; voice?: SessionVoice; target?: ReturnType<typeof cardTarget>;
  number?: number; expanded?: boolean; onExpand?: (show: boolean) => void; playAt?: number; showCaption?: boolean;
}) {
  // Keep short notes readable in Activity. Longer or multi-clip messages
  // start compact, and a manual toggle always wins for this recording.
  const [localExpanded, setLocalExpanded] = createSignal<boolean>();
  const expanded = () => props.expanded ?? localExpanded() ?? (!!props.showCaption
    && props.clip.transcript.length <= 240 && props.clip.transcript.split("\n", 4).length <= 3);
  const setExpanded = (show: boolean) => props.onExpand ? props.onExpand(show) : setLocalExpanded(show);
  const [playing, setPlaying] = createSignal(false);
  const [loading, setLoading] = createSignal(false);
  const [position, setPosition] = createSignal(0);
  const [error, setError] = createSignal("");
  const shown = () => props.voice?.shown();
  const canPlay = () => props.voice ? shown()?.play_enabled && ["preview", "uncertain"].includes(shown()!.state) : !!props.target;
  let audio!: HTMLAudioElement, url = "";
  let claim: ReturnType<typeof mediaPlayback.take> | undefined;
  const clear = () => {
    claim?.release(); claim = undefined;
    if (url) {
      audio.pause(); audio.removeAttribute("src"); audio.load();
      URL.revokeObjectURL(url); url = "";
    }
    setPlaying(false); setLoading(false); setPosition(0);
  };
  onCleanup(clear);
  createEffect(on(createMemo(() => JSON.stringify([props.clip.id, props.target, props.voice?.stopPlayback()])), clear, { defer:true }));
  createEffect(() => { if (pageHidden()) clear(); });
  const play = async (seek?: number) => {
    if (loading() || !canPlay()) return;
    if (playing() && seek == null) { audio.pause(); return; }
    props.voice?.stopCountdown();
    if (!claim?.current()) claim = mediaPlayback.take(clear);
    const mine = claim;
    setError("");
    try {
      if (!url) {
        setLoading(true);
        const target = props.target;
        const bytes = target ? await attachmentMedia(target.computer, target.ref, false)
          : await voicePreview(props.voice!.owner, props.clip.id);
        if (!mine.current()) return;
        audio.src = url = URL.createObjectURL(recordingBlob(bytes, false));
      }
      if (seek != null) audio.currentTime = seek;
      await audio.play();
    } catch (failure) {
      if (mine.current()) { clear(); setError(tr("Could not play recording: %1", String(failure))); }
    } finally { if (mine.current()) setLoading(false); }
  };
  onMount(() => { if (props.playAt != null) void play(props.playAt); });
  const toggle = () => {
    props.voice?.stopCountdown();
    if (!props.clip.transcript) {
      if (!props.voice || shown()?.state !== "preview") return;
      setExpanded(true);
      void props.voice.input({kind:"transcribe", id:props.clip.id});
    } else setExpanded(!expanded());
  };
  const reveal = (text: HTMLElement) => {
    if (!props.voice) return;
    // Scroll the list, never the session or Activity.
    queueMicrotask(() => {
      const list = text.closest(".cmp-recordings");
      if (!text.isConnected || !list) return;
      const bounds = list.getBoundingClientRect(), row = text.parentElement!.getBoundingClientRect();
      list.scrollTop += Math.min(row.top - bounds.top, Math.max(0, row.bottom - bounds.bottom));
    });
  };
  return <div class="recording-strip" role={props.number ? "group" : undefined}
    aria-label={props.number ? tr("Recording %1", props.number) : undefined}>
    <div class="recording-line" style={{"--p":String(position()/Math.max(1,props.clip.duration_ms))}}>
      <Show when={props.number}><span class="clip-index tabular">{props.number}</span></Show>
      <button type="button" class="vp-btn" aria-label={tr("Play or pause voice message (%1)", mediaTime(props.clip.duration_ms))}
        aria-pressed={playing()} disabled={!canPlay() || loading()} aria-busy={loading()} onClick={() => void play()}>
        <svg width="32" height="32" viewBox="0 0 44 44" aria-hidden="true">
          <Show when={playing()} fallback={<path d="M16 11L33 22L16 33Z" />}>
            <rect x="14" y="12" width="6" height="20" rx="1"/><rect x="24" y="12" width="6" height="20" rx="1"/>
          </Show>
        </svg>
      </button>
      <button type="button" class="vp-wave" aria-label={tr("Seek")} disabled={!canPlay()} onClick={event => {
        const rect=event.currentTarget.getBoundingClientRect();
        const ratio=event.detail ? Math.min(1,Math.max(0,(event.clientX-rect.left)/rect.width)) : 0;
        void play(ratio*props.clip.duration_ms/1000);
      }}><Waveform values={props.clip.waveform}/></button>
      <span class="vp-caption tabular">{mediaTime(position() || props.clip.duration_ms)}</span>
      <Show when={props.clip.checking} fallback={<TranscriptButton open={expanded() && !!props.clip.transcript} onToggle={toggle}/>}>
        <span class="vm-tbtn" role="status" aria-label={tr("Transcribing…")}><Icon name="clock" size={16}/></span>
      </Show>
      <Show when={props.voice && shown()?.state !== "uncertain"}>
        <button type="button" class="icon-btn vm-trash" title={tr("Delete recording")} aria-label={tr("Delete recording")}
          disabled={!shown()?.discard_enabled} onClick={() => void props.voice?.input({kind:"discard_clip",id:props.clip.id})}>
          <Icon name="trash" size={16}/>
        </button>
      </Show>
    </div>
    <audio ref={audio} preload="none" onPlaying={() => setPlaying(true)} onPause={() => setPlaying(false)}
      onTimeUpdate={() => setPosition(audio.currentTime*1000)} onEnded={() => {setPlaying(false);setPosition(0);}} />
    <Show when={expanded() && props.clip.transcript}><p class="vm-text" ref={reveal} tabindex={props.voice ? 0 : undefined}>{props.clip.transcript}</p></Show>
    <Show when={error()}><p class="vm-error" role="alert">{error()}</p></Show>
  </div>;
}
