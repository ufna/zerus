import { TaskSession, ActivityTaskLink, ActivityTasks } from "./ActivityTasks";
import { MentionText, ActivityLink } from "./ActivityLink";
import { copyText, holdContextSelection, textMenu } from "./activity-menu";
import { createQueuedOriginalNavigation } from "./queued-original-navigation";
import { DeliveryHeader, OutboxActions, OutboxScope } from "./OutboxMessage";
import { earlierInputRefusal, EARLIER_INPUT_PENDING, sendErrorText } from "./send-error";
import { OwnMessageBody } from "./OwnMessageBody";
import { nativeRoute } from "./native-entry";
import { withoutHeld } from "./held-message";
import { tr } from "../../i18n";
import { motionReduced } from "../motion";
import { activityMotion } from "./activity-motion";
import { createActivityScroll } from "./activity-scroll";
import { activityReadingRows, createActivityAnchor } from "./activity-anchor";
import { linkedPosition, setLinkedPosition } from "../../store/linkedPosition";
import { exactActivityRow, activityAnchorSeq, activityNearestRow, activityPositionCursor, activityPositions, type ActivityPosition } from "./activity-position";
import { ACTIVITY_ESTIMATED_ROW_HEIGHT, ActivityHeights, activityMeasureWindow, activityOpeningWindow, activityOverscan, createActivityResize, syncActivityHeights } from "./activity-heights";
import { searchPreview, clearSearchPreview } from "../../store/searchSelection";
import { SearchHighlight } from "./SearchHighlight";
import { For, Show, batch, createContext, createEffect, createMemo, createSignal, createUniqueId, on, onCleanup, onMount, untrack, useContext, type JSX } from "solid-js";
import { convertFileSrc } from "@tauri-apps/api/core";
import { createImageHandoff } from "./attachment-image";
import { ImageFrame } from "./ImageFrame";
import { attachmentFetch, attachmentMedia, attachmentOpen, attachmentPin, attachmentUnpin, inTauri, voicePreview } from "../../bridge";
import { posterUrl, visiblePoster } from "./video-poster";
import { createVirtualizer, elementScroll, observeElementOffset, type Range } from "@tanstack/solid-virtual";
import { notify } from "../../store/actions";
import { previews, type PreviewGeneration } from "../../store/attachments";
import { mediaPlayback, retainedMediaId, setRetainedMediaId } from "../../store/mediaPlayback";
import { pageHidden } from "../../store/visibility";
import { computerOffline } from "../../store/catalog";
import { VoiceFeed, createVoiceFeed, voiceInsertion } from "./voice-draft";
import { voiceControls } from "./VoiceMessage";
import { recordingBlob } from "./voice-playback";
import { mediaTime, RecordingStrip, TranscriptButton, Waveform } from "./RecordingStrip";
import { forMessageCopy, splitRecordings } from "./composed-message";
import { cardTarget, createOpen, readCards, rowScope } from "./attachment-card";
import { createStore, reconcile } from "solid-js/store";
import { Icon } from "../lib/icons";
import { ToolRow, TOOL_OUTPUT, outputKey, type ProcessLinks } from "./ToolEvents";
import { processes, processViewKey, recordedProcess } from "../../store/processes";
import { processPanel } from "./process-panel";
import { toast } from "../../store/notices";
import { selected, contentScale, subagentOpen, setSubagentOpen, setMenu, setDetailTab, takeLatestRequest, type MenuEntry } from "../../store/ui";
import { activity, processesTarget } from "../../store/session";
import { catalog } from "../../store/catalog";
import { desktopService } from "../../store/desktopService";
import { flag, num, setSetting } from "../../store/settings";
import { seqOf, TAIL } from "../../store/activity";
import { shellSession, type ActivitySource, type AttachmentScope } from "../../store/activitySource";
import { composer, draftKey } from "../../store/composer";
import { terminal } from "../../store/terminal";
import type { ActivityEvent, LocalMessage } from "../../types";
import { animationFrames, createActivityEnd, newLocalSends } from "./activity-end";
import { replyVisible } from "../../store/viewedReply";
import { buildTranscript, createActivityProjections, foldsIntoKeepWarm, isDetailedActivityEvent } from "./transcript";
import { DELETE_TEXT, DELETE_TITLE, retryReason, routeInspect } from "./local-actions";
import { NOT_DELIVERED_HINT } from "./inbox-actions";
import { createInboxRemoveScope, InboxRemove, RemoveQueuedDialog, type InboxRemovePorts, type InboxRemoveScope } from "./InboxRemove";
import { emptyActivity } from "./activity-empty";
import { inspectionRouteActivity, refreshRouteActivity, routeActivityOf, routeSessionOf } from "../../store/questionRouteActivity";
import { markdownReady } from "./markdown";
import { ActivitySession, Body, HighlightQuery } from "./MarkdownBody";
import { AgentCards } from "./AgentAttachment";
import { recordedTasks, type RecordedTask } from "./genui";
import { MediaStrip, MediaViewerDialog } from "./MediaViewer";
import { messageSource } from "../../extensions/messaging";
import { processActivityReply } from "../../extensions/activity";
import { createToolHistory } from "../../extensions/activityHistory";
import { onMediaNotice, type MediaScope } from "../../store/media";
import { SearchContextMessage, SearchNavigation } from "./SearchNavigation";
import { searchHitItems, searchContext } from "./search-hit";
import { QuestionSlot } from "./lazy-slots";
import { questions } from "../../store/questions";
import { ActivityPending } from "./ActivityPending";
import { createOwnMessageNavigation, setOwnMessageNavigation } from "./own-message-navigation";

export { Body } from "./MarkdownBody";
import { activityAll, activityFlow, activityRange, measureActivityRows, activitySelectionIndexes, activitySelectionText, activityText, activityTexts, activityVirtualOffset, selectActivityAll, selectionCoversActivity } from "./activity-virtual";
import { captionText, statusOf } from "./SessionCard";
import { terminalWait } from "./types";
import type { ActivityItem, ItemAttachment, LocalItem, MediaMessage, OutboxItem, Session, TranscriptItem } from "./types";
import { lazyView } from "../lazy-view";
import { LazyBoundary } from "../lazy-boundary";
// The File reference dialog opens on demand, outside the entry chunk (zerus-ycycu).
const SessionFileDialog = lazyView(() => import("./SessionFileDialog"), (m) => m.SessionFileDialog);

// ---------------------------------------------------------------------------
// Reading column (ActivityWidth.h): 900 px at 100% content scale, 480–2400,
// scaled with the content scale, or the full pane. The transcript, queue,
// questions, banners and the composer all share it; Terminal, Processes and
// Native UI ignore it.

export const COLUMN = { min: 480, max: 2400, initial: 900, edge: 10 } as const;
const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
// The width is Settings > Appearance > Activity width (workspace/activityWidth,
// workspace/activityFullWidth): a drag shows it live and stores it once, when
// the pointer lets go. Choosing a skin applies its activity-column variant
// (skin/runtime.ts chooseSkin).
const [dragColumn, setDragColumn] = createSignal<number | undefined>();
const columnWidth = () => dragColumn() ?? clamp(Math.round(num("workspace/activityWidth")), COLUMN.min, COLUMN.max);
const fullWidth = () => flag("workspace/activityFullWidth");
const setFullWidth = (full: boolean) => { if (full !== fullWidth()) void setSetting("workspace/activityFullWidth", full); };
const activityDetailsKey = "workspace/activityDetailedOutput";
export const activityDetails = () => flag(activityDetailsKey);
export const setActivityDetails = (enabled: boolean) => { void setSetting(activityDetailsKey, enabled); };
export { columnWidth, fullWidth };

/** Stores a width once, and only when it differs from the stored one. */
function storeColumn(width: number) {
  setDragColumn(undefined);
  const next = clamp(Math.round(width), COLUMN.min, COLUMN.max);
  if (next !== clamp(Math.round(num("workspace/activityWidth")), COLUMN.min, COLUMN.max)) void setSetting("workspace/activityWidth", next);
}
/** Shows a width while Settings' slider moves, or the stored one again (undefined). */
export function previewColumn(width: number | undefined) {
  setDragColumn(width === undefined ? undefined : clamp(Math.round(width), COLUMN.min, COLUMN.max));
}
/** Double-click on an edge or Reset Activity width: the default, centered. */
export function resetColumn() { storeColumn(COLUMN.initial); setFullWidth(false); }

/** CSS variables for everything that shares the column (set on the Activity tab body). */
export const columnStyle = () => ({
  "--content-scale": String(contentScale()),
  "--col": fullWidth() ? "100%" : `${Math.round(columnWidth() * contentScale())}px`,
});

/** Full-width Activity (checkable) and Reset Activity width (disabled at the default). */
export function columnMenuItems(): MenuEntry[] {
  const atDefault = !fullWidth() && columnWidth() === COLUMN.initial;
  return [
    { label: tr("Full-width Activity"), checked: fullWidth(), action: () => setFullWidth(!fullWidth()) },
    { label: tr("Reset Activity width"), icon: "rotate-ccw", disabled: atDefault, action: atDefault ? undefined : resetColumn },
  ];
}

/** A 10 px column edge in the transcript margin; both edges move together. */
function ColumnEdge(props: { right?: boolean }) {
  const [dragging, setDragging] = createSignal(false);
  // A drag cut off (capture lost, the edge unmounted) leaves the stored width.
  const endDrag = () => { if (dragging()) { setDragging(false); setDragColumn(undefined); } };
  onCleanup(endDrag);
  let origin = 0, start = 0, widest = 0, narrowest = 0;
  const measure = (el: HTMLElement) => {
    const scroller = el.closest(".act-scroll") as HTMLElement;
    start = el.parentElement!.getBoundingClientRect().width;
    // Its edges stay within the pane; the width keeps a readable minimum.
    widest = scroller.clientWidth - 2 * COLUMN.edge;
    narrowest = Math.min(widest, COLUMN.min * contentScale());
  };
  const width = (distance: number) => clamp(start + 2 * distance, narrowest, widest) / contentScale();
  return (
    <div class="col-edge" classList={{ right: props.right, dragging: dragging() }} role="separator" aria-orientation="vertical" tabindex="0"
      aria-label={tr("Activity width")} aria-valuemin={COLUMN.min} aria-valuemax={COLUMN.max} aria-valuenow={columnWidth()}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        origin = e.clientX;
        measure(el);
        setDragging(true);
      }}
      onPointerMove={(e) => { if (dragging()) setDragColumn(clamp(Math.round(width(props.right ? e.clientX - origin : origin - e.clientX)), COLUMN.min, COLUMN.max)); }}
      onPointerUp={(e) => {
        e.currentTarget.releasePointerCapture(e.pointerId);
        if (!dragging()) return;
        setDragging(false);
        // A click without movement stores nothing.
        const moved = dragColumn();
        if (moved === undefined) return;
        storeColumn(moved);
        setFullWidth(false);
      }}
      onPointerCancel={endDrag}
      onLostPointerCapture={endDrag}
      onDblClick={resetColumn}
      onKeyDown={(e) => {
        const step = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
        if (!step) return;
        e.preventDefault();
        measure(e.currentTarget);
        storeColumn(width((props.right ? step : -step) * 20));
        setFullWidth(false);
      }}
      onContextMenu={(e) => { e.preventDefault(); e.stopPropagation(); setMenu({ x: e.clientX, y: e.clientY, items: columnMenuItems() }); }}
    />
  );
}

/** The text browser's menu and Activity preferences. */
function activityMenu(e: MouseEvent & { currentTarget: HTMLDivElement }) {
  if ((e.target as HTMLElement).closest("button, a, input, textarea, .col-edge")) return;
  textMenu(e, [
    { label: tr("Detailed output"), checked: activityDetails(), action: () => setActivityDetails(!activityDetails()) },
    ...columnMenuItems(),
  ]);
}

// ---------------------------------------------------------------------------
// Transcript

const ActivityLayoutHeld = createContext<() => boolean>(() => false);

/** Keep disclosure geometry while a gesture or persistent selection owns
 * layout. In particular, shrinking offscreen content would clamp WebKit's
 * scrollTop even without an application scroll write (zerus-5wmh.85). */
function layoutDisclosure(expanded: () => boolean | undefined = () => undefined, onExpanded?: (open: boolean) => void) {
  const held = useContext(ActivityLayoutHeld);
  const [wanted, setWanted] = createSignal(false);
  const open = createMemo((previous: boolean) => held() ? previous : expanded() ?? wanted(), false);
  const toggle = () => {
    const next = !open();
    setWanted(next);
    onExpanded?.(next);
  };
  return [open, toggle] as const;
}

// ---------------------------------------------------------------------------
// Voice and round-video messages (ActivityView.cpp:978-1025, VoicePlayerImage.h)

// A media file that cannot be opened, or that loads from a peer, is told in a toast.
onMediaNotice((text) => toast(tr("Media"), text, "info", false));

/** Where the Activity's session resolves the media its agent names. */
function useMediaScope(): () => MediaScope | undefined {
  const session = useContext(ActivitySession);
  return () => {
    const current = session?.();
    return current ? { sessionKey: current.key, catalogKey: current.catalogKey, previewMiB: current.computer ? num("downloads/previewMiB") : undefined, computer: current.computer, cwd: current.cwdPath || current.cwdCanonical || "", machine: current.machine } : undefined;
  };
}

/** Optional additions to this reply, recomputed on edits and extension changes. */
function ReplyAdditions(props: { text: string; source?: symbol }) {
  const scope = useMediaScope();
  const row = Symbol();
  let revision = 0;
  const refs = createMemo(() => {
    const source = props.source;
    return source ? processActivityReply({ identity: { source, row, revision: ++revision }, text: props.text }).media : [];
  }, [], {
    equals: (a, b) => a.length === b.length && a.every((href, i) => href === b[i]),
  });
  return <Show when={refs().length}><MediaStrip scope={scope()} refs={refs()} /></Show>;
}

/** The pictures a tool group worked with, under the group. */
function ToolMedia(props: { item: ActivityItem; source?: symbol }) {
  const scope = useMediaScope();
  const history = createToolHistory(() => props.source, () => props.item.events, () => !!props.item.excerpt);
  return <Show when={history()?.media.length}><MediaStrip scope={scope()} refs={history()!.media} quiet /></Show>;
}

function MediaCard(props: { item: MediaMessage; embedded?: boolean; scope?: AttachmentScope; sourceId?: string; postersEnabled?: boolean; expanded?: boolean; onExpanded?: (open: boolean) => void }) {
  const it = props.item;
  const feed = useContext(VoiceFeed);
  const video = it.media === "video";
  const controls = voiceControls(it, {
    canPlay: () => !!(target() || localPreview()) && !loading(),
    playing: () => isPlaying(),
    play: () => { if (isPlaying()) pause(); else void play(); },
    expanded: () => transcript(), toggle: () => toggleTranscript(),
  });
  const localPreview = () => controls.shown()?.play_enabled && ["preview","uncertain"].includes(controls.shown()?.state ?? "")
    ? controls.driver() : undefined;
  const [transcript, toggleTranscript] = layoutDisclosure(() => props.expanded, props.onExpanded);
  const held = useContext(ActivityLayoutHeld);
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(it.durationMs);
  const [isPlaying, setPlaying] = createSignal(false);
  const [loading, setLoading] = createSignal(false);
  const [url, setUrl] = createSignal("");
  const [poster, setPoster] = createSignal("");
  let posterCard: HTMLButtonElement | undefined;
  let posterGate: ReturnType<typeof visiblePoster> | undefined;
  onMount(() => {
    const source = props.sourceId;
    if (!video || !source || !it.posterMessageId || !posterCard || !inTauri()) return;
    const url = posterUrl(source, it.posterMessageId);
    if (url) { posterGate = visiblePoster(posterCard, url, setPoster); posterGate.setEnabled(!!props.postersEnabled); }
  });
  createEffect(() => { const enabled = !!props.postersEnabled; posterGate?.setEnabled(enabled); });
  onCleanup(() => posterGate?.dispose());
  const [error, setError] = createSignal("");
  const visibleError = createMemo((previous: string) => held() ? previous : error() || (it.state === "failed" || it.state === "uncertain" ? "" : it.error || ""), "");
  const target = createMemo(() => it.file ? cardTarget(it.file, props.scope) : undefined,
    undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  let player: HTMLMediaElement | undefined, objectUrl = "";
  let claim: ReturnType<typeof mediaPlayback.take> | undefined;
  let pendingSeek: number | undefined;
  const clear = () => {
    if (claim?.current() && retainedMediaId() === it.id) setRetainedMediaId(undefined);
    claim?.release(); claim = undefined;
    player?.pause(); setPlaying(false); setLoading(false);
    if (player) { player.removeAttribute("src"); player.load(); }
    if (objectUrl) URL.revokeObjectURL(objectUrl);
    objectUrl = ""; pendingSeek = undefined; setUrl(""); setPosition(0);
  };
  createEffect(on(target, (next, previous) => {
    // The local draft hands its own UUID to the native receipt. An in-progress
    // player can keep its bytes when only the backing store changes.
    if (!previous && next && objectUrl && it.id === "v" + next.ref.request_id) return;
    clear(); setPosition(0); setDuration(it.durationMs); setError("");
  }));
  createEffect(() => { if (pageHidden()) clear(); });
  createEffect(on(() => controls.driver()?.stopPlayback(), (stopped, previous) => {
    if (previous != null && stopped != null && stopped !== previous) clear();
  }));
  onCleanup(clear);
  const ratio = () => duration() > 0 ? clamp(position() / duration(), 0, 1) : 0;
  const play = async (seekTo?: number) => {
    const current = target();
    const preview = localPreview(), draftId = it.draftId;
    if ((!current && !(preview && draftId)) || loading()) return;
    // Listening stops auto-send. The row will leave Activity, so playback
    // belongs to the saved recording's player in the editor.
    if (!current && preview && draftId && feed?.listen(preview, draftId, (seekTo ?? 0) / 1000)) return;
    preview?.stopCountdown();
    if (!claim?.current()) claim = mediaPlayback.take(clear, () => { if (loading()) clear(); else player?.pause(); });
    const mine = claim;
    setRetainedMediaId(it.id);
    if (seekTo !== undefined) { pendingSeek = seekTo; setPosition(seekTo); }
    setError("");
    try {
      if (!objectUrl) {
        setLoading(true);
        const bytes = current ? await attachmentMedia(current.computer, current.ref, video)
          : await voicePreview(preview!.owner, draftId!);
        if (!mine.current() || target() !== current) return;
        objectUrl = URL.createObjectURL(recordingBlob(bytes, video));
        setUrl(objectUrl);
      }
      await Promise.resolve();
      if (mine.current() && target() === current && player) await player.play();
    } catch (failure) { if (mine.current()) { setError(tr("Could not play recording: %1", String(failure))); setPlaying(false); if (retainedMediaId() === it.id) setRetainedMediaId(undefined); } }
    finally { if (mine.current()) setLoading(false); }
  };
  const pause = () => { player?.pause(); setPlaying(false); };
  const loaded = (event: Event) => {
    if (!claim?.current() || !objectUrl) return;
    const media = event.currentTarget as HTMLMediaElement;
    if (Number.isFinite(media.duration) && media.duration > 0) setDuration(Math.round(media.duration * 1000));
    if (pendingSeek !== undefined) { media.currentTime = Math.min(pendingSeek, duration()) / 1000; pendingSeek = undefined; }
  };
  const moved = (event: Event) => { if (claim?.current() && objectUrl) setPosition(Math.round((event.currentTarget as HTMLMediaElement).currentTime * 1000)); };
  const failed = (event: Event) => {
    if (!claim?.current() || !objectUrl) return;
    setPlaying(false); setLoading(false);
    if (retainedMediaId() === it.id) setRetainedMediaId(undefined);
    setError(tr("Could not play recording: %1", (event.currentTarget as HTMLMediaElement).error?.message || tr("Recording is unavailable.")));
  };
  const seek = (e: MouseEvent) => {
    if ((!target() && !localPreview()) || !duration()) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const next = Math.round(clamp((e.clientX - r.left) / r.width, 0, 1) * duration());
    if (objectUrl && player && claim?.current()) { localPreview()?.stopCountdown(); player.currentTime = next / 1000; setPosition(next); }
    else void play(next);
  };
  const body = () => <>
      <Show when={video} fallback={
        <div class="vm-row">
          <div class="vp" style={{ "--p": String(ratio()) }}>
            <button class="vp-btn" aria-label={tr("Play or pause voice message (%1)", mediaTime(duration()))} aria-pressed={isPlaying()}
              disabled={(!target() && !localPreview()) || loading()} title={!target() && !localPreview() ? tr("Recording is unavailable.") : undefined} aria-busy={loading()} onClick={() => { if (isPlaying()) pause(); else void play(); }}>
              <svg width="44" height="44" viewBox="0 0 44 44" aria-hidden="true">
                <Show when={isPlaying()} fallback={<path d="M17 12L31 22L17 32Z" />}>
                  <rect x="15" y="13" width="5" height="18" rx="1" /><rect x="24" y="13" width="5" height="18" rx="1" />
                </Show>
              </svg>
            </button>
            <div class="vp-side">
              <div class="vp-wave" role="slider" tabindex="-1" aria-label={tr("Seek")} aria-valuemin={0} aria-valuemax={duration()} aria-valuenow={position()} onClick={seek}>
                <Waveform values={it.waveform} />
              </div>
              <span class="vp-caption tabular"><span>{mediaTime(position())} / </span>{mediaTime(duration())}</span>
            </div>
          </div>
          <Show when={it.transcript && !controls.action()}><TranscriptButton open={transcript()} onToggle={toggleTranscript} /></Show>
          {controls.primary()}
        </div>
      }>
        {/* The round video plays in place: click plays or pauses; a ring shows progress. */}
        <div class="vm-row video">
          <button ref={posterCard} class="vm-poster" classList={{ playing: isPlaying(), started: position() > 0 && position() < duration() }}
            style={{ "--p": String(ratio()) }} aria-pressed={isPlaying()}
            aria-label={isPlaying() ? tr("Pause video message (%1)", mediaTime(duration())) : tr("Play video message (%1)", mediaTime(duration()))} disabled={(!target() && !localPreview()) || loading()} title={!target() && !localPreview() ? tr("Recording is unavailable.") : undefined} aria-busy={loading()} onClick={() => { if (isPlaying()) pause(); else void play(); }}>
            <span class="vm-frames" classList={{ real: !!poster() || isPlaying() }} aria-hidden="true">
              <Show when={poster() && !isPlaying()}><img src={poster()} alt="" /></Show>
              <Show when={url()}><video ref={(el) => { player = el; }} src={url()} playsinline preload="metadata" style={{ position: "absolute", inset: "0", opacity: isPlaying() ? 1 : 0 }}
                onLoadedMetadata={loaded} onTimeUpdate={moved} onPlaying={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => setPlaying(false)} onError={failed} /></Show>
            </span>
            <svg class="vm-ring" viewBox="0 0 200 200" aria-hidden="true">
              <circle class="vm-ring-track" cx="100" cy="100" r="97" pathLength="100" />
              <circle class="vm-ring-done" cx="100" cy="100" r="97" pathLength="100" style={{ "stroke-dashoffset": String(100 - 100 * ratio()) }} />
            </svg>
            <span class="vm-play" aria-hidden="true">
              <svg width="48" height="48" viewBox="0 0 48 48">
                <Show when={isPlaying()} fallback={<path d="M18 12L36 24L18 36Z" />}><rect x="15" y="13" width="6" height="22" rx="1.5" /><rect x="27" y="13" width="6" height="22" rx="1.5" /></Show>
              </svg>
            </span>
            <span class="vm-time tabular">{position() > 0 ? `${mediaTime(position())} / ` : ""}{mediaTime(duration())}</span>
          </button>
          <Show when={it.transcript}><TranscriptButton open={transcript()} onToggle={toggleTranscript} /></Show>
        </div>
      </Show>
      <Show when={transcript() && it.transcript}><p class="vm-text">{it.transcript}</p></Show>
      <Show when={!video}><audio ref={(el) => { player = el; }} src={url() || undefined} preload="none"
        onLoadedMetadata={loaded} onTimeUpdate={moved} onPlaying={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => setPlaying(false)} onError={failed} /></Show>
      {controls.dialog()}
      <Show when={visibleError()}><p class="vm-error">{visibleError()}</p></Show>
  </>;
  if (props.embedded) return body();
  return (
    <article class="act-msg k-user media" id={`item-${it.id}`} classList={{ inherited: !!it.inherited }}>
      <header>
        <b>{video ? tr("You (video)") : tr("You (voice)")}</b>
        <span class="act-time">{it.at}</span>
        {controls.head()}
      </header>
      {body()}
    </article>
  );
}

const openAttachment = createOpen({
  open: (computer, file) => attachmentOpen(computer, file),
  notify: (tone, text, sticky, key) => { notify(tone, text, sticky, key); },
});

/**
 * A message's file as Qt's card shows it (ActivityView.cpp:759-782): an
 * image's thumbnail, the caption, its size and Open →. A file the message
 * saved no reference to only names itself.
 */
function AttachmentCard(props: { file: ItemAttachment; scope?: AttachmentScope }) {
  const target = createMemo(() => cardTarget(props.file, props.scope), undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const isImage = createMemo(() => props.file.image);
  const localPath = () => isImage() ? props.file.preview_path : undefined;
  const [replacement, setReplacement] = createSignal<{
    target: ReturnType<typeof cardTarget>; path: string; generation: PreviewGeneration;
  }>();
  const receiptGeneration = createMemo(() => {
    const scoped = replacement(), current = target();
    return scoped && (scoped.target === current || (!scoped.target && localPath() === scoped.path))
      ? scoped.generation : undefined;
  });
  const handoff = createImageHandoff();
  const cardIdentity = () => ({
    request: props.file.request_id,
    index: props.file.index,
    name: props.file.name,
    mime: props.file.mime,
    meta: props.file.meta,
    preview: localPath(),
    target: target(),
  });
  let lastLocalPath: string | undefined;
  createEffect(on(cardIdentity, (now, previous) => {
    const localChanged = !!previous && !!now.preview && now.preview !== lastLocalPath;
    if (now.preview) lastLocalPath = now.preview;
    let reset = false;
    if (previous) {
      const sameMetadata = now.name === previous.name && now.mime === previous.mime && now.meta === previous.meta;
      const sameSlot = now.index === previous.index
        || (previous.index < 0 && now.index >= 0) || (previous.index >= 0 && now.index < 0);
      const bindingOnly = sameMetadata && sameSlot && now.request !== previous.request
        && (!now.request || !previous.request)
        && Boolean(now.target) !== Boolean(previous.target);
      const sameTarget = now.target === previous.target;
      reset = localChanged || !sameMetadata || (!bindingOnly && (!sameSlot || now.request !== previous.request || !sameTarget));
    }
    if (reset) handoff.reset();
    if (localChanged && now.preview) {
      // Another view can still be using the old read for the same receipt.
      // The native result must match this local copy's content-addressed path.
      setReplacement({ target: now.target, path: now.preview,
        generation: { id: createUniqueId(), digest: now.preview.split("/")[1] } });
    } else if (previous && now.target !== previous.target) {
      const scoped = replacement();
      // Bind an unbound replacement only while its exact local source is still shown.
      setReplacement(scoped && !scoped.target && now.target && now.preview === scoped.path
        ? { ...scoped, target: now.target } : undefined);
    }
    if (now.preview && (reset || now.preview !== previous?.preview)) handoff.local(convertFileSrc(now.preview, "zerus-file"));
  }));
  // The thumbnail reads its file while the card shows (ActivityView.cpp:2126-2131).
  createEffect(on([target, isImage, receiptGeneration], ([now, image, generation]) => {
    if (!now || !image) return;
    previews.show(now.computer, now.ref, generation);
    onCleanup(() => previews.hide(now.computer, now.ref, generation));
  }));
  createEffect(on(localPath, (path) => {
    if (!path) return;
    // Retain the immutable local copy while this row shows it.
    attachmentPin(path);
    onCleanup(() => attachmentUnpin(path));
  }));
  const remote = () => {
    const now = target();
    return now && isImage() ? previews.state(now.computer, now.ref, receiptGeneration()) : undefined;
  };
  createEffect(on([target, remote], ([, state]) => {
    handoff.remote(state?.kind === "ready" ? state.url : undefined);
  }));
  const loading = () => !!handoff.url() || (!!localPath() && !handoff.localSource())
    || (!!target() && remote()?.kind !== "failed");
  const thumbnailError = (url: string, image: HTMLImageElement) => {
    if (!handoff.broken(url, () => image.isConnected)) return;
    const now = target(), state = remote();
    if (now && state?.kind === "ready" && state.url === url) previews.failed(now.computer, now.ref, receiptGeneration());
  };
  const image = (source: string) => <img src={source}
    style={{ display: handoff.visible() === source ? undefined : "none" }} alt=""
    onLoad={(event) => handoff.loaded(source, () => event.currentTarget.isConnected)}
    onError={(event) => thumbnailError(source, event.currentTarget)} />;
  return <button type="button" class="att-card" aria-disabled={!target()} tabindex={target() ? 0 : -1}
    title={target() ? props.file.caption : tr("Attachment: %1", props.file.name)} onClick={() => { const now=target(); if(now) void openAttachment(now.computer,now.ref); }}>
    <Show when={props.file.image}>
      <ImageFrame ready={!!handoff.visible()} loading={loading()}>
        <Show when={handoff.localSource()} keyed>{(source) => image(source)}</Show>
        <Show when={handoff.remoteSource()} keyed>{(source) => image(source.url)}</Show>
      </ImageFrame>
    </Show>
    <span class="att-caption">{props.file.caption}</span>
    <span class="dim">{props.file.meta}</span>
    {/* "inherit", never "visible": a row inside the column that is still
        hidden while it is placed must stay hidden (zerus-ig5q). */}
    <span class="att-open" style={{ visibility: target() ? "inherit" : "hidden" }}>{tr("Open →")}</span>
  </button>;
}

// ---------------------------------------------------------------------------
// Local message rows: Retry, Check Terminal (or native UI) and Delete
// (ActivityView.cpp:1059-1068, SessionsWindow.cpp messageAction 4470-4527).

/** The row whose Delete waits for its confirmation, and its Delete button, which the focus returns to on Cancel. */
const [deleting, setDeleting] = createSignal<{ local: LocalItem; handle: number; from: HTMLElement }>();

function localActionCurrent(local: LocalItem, handle: number | undefined) {
  const view = composer.view(), target = local.terminalTarget;
  if (handle === undefined || view?.handle !== handle) return false;
  if (!target) return true;
  const row = selected();
  return !!row && !!target.run && activity.target()?.id === row.key && !subagentOpen()
    && row.runId === target.run && (row.conversationId ?? "") === target.conversation
    && localRows(activity, row).some(message => message.id === local.id
      && message.source === "zerus_terminal_status" && message.status === "error");
}

function LocalActions(props: { local: LocalItem }) {
  // Retry stays focusable while off and says why (Rust refuses it while the composer is busy).
  const reason = (action: LocalItem["actions"][number]) => (action === "retry" ? retryReason(composer.view(), composer.operationLocked()) : "");
  const handle = composer.view()?.handle;
  const current = () => localActionCurrent(props.local, handle);
  const run = (action: LocalItem["actions"][number], from: HTMLElement) => {
    const local = props.local;
    if (handle === undefined || !current() || reason(action)) return;
    if (action === "retry") void composer.localRetry(local.id);
    else if (action === "delete") setDeleting({ local, handle, from });
    else {
      const showNativeUi = nativeRoute(selected());
      const followed = activity.target();
      void composer.localInspect(local.id).then((routed) => {
        if (!localActionCurrent(local, handle)) return;
        if (routed?.kind === "activity") {
          if (activity.refresh(followed, routed.run_id, routed.conversation_id)) {
            notify("info", tr("Refreshing Activity. Check the recorded messages before retrying."));
          }
          return;
        }
        routeInspect(routed, {
          showNativeUi,
          showTerminal: () => { terminal.opened(); setDetailTab("terminal"); },
          notify: (tone, text) => { notify(tone, text); },
        });
      });
    }
  };
  const label = (action: LocalItem["actions"][number]) => (action === "retry"
    ? (earlierInputRefusal(props.local.error) ? tr("Retry this message") : tr("Retry"))
    : action === "delete" ? tr("Delete") : props.local.inspectLabel);
  return (
    <Show when={current()}>
      <div class="act-local-actions">
        <For each={props.local.actions}>{(action) => (
          <button type="button" class="btn small" aria-disabled={reason(action) ? "true" : undefined} title={reason(action) || undefined}
            onClick={(e) => run(action, e.currentTarget)}>{label(action)}</button>
        )}</For>
      </div>
    </Show>
  );
}

/** "Delete message?": Cancel has the focus and is the default; Escape is Cancel. */
function LocalDeleteDialog() {
  let el: HTMLDialogElement | undefined;
  createEffect(() => {
    if (!el) return;
    const original = deleting();
    if (!original || !localActionCurrent(original.local, original.handle)) {
      if (original) setDeleting(undefined);
      if (el.open) el.close();
      return;
    }
    if (!el.open) el.showModal();
    queueMicrotask(() => el?.querySelector<HTMLElement>("[data-initial]")?.focus());
  });
  /** Cancel: the focus returns to the row's Delete. */
  const cancel = () => {
    const from = deleting()?.from;
    setDeleting(undefined);
    if (from?.isConnected) from.focus();
  };
  /** Delete: the row goes, and the focus moves to the transcript. */
  const confirm = () => {
    const original = deleting();
    setDeleting(undefined);
    if (original && localActionCurrent(original.local, original.handle)) void composer.localDelete(original.local.id);
    focusTranscript();
  };
  return (
    <dialog class="dlg" ref={el} role="alertdialog" aria-labelledby="local-delete-title" aria-describedby="local-delete-body" style={{ width: "440px" }}
      onCancel={(e) => { e.preventDefault(); cancel(); }} onClose={() => { if (!el?.open && deleting()) cancel(); }}>
      <div class="dlg-head"><Icon name="trash" size={18} class="danger" /><h2 id="local-delete-title">{tr(DELETE_TITLE)}</h2></div>
      <div class="dlg-body"><div class="confirm-body" id="local-delete-body">{tr(DELETE_TEXT)}</div></div>
      <div class="dlg-foot">
        <span class="spacer" />
        <button type="button" class="btn solid-danger" onClick={confirm}>{tr("Delete")}</button>
        <button type="button" class="btn primary" data-initial onClick={cancel}>{tr("Cancel")}</button>
      </div>
    </dialog>
  );
}

/** The open Activity's Remove (zerus-5i2e5): its review lives and ends with that Activity. */
const InboxScope = createContext<InboxRemoveScope>();
const noTasks = new Map<string, RecordedTask>();
const RecordedTasks = createContext<() => ReadonlyMap<string, RecordedTask>>(() => noTasks);

/** Remove for a not-delivered OpenCode message: the composer's view and its Rust command (zerus-5wmh.13.6). */
const inboxPorts: InboxRemovePorts = {
  view: () => composer.view(),
  remove: (handle, run, conversation, messageId) => composer.inboxRemove(handle, run, conversation, messageId),
  notify: (tone, text, sticky) => { notify(tone, text, sticky); },
  done: () => { focusTranscript(); },
};

/** The native queue shares the outgoing Markdown/attachment renderer and its
 * guarded file-reference context, without adding sent/delivery actions. */
export function OutgoingMessage(props: { item: ActivityItem; scope?: AttachmentScope; session?: Session }) {
  return <ActivitySession.Provider value={() => props.session}><ItemBody item={props.item} scope={props.scope} /></ActivitySession.Provider>;
}

function ItemBody(props: { item: ActivityItem; scope?: AttachmentScope }) {
  const tasks = useContext(RecordedTasks);
  const composed = createMemo(() => splitRecordings(props.item));
  const it = () => composed()?.item ?? props.item;
  const inboxScope = useContext(InboxScope);
  const query = useContext(HighlightQuery);
  return (
    <div class="act-body">
      <Show when={!it().outbox || it().outbox?.text !== undefined}
        fallback={<p class="wrap-pre act-outbox-preview">{it().body || tr("Message with files")}</p>}>
        <Show when={it().kind === "user" || it().kind === "receipt"} fallback={<Show when={it().kind === "system" && it().mentions && it().tone && !it().mentionsInHeader}
          fallback={<Show when={it().kind === "agent"} fallback={<Body text={it().body ?? ""} />}>
            <AgentCards.Provider value={() => it().inherited ? noTasks : tasks()}><Body text={it().body ?? ""} /></AgentCards.Provider>
          </Show>}>
          <div class="act-notice-text"><MentionText text={it().body ?? ""} links={it().mentions} query={query()} /></div>
        </Show>}>
          {/* A Codex question reply reads as Question and Your answer blocks (ActivityView.cpp:347-363). */}
          <Show when={it().replies?.length} fallback={<OwnMessageBody
            text={it().body || (it().outbox ? tr("Message with files") : "")}
            truncated={it().bodyTruncated} initiallyExpanded={!!it().outbox} />}>
            <For each={it().replies}>{(r) => (
              <div class="act-reply">
                <div class="act-reply-q">{tr("Question")}</div>
                <p class="wrap-pre">{r.question}</p>
                <div class="act-reply-a"><b>{tr("Your answer")}</b><p class="wrap-pre">{r.answer}</p></div>
              </div>
            )}</For>
          </Show>
        </Show>
      </Show>
      <Show when={it().local?.error}><p class="act-error" data-uncertain={it().local?.uncertain || undefined}>{
        !it().local!.uncertain && earlierInputRefusal(it().local!.error)
          ? composer.view()?.previous_message_pending === true ? tr(EARLIER_INPUT_PENDING)
            : tr("The agent had not confirmed the earlier message.")
          : sendErrorText(it().local!.error)
      }</p></Show>
      <Show when={it().code}><pre class="act-code mono">{it().code}</pre></Show>
      <Show when={it().attachments}>
        <div class="act-attachments" classList={{ "act-outbox-files": !!it().outbox }}>
          <For each={it().attachments?.map((_, index) => index)}>{(index) => (
            // Metadata arriving through the receipt must not replace the card's DOM node.
            // AttachmentCard resets its guarded state if the request or index changes.
            <AttachmentCard file={it().attachments![index]} scope={props.scope} />
          )}</For>
        </div>
      </Show>
      <For each={composed()?.clips.map(c => c.id)}>{id => {
        const clip = () => composed()!.clips.find(c => c.id === id)!;
        if (clip().file.mime === "video/mp4") {
          // Keep the parent message as the sole row and playback owner.
          return <MediaCard embedded scope={props.scope} item={{
            kind:"media", id:it().id, media:"video", at:it().at, state:"submitted",
            durationMs:clip().duration_ms, waveform:[],
            get file() { return clip().file; },
            get transcript() { return clip().transcript; },
          }}/>;
        }
        return <RecordingStrip clip={clip()} target={cardTarget(clip().file, props.scope)}
          showCaption={composed()?.clips.length === 1} />;
      }}</For>
      <Show when={it().outbox}>{(queued) => <OutboxActions item={queued()} />}</Show>
      <Show when={it().local?.actions.length}><LocalActions local={it().local!} /></Show>
      {/* Not delivered is not a refusal: OpenCode keeps the message and runs it first; Zerus never resends it. */}
      <Show when={it().inbox?.state === "not_delivered"}><p class="act-inbox-hint">{tr(NOT_DELIVERED_HINT)}</p></Show>
      <Show when={inboxScope && it().inbox?.removable ? it().inbox : undefined}>{(item) => <InboxRemove item={item()} scope={inboxScope!} />}</Show>
    </div>
  );
}

function EchoBody(props: { item: ActivityItem; scope?: AttachmentScope }) {
  const request = createMemo(() => {
    if (!props.item.echoBody) return undefined;
    const files = props.item.attachments;
    if (!props.scope || !files?.length) return undefined;
    return { scope: props.scope, files };
  }, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const [answer, setAnswer] = createSignal<{ current?: { scope: AttachmentScope; files: ItemAttachment[] }; done: boolean; ok: boolean }>({ done: false, ok: false });
  createEffect(on(request, (current) => {
    if (!current) { setAnswer({ current, done: true, ok: false }); return; }
    let live = true;
    setAnswer({ current, done: false, ok: false });
    void readCards(current.files, current.scope, attachmentFetch).then((files) => {
      if (live) setAnswer({ current, done: true, ok: !!files });
    });
    onCleanup(() => { live = false; });
  }));
  const state = () => {
    if (!props.item.echoBody) return "cards";
    const current = request();
    if (props.item.attachments?.length && props.item.attachments.every((file) => file.own)) return "cards";
    if (!current) return "raw";
    const now = answer();
    if (now.current !== current || !now.done) return "loading";
    return now.ok ? "cards" : "raw";
  };
  const shown = createMemo(() => state() === "raw" && props.item.echoBody ? { ...props.item, body: props.item.echoBody, attachments: undefined } : props.item);
  return <ItemBody {...props} item={shown()} />;
}

/**
 * A submitted question route's line (zerus-sa9qn.33): who it went to or came
 * from, the child's preview as plain text and its reference. A parent's own
 * message of exactly the routed text folds in behind the disclosure.
 */
function RouteReceipt(props: { item: ActivityItem; open: boolean; onToggle: () => void }) {
  const route = () => props.item.route!;
  return (
    <article data-tone={props.item.tone} class="act-msg k-receipt act-route" id={`item-${props.item.id}`}>
      <header><b>{props.item.sender}</b><span class="act-time">{props.item.at}</span></header>
      <div class="act-body">
        <p class="act-route-line"><span class="mono"><ActivityLink target={route().role === "child"
          ? { name: route().parent, sessionId: route().parentId }
          : { name: route().child, sessionId: route().childId, reference: route().reference }} /></span>
          <Show when={route().preview}><q class="act-route-preview">{route().preview}</q></Show></p>
        <div class="row act-route-ref">
          <span class="mono ell" title={route().reference}><ActivityLink target={{ name: route().child, sessionId: route().childId, reference: route().reference }}>{route().reference}</ActivityLink></span>
          <button class="icon-btn small" title={tr("Copy session reference")} onClick={() => copyText(route().reference, tr("The session reference is on the clipboard"))}><Icon name="copy" size={12} /></button>
        </div>
        <Show when={route().text}>
          <button class="link" onClick={() => props.onToggle()}>{props.open ? tr("▾ Hide the received message") : tr("▸ Show the received message")}</button>
          <Show when={props.open}><p class="wrap-pre act-route-text">{route().text}</p></Show>
        </Show>
      </div>
    </article>
  );
}

function Item(props: {
  projection?: symbol;
  item: TranscriptItem; scope?: AttachmentScope; sourceId?: string; postersEnabled?: boolean; expanded?: boolean; onExpanded?: (open: boolean) => void;
  /** A tool row's Show more state per event, and View process links. */
  shown?: (index: number) => number | undefined; onMore?: (index: number) => void; process?: ProcessLinks;
}) {
  const [open, toggleOpen] = layoutDisclosure(() => props.expanded, props.onExpanded);
  const it = props.item;
  if (it.kind === "media") return <MediaCard item={it} scope={rowScope(it, props.scope)} sourceId={props.sourceId} postersEnabled={props.postersEnabled} expanded={props.expanded} onExpanded={props.onExpanded} />;
  if (it.kind === "context") return <div class="act-label eyebrow" id={`item-${it.id}`}><MentionText text={it.body ?? ""} links={it.mentions} /></div>;
  if (it.kind === "receipt" && it.route) return <RouteReceipt item={it} open={open()} onToggle={toggleOpen} />;
  // Thinking and subagent reports are Markdown, as in Qt (ActivityView.cpp:942-975).
  if (it.kind === "thinking") return (
    <div class="act-thinking" id={`item-${it.id}`} classList={{ inherited: !!it.inherited }}>
      <button type="button" class="act-tools-head" aria-expanded={open()} onClick={toggleOpen}>
        <Icon name="chevron-right" size={12} class="chev" />
        <span class="eyebrow">{tr("Thinking")}</span>
        <span class="act-time">{it.at}</span>
      </button>
      <Show when={open()}><div class="act-thinking-body act-body"><Body text={it.body ?? ""} /></div></Show>
    </div>
  );
  if (it.kind === "report")
    return (
      <div class="act-notice" data-tone={it.tone} id={`item-${it.id}`} classList={{ open: open(), inherited: !!it.inherited }}>
        <div class="row act-report-head"><b>{it.title}</b><Show when={it.sender}><span class="muted"><MentionText text={tr("from %1", it.sender!)} links={it.mentions} /></span></Show>
          <span class="act-time">{it.at}</span><span class="grow" />
          <Show when={it.body}><button type="button" class="icon-btn small act-copy" aria-label={tr("Copy as Markdown")} title={tr("Copy as Markdown")}
            onClick={() => copyText(it.body ?? "", tr("The reply is on the clipboard"))}><Icon name="copy" size={12} /></button></Show>
        </div>
        <Show when={it.body}>{body => <>
          <button type="button" class="link" aria-expanded={open()} onClick={toggleOpen}>{open() ? tr("▾ Hide report") : tr("▸ Show report")}</button>
          <Show when={open()}><div class="act-notice-body act-body"><Body text={body()} /></div></Show>
        </>}</Show>
      </div>
    );
  const reply = it.kind === "agent";
  // A queue receipt keeps its row ID when it becomes a sent user message.
  const ownMessage = () => it.kind === "user";
  const timestamp = () => <Show when={it.at}><span class="act-time">{it.at}</span></Show>;
  const metadata = () => (
    <header class="act-message-head">
      <b><Show when={it.kind === "system" && it.tone === "error"}><Icon name="circle-alert" size={12} class="act-refusal" /></Show>
        <MentionText text={it.label ?? (ownMessage() ? tr("You") : reply ? tr("Agent") : it.sender ?? "Zerus")}
          links={it.mentionsInHeader ? it.mentions : undefined} />
        <Show when={messageSource(it.messagingProvider)}>{adapter => {
          const label = () => tr("Sent via %1", tr(adapter().settings.label));
          return <span class="act-messenger" role="img" aria-label={label()} title={label()}>{adapter().badge()}</span>;
        }}</Show>
      </b>
      {ownMessage() ? <DeliveryHeader item={it} /> : timestamp()}
      <Show when={ownMessage() && !it.inherited && !it.excerpt}><ActivityTaskLink body={it.body} /></Show>
      <span class="grow" />
      <Show when={!it.excerpt && it.body}><button type="button" class="icon-btn small act-copy"
        aria-label={tr("Copy as Markdown")} title={tr("Copy as Markdown")}
        onClick={() => copyText(forMessageCopy(it).body ?? "", ownMessage() ? "" : tr("The reply is on the clipboard"))}>
        <Icon name="copy" size={12} /></button></Show>
    </header>
  );
  return (
    <Show when={it.kind !== "tools" && it.kind !== "tool" && it.kind !== "warm"} fallback={
      <>
        <ToolRow item={it} open={open()} onToggle={toggleOpen} shown={(index) => props.shown?.(index)}
          onMore={(index) => props.onMore?.(index)} process={props.process} />
        <Show when={!it.inherited && (it.kind === "tool" || it.kind === "tools")}><ToolMedia item={it} source={props.projection} /></Show>
      </>
    }>
      <Show when={ownMessage() && (it.compactTerminalReceipt || it.compactNativeInput)} fallback={
        <article data-tone={it.tone} class={`act-msg k-${it.kind}`} id={`item-${it.id}`} data-blocked-by-request={it.outbox?.blockedBy?.requestId}
          aria-label={reply ? it.label ?? tr("Agent") : undefined}
          classList={{ inherited: !!it.inherited, "act-outbox": !!it.outbox }}>
          {metadata()}
          {/* A fork's inherited row belongs to its source: never this session's attachments. */}
          <EchoBody item={it} scope={rowScope(it, props.scope)} />
          <Show when={it.kind === "agent" && !it.inherited && it.body}><ReplyAdditions text={it.body!} source={props.projection} /></Show>
        </article>
      }>
        <article class="act-transport-receipt" id={`item-${it.id}`}>
          <button type="button" class="act-tools-head" aria-expanded={open()} onClick={toggleOpen}>
            <Icon name="chevron-right" size={12} class="chev" />
            <Icon name="terminal" size={13} />
            <Show when={it.compactNativeInput} fallback={<><span title={it.receiptHint}>{it.receipt}</span><span class="act-time">{it.at}</span></>}>
              <span title={tr("The match does not confirm delivery of the Zerus send.")}>{it.compactNativeInput === "kimi" ? tr("Kimi input at %1", it.at) : tr("Codex input at %1", it.at)}</span>
            </Show>
          </button>
          <Show when={open()}><EchoBody item={it} scope={rowScope(it, props.scope)} /></Show>
        </article>
      </Show>
    </Show>
  );
}

/** Within this distance of the top, scrolling reads the previous page. */
const OLDER_EDGE = 120;
const OPENING_HISTORY_PAGES = 3;
// A peer that only delivers journal events must still be readable.
const JOURNAL_FALLBACK_MS = 750;

// The jump to the latest activity (ActivityView.cpp 1607-1636): whether the
// view follows the newest item, how many events arrived since it stopped,
// and the jump back. The composer toolbar shows the jump while the view does
// not follow (Qt's useCompactJumpButton in its Latest slot).
const [following, setFollowing] = createSignal(true);
const [unseenEvents, setUnseenEvents] = createSignal({ visible: 0, detailed: 0 });
const unseen = () => unseenEvents().visible + (activityDetails() ? unseenEvents().detailed : 0);
const clearUnseen = () => setUnseenEvents({ visible: 0, detailed: 0 });
/** The mounted transcript's scroller (one Activity view shows at a time). */
let liveScroller: HTMLDivElement | undefined;
let liveLatest: (() => void) | undefined;
let liveReply: ((key: string, reply: string) => boolean) | undefined;
export { following, unseen };

/**
 * Whether the mounted Activity shows this reply of the row `key` (Qt's
 * ActivityView::replyVisible): its own live follow only, never a subagent's,
 * an archive's or a search result. Reads geometry only when asked; it never
 * scrolls.
 */
export function activityShowsReply(key: string, reply: string): boolean {
  return !!liveReply?.(key, reply);
}

/**
 * Puts the focus in the transcript (Qt's browser), e.g. before a focused chip
 * hides; false when no transcript is shown to take it.
 */
export function focusTranscript(): boolean {
  if (!liveScroller?.isConnected) return false;
  liveScroller.focus({ preventScroll: true });
  return true;
}

/**
 * The search hit Activity shows instead of the session's history: the one
 * chosen for the selected row, its run and conversation, outside a subagent.
 */
export function shownSearchPreview() {
  const p = searchPreview(), row = selected();
  return p && row && p.key === row.key && p.run === (row.runId ?? "") && p.conversation === (row.conversationId ?? "") && !subagentOpen() ? p : undefined;
}

/** Scrolls to the newest item and follows it again; a shown search hit gives way to the latest activity. */
export function jumpToLatest() {
  if (searchPreview()) { clearSearchPreview(); return; }
  setFollowing(true);
  clearUnseen();
  liveLatest?.();
}

/** The transcript items of a source, with the open session's local rows. */
export const transcriptOf = (source: ActivitySource, local: readonly LocalMessage[] = []) => buildTranscript(source.events(), source.transcriptSummary?.() ?? source.summary(), local);

/**
 * Only the matching main or child composer's local rows reach the transcript.
 */
export function localRows(source: ActivitySource, s: Session | undefined): readonly LocalMessage[] {
  const v = composer.view(), child = subagentOpen();
  if (!v || !s) return [];
  if (child) {
    const key = draftKey({ computer: s.computer, key: s.catalogKey, name: s.name, archive_id: null, session_id: s.sessionId ?? null,
      subagent: { agent_id: child, parent_conversation_id: s.conversationId ?? "" } });
    return v.subagent?.agent_id === child && v.key === key ? v.local : [];
  }
  if (source.readOnly) return [];
  const key = draftKey({ computer: s.computer, key: s.catalogKey, name: s.name, archive_id: s.state === "archived" ? s.archiveId ?? null : null,
    session_id: s.sessionId ?? null });
  // A held "Compact and continue" message shows as its pending entry instead (zerus-pabah).
  return v.key === key ? withoutHeld(v.local, v.held).filter(row => row.source !== "zerus_terminal_status"
    || (v.loaded && !composer.opening() && !v.subagent && s.state !== "archived" && source.target()?.id === s.key
      && row.run_id === s.runId && row.conversation_id === (s.conversationId ?? ""))) : [];
}

/** Scrolling near the top reads the previous page, unless one is loading or none is left. */
export const readsOlder = (source: ActivitySource) => !source.loadingOlder() && !source.olderDone()
  && (source.events().length > 0 || source.hasEarlierNative?.() === true);

/**
 * What the pane shows besides the transcript, for its source and the selected
 * row. A read-only source (an archived row's recorded Activity) shows its
 * transcript and none of the live states; a source that lacks something shows
 * nothing for it.
 */
export function paneStates(source: ActivitySource, s: Session | undefined) {
  const live = source.readOnly || !s || subagentOpen() ? undefined : statusOf(s);
  return {
    /** "This conversation is archived." in place of the transcript. */
    archived: live === "ended",
    working: live === "working",
    // The question card already offers the available actions, including Terminal when needed.
    attention: live === "attention" && !composer.view()?.question,
    error: live === "error",
    offline: live === "offline",
    listDelayed: s?.computer === "" && !!live && live !== "ended" && live !== "offline" && desktopService.localCatalogStale(),
    /** "This session left the list; its Activity stopped here." */
    ended: source.ended(),
    /** Why the last read failed, as a notice: read-only sources only (the live pane never showed its follow error). */
    failure: source.readOnly ? source.error() ?? "" : "",
  };
}

// The bridge sends fresh JSON objects even for an attachment-only draft
// change. Compare just the bounded inputs to Activity, without serializing
// message bodies or keeping a second copy of the draft or transcript.
function sameSnapshot(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object") return false;
  if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((v, i) => sameSnapshot(v, b[i]));
  if (Array.isArray(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every(k => Object.hasOwn(b, k)
    && sameSnapshot((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]));
}

export function ActivityView(props: { source?: ActivitySource; children?: JSX.Element }) {
  const s = () => selected();
  const preview = shownSearchPreview;
  /** The live follow unless the detail passes another source (an archived row's). */
  const source = (): ActivitySource => props.source ?? activity;
  let scroller!: HTMLDivElement;
  const [placed, setPlaced] = createSignal(false);
  const [showOpeningProgress, setShowOpeningProgress] = createSignal(false);
  const openingControls = () => {
    const session = s();
    return source().stalled?.() || (!!session && !source().readOnly && shellSession(session));
  };
  const [restoring, setRestoring] = createSignal<ActivityPosition>();
  const [linkedHighlight, setLinkedHighlight] = createSignal<string>();
  let highlightTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(highlightTimer));
  let restoredPage = false, windowEvents: readonly ActivityEvent[] = [], showingPreview = false;
  const [layoutHeld, setLayoutHeld] = createSignal(false);
  // Measure new/changed loaded rows while the layout gate is idle. A first
  // estimate correction above the viewport must never move an active reader.
  const [measuring, setMeasuring] = createSignal<number[]>([]);
  const [selectionIndexes, setSelectionIndexes] = createSignal<number[]>([]);
  let measuredContent = new Map<string, string>();
  const heights = new ActivityHeights();
  let measurementWidth = 0;
  const [resizing, setResizing] = createSignal(false);
  const overscan = () => activityOverscan(resizing());
  // Items keep their identity while events append, including across the virtual window.
  const paneState = createMemo(() => paneStates(source(), s()), undefined, { equals: sameSnapshot });
  const [view, setView] = createStore<{ items: TranscriptItem[]; expired: boolean; loaded: boolean; pane: ReturnType<typeof paneStates> }>({ items: [], expired: false, loaded: false, pane: paneState() });
  const local = createMemo(() => localRows(source(), s()), undefined, { equals: sameSnapshot });
  const mainComposer = createMemo(() => {
    const row = s(), view = composer.view();
    if (!row || !view?.loaded || composer.opening() || source().readOnly || row.state === "archived" || subagentOpen()
      || view.subagent || source().target()?.id !== row.key) return undefined;
    const key = draftKey({ computer: row.computer, key: row.catalogKey, name: row.name, session_id: row.sessionId ?? null, archive_id: null });
    if (view.key !== key) return undefined;
    const { handle, discard_binding, queue_binding, queue_revision, terminal_only_outbox } = view;
    return { key, handle, discard_binding, queue_binding, queue_revision, terminal_only_outbox, queue: composer.waitingMessages() };
  }, undefined, { equals: sameSnapshot });
  const outbox = createMemo((): readonly OutboxItem[] => {
    const view = mainComposer(), row = s();
    if (!view || !row) return [];
    const queue = view.queue;
    const head = queue[0];
    const held = terminalWait(row, head);
    const blocking = head?.state === "unknown" || head?.state === "failed" ? head.state : held ? "terminal" : undefined;
    const proof = view.discard_binding ?? view.queue_binding;
    const binding = proof && proof.handle === view.handle && proof.key === view.key
      && (view.queue_revision === undefined || proof.queue_revision === view.queue_revision)
      && proof.target.computer === row.computer && proof.target.name === row.name
      && proof.target.run_id === row.runId && proof.target.conversation_id === row.conversationId
      && JSON.stringify(proof.queue) === JSON.stringify(queue.map(item => [item.request_id, item.state]))
      && (view.discard_binding || queue.every(item => !item.target_changed && item.run_id === row.runId && item.conversation_id === row.conversationId))
      ? proof : undefined;
    return queue.map((item, index) => ({
      ...item,
      handle: view.handle,
      terminal_wait: index === 0 && held,
      binding: view.discard_binding ? undefined : binding,
      discard: view.discard_binding ? binding : undefined,
      can_check_delivery: index === 0 && row.cmd === "claude" && !row.parent
        && item.state === "unknown" && item.can_check_delivery === true
        && !item.target_changed && !!item.run_id && !!item.conversation_id
        && item.run_id === row.runId && item.conversation_id === row.conversationId,
      can_check_terminal: row.state === "running" && item.can_check_terminal === true && !item.target_changed && !!item.run_id && !!item.conversation_id
        && item.run_id === row.runId && item.conversation_id === row.conversationId,
      blockedBy: index > 0 && item.state === "waiting" && head && blocking
        ? { requestId: head.request_id, preview: head.preview, state: blocking } : undefined,
    }));
  });
  const project = createActivityProjections();
  const displayTarget = createMemo(() => source().displayKey?.() ?? source().target()?.id);
  // A single inspection can cross two desktop batches. Place the journal
  // and its message windows together, including on a saved-position visit.
  const awaitingSummary = createMemo(() => source().awaitingSummary?.() ?? false);
  const [journalFallback, setJournalFallback] = createSignal(false);
  const [historyPlaced, setHistoryPlaced] = createSignal(false);
  createEffect(on([displayTarget, awaitingSummary], ([, pending]) => {
    // A very late first summary replaces the journal-only baseline once.
    setHistoryPlaced(false);
    setJournalFallback(false);
    if (!pending) return;
    const timer = setTimeout(() => setJournalFallback(true), JOURNAL_FALLBACK_MS);
    onCleanup(() => clearTimeout(timer));
  }));
  const [contextVisible, setContextVisible] = createSignal(true);
  const neighbours = createMemo(() => {
    const p = preview();
    if (!p) return;
    const useActivity = !p.hit.context && displayTarget() === p.key && source().target()?.id === p.key;
    return searchContext(useActivity ? source().events() : [], p.hit);
  });
  createEffect(on([displayTarget, placed], ([, visible]) => {
    setShowOpeningProgress(false);
    if (visible) return;
    const timer = setTimeout(() => setShowOpeningProgress(true), 150);
    onCleanup(() => clearTimeout(timer));
  }));
  // The service's submitted question routes of the live local session, never
  // a subagent's or an archive's (zerus-sa9qn.33). Read at most once per
  // window while its activity changes, and a child slowly as well.
  const routeSession = () => routeSessionOf(s(), { archive: !!props.source, subagent: !!subagentOpen(), target: source().target()?.id });
  // Only the live view reads them; an archive's view never starts or clears the read.
  if (!props.source) {
    createEffect(() => { source().events(); refreshRouteActivity(routeSession(), !!s()?.parent); });
    onCleanup(() => refreshRouteActivity(undefined));
  }
  const [removedInbox, setRemovedInbox] = createSignal<{ target?: string; native: string[]; requests: string[] }>();
  const voiceFeed = createVoiceFeed(() => {
    const view = mainComposer(), row = s();
    return view && row?.runId && (row.conversationId || (row.agent === "codex" && row.sessionId)) ? {
      handle:view.handle, key:view.key, run:row.runId,
      conversation:row.conversationId ?? "", offline:computerOffline(row.computer) } : undefined;
  });
  const insertDraft = voiceInsertion();
  const projected = createMemo(() => {
    const composerView = mainComposer(), queueRemoval = composer.removedWaiting(), inboxRemoval = removedInbox();
    const removed = inboxRemoval?.target === displayTarget() ? inboxRemoval : undefined;
    return project(!!subagentOpen(), displayTarget(), source().events(), source().transcriptSummary?.() ?? source().summary(), local(),
      subagentOpen() || props.source || source().target()?.id !== s()?.key ? []
        : inspectionRouteActivity(source().summary(), s()?.sessionId, routeActivityOf(routeSession())), outbox(),
      {
        detailed: activityDetails(),
        removed: [...(queueRemoval?.key === composerView?.key ? queueRemoval?.ids ?? [] : []), ...(removed?.requests ?? [])],
        removedNative: removed?.native,
        terminalScope: { run_id: s()?.runId, conversation_id: s()?.conversationId ?? "" },
        terminalOnly: composerView?.terminal_only_outbox?.filter(receipt =>
          receipt.run_id === s()?.runId && receipt.conversation_id === s()?.conversationId),
      });
  });
  const built = createMemo(() => insertDraft(projected(), mainComposer()?.key, voiceFeed.draft()));
  createEffect(on(() => voiceFeed.draft()?.draftId, (id) => {
    // Reveal a newly finished recording like a new text send. A delayed
    // receipt alone must not dismiss a search result opened afterwards.
    if (id && mainComposer() && (!preview() || voiceFeed.session()?.shown()?.countdown != null)) jumpToLatest();
  }, { defer: true }));
  createEffect(() => {
    const items = built(), loaded = source().loaded(), waiting = awaitingSummary() && !journalFallback();
    const expired = !source().hasNewerNative?.() && source().olderDone() && source().events().length > 0
      && source().summary()?.history_truncated === true;
    const pane = paneState();
    resetTarget();
    holdSelection();
    motion.update(() => untrack(() => {
      settleReading(true);
      const content = new Map(items.map((item) => [item.id, JSON.stringify(item)]));
      syncActivityHeights(heights, measuredContent, content);
      const pending = new Set(measuring().map((index) => view.items[index]?.id));
      const saved = restoring();
      let anchor = saved ? items.findIndex(item => saved.anchors.some(anchor => anchor.key === `item-${item.id}`)) : -1;
      if (saved && anchor < 0 && (saved.seq !== undefined || saved.rowId !== undefined)) {
        const keys = items.map(item => `item-${item.id}`);
        const nearest = (saved.exact ? exactActivityRow : activityNearestRow)(source().events(), keys, saved.seq, saved.rowId);
        if (nearest !== undefined) anchor = keys.indexOf(nearest);
      }
      const candidates = historyPlaced() ? items.keys() : activityOpeningWindow(items.length, () => scroller.clientHeight, anchor);
      setMeasuring([...candidates].filter(index => {
        const id = items[index].id;
        return pending.has(id) || content.get(id) !== measuredContent.get(id);
      }));
      measuredContent = content;
      for (const key of virtualizer.itemSizeCache.keys()) if (!content.has(String(key))) virtualizer.itemSizeCache.delete(key);
      const disclosures = Object.fromEntries(Object.entries({ ...expanded, ...saved?.expanded }).filter(([key]) => content.has(key)));
      setExpanded(reconcile(disclosures));
      setMore(reconcile(Object.fromEntries(Object.entries({ ...more, ...saved?.more }).filter(([key]) => content.has(key.slice(0, key.lastIndexOf("#")))))));
      setView("items", reconcile(items, { key: "id" }));
      // Reconnecting after an error must not hide an already visible journal.
      setView({ expired, loaded: loaded && (!waiting || (placed() && view.loaded)), pane });
      windowEvents = source().events();
      reading.changed(); end.changed();
    }));
  });
  const [expanded, setExpanded] = createStore<Record<string, boolean>>({});
  /** Show more per tool event (`outputKey`), kept while its row is loaded so a row scrolled back keeps its height. */
  const [more, setMore] = createStore<Record<string, number>>({});
  /** Show more per event of the shown search hit (zerus-tso9j): the same steps, kept only for that hit. */
  const [hitMore, setHitMore] = createSignal<Record<string, number>>({});
  createEffect(on(() => preview()?.hit, () => setHitMore({}), { defer: true }));
  const moreHit = (id: string, index: number) => setHitMore((m) => { const key = outputKey(id, index); return { ...m, [key]: (m[key] ?? TOOL_OUTPUT.first) + TOOL_OUTPUT.step }; });
  /**
   * View process from the live main Activity while Processes is on
   * (ActivityView.cpp:1129-1134): only in the Processes view of the session
   * the tab follows now, checked when offered and again when used (zerus-u81tf).
   */
  const processView = () => { const target = processesTarget(); return target ? processViewKey(target) : undefined; };
  const processLinks = (): ProcessLinks | undefined => source() === activity && !subagentOpen() && processPanel.enabled() ? {
    linkable: (process) => recordedProcess(processes.view(), process, processView()),
    open: (process) => { if (processPanel.enabled() && processes.reveal(process, processView())) setDetailTab("processes"); },
  } : undefined;
  /** The guidance an empty Activity shows (ActivityView.cpp:1145-1150). */
  const empty = createMemo(() => emptyActivity(source().summary(), !!s()?.tracked));
  let olderQueued = false;
  let openingPages = 0, openingOldest = Infinity;
  // Keep a named row and its offset while the end pin is released.
  const selectionInside = () => {
    const selection = document.getSelection();
    if (!selection || selection.isCollapsed) return false;
    return [selection.anchorNode, selection.focusNode].some((node) => !!node && scroller.contains(node));
  };
  const playingIndex = createMemo(() => {
    const id = retainedMediaId();
    return id ? view.items.findIndex((item) => item.id === id) : -1;
  });
  const rangeExtractor = createMemo(() => {
    const pending = [...measuring(), ...selectionIndexes()], playing = playingIndex();
    return (range: Range) => activityRange(range, playing, pending);
  });
  const itemKey = createMemo(() => {
    const keys = view.items.map((item) => item.id);
    return (index: number) => keys[index] ?? index;
  });
  // An instant scrollTo during a native wheel step cancels the rest of that
  // step in WebKit. Take above-viewport size corrections out of the leading
  // space instead. TanStack sees the logical offset throughout the gesture.
  const [wheelShift, setWheelShift] = createSignal(0);
  let wheeling = false;
  const resetWheel = () => { wheeling = false; setWheelShift(0); };
  const settleWheel = (reportingScroll = false) => {
    const shift = untrack(wheelShift);
    if (!shift) { wheeling = false; return; }
    const top = scroller.scrollTop + shift;
    resetWheel();
    scroller.scrollTo({ top, behavior: "instant" });
    // Let the observer report real movement. Pre-setting its new offset
    // would let TanStack dismiss a jump to the first row as a duplicate.
    if (!reportingScroll) virtualizer.scrollOffset = scroller.scrollTop;
  };
  const virtualizer = createVirtualizer({
    // Attaching the element observer reads offsetWidth synchronously.
    // An empty pane has no rows to place during the selection commit.
    get enabled() { return view.items.length > 0; },
    observeElementOffset: (instance, report) => observeElementOffset(instance, (top, scrolling) => {
      const shift = untrack(wheelShift);
      // Restore real coordinates before either the native or virtual top
      // reaches the earlier-page control. Never leave a gap above row zero.
      if (shift && Math.min(top, top + shift) <= scroller.clientHeight) {
        settleWheel(true);
        report(scroller.scrollTop, scrolling);
      } else report(top + shift, scrolling);
    }),
    get count() { return view.items.length; },
    onChange: () => settleReading(),
    scrollToFn: (offset, options, instance) => {
      const delta = options.adjustments ?? 0, top = offset + delta;
      if (wheeling && delta && Math.min(scroller.scrollTop, top) > scroller.clientHeight) {
        setWheelShift(shift => shift + delta);
        return;
      }
      if (untrack(wheelShift)) resetWheel();
      const write = () => elementScroll(offset, { ...options, behavior: options.behavior ?? "instant" }, instance);
      const element = instance.scrollElement;
      if (!element || top <= element.scrollHeight - element.clientHeight) { write(); return; }
      // Solid commits the new sizer after _willUpdate; defer a write it would clamp.
      const target = source().target()?.id;
      queueMicrotask(() => { if (target === source().target()?.id) write(); });
    },
    getScrollElement: () => (scroller?.isConnected ? scroller : null),
    estimateSize: (index) => heights.get(view.items[index]?.id, measurementWidth) ?? ACTIVITY_ESTIMATED_ROW_HEIGHT,
    measureElement: (element) => {
      const rect = element.getBoundingClientRect(), item = view.items[Number(element.getAttribute("data-index"))];
      if (item) heights.observe(item.id, rect.width, rect.height);
      return rect.height;
    },
    get getItemKey() { return itemKey(); },
    get rangeExtractor() { return rangeExtractor(); },
    get overscan() { return overscan(); },
    gap: 10,
  });
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = (item, _delta, instance) => {
    if ((!end.active() && !motion.active()) || selectionInside()) return false;
    const offset = (instance.scrollOffset ?? 0) + instance.scrollAdjustments;
    // Measuring a row wholly above the viewport must not add movement to a
    // wheel gesture. Reconciliation and reading-anchor writes still wait.
    if (motion.active()) return item.end <= offset;
    return instance.itemSizeCache.has(item.key)
      ? item.end <= offset && instance.scrollDirection !== "backward"
      : item.start < offset;
  };
  const virtualItems = createMemo(() => virtualizer.getVirtualItems());
  const virtualKeys = createMemo<string[]>(() => virtualItems().map((item) => String(item.key)), [], { equals: (a, b) => a.length === b.length && a.every((key, index) => key === b[index]) });
  // Solid disposes row scopes before removing their DOM. Purge afterwards so
  // the observer cache cannot retain every previously visited row's subtree.
  createEffect(on(virtualKeys, () => { queueMicrotask(() => virtualizer.measureElement(null)); }));
  const byId = createMemo(() => new Map(view.items.map((item) => [item.id, item])));
  const indexOf = createMemo(() => new Map(virtualItems().map((item) => [String(item.key), item.index])));
  const flow = createMemo(() => activityFlow(virtualItems()));

  // Stay at the bottom while it is in view; keep the reading position when an older page lands above.
  /** The newest event's seq the view has seen, for the count of new ones. */
  let newest: number | undefined;
  // A question or live Stop button needs to be actionable while history
  // loads. A local receipt alone cannot finish opening the transcript.
  const openingVoice = createMemo(() => {
    if (view.loaded || preview() || restoring()) return false;
    const voice = voiceFeed.session(), row = voiceFeed.draft();
    return !!voice && !!row && row.media === "voice" && (placed() || voiceFeed.inActivity(voice))
      && view.items.some(item => item.id === row.id);
  });
  const liveQuestions = () => !source().readOnly && !subagentOpen();
  const openingQuestion = createMemo(() => !view.loaded && liveQuestions() && !!questions.view());
  const canPlaceLatest = () => !placed() && !restoring() && markdownReady()
    && (openingQuestion() || ((view.loaded || openingVoice()) && !measuring().length && (!view.items.length || virtualItems().length > 0)));
  const end = createActivityEnd(
    () => ({ top: scroller.scrollTop, height: scroller.scrollHeight, viewport: scroller.clientHeight }),
    () => scroller.scrollTo({ top: scroller.scrollHeight, behavior: "instant" }),
    animationFrames,
    () => !motion.active() && !selectionInside(),
    // Wait for final Markdown and the virtual sizer before revealing keyed rows.
    () => {
      if (!canPlaceLatest()) return;
      const target = displayTarget();
      requestAnimationFrame(() => {
        if (target !== displayTarget() || !canPlaceLatest()) return;
        const bottom = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
        if (Math.abs(scroller.scrollTop - bottom) > 1) {
          end.changed();
          return;
        }
        setPlaced(true);
      });
    },
  );
  createEffect(() => {
    if (placed() || (!openingQuestion() && !openingVoice())) return;
    // Prefer a saved reading position unless the page needed to restore it stalls.
    if (restoring() && source().stalled?.()) {
      setRestoring(undefined); setFollowing(true); clearUnseen(); end.pin();
    } else end.changed();
  });
  createEffect(on(markdownReady, (ready) => { if (ready) end.changed(); }, { defer: true }));
  createEffect(on(() => virtualItems().length, () => { if (!placed()) end.changed(); }, { defer: true }));
  createEffect(() => {
    const pending = measuring();
    if (!pending.length || !markdownReady()) return;
    const target = source().target()?.id;
    const frame = requestAnimationFrame(() => {
      if (target !== source().target()?.id) return;
      // measureElement deliberately skips sync reads while the virtualizer
      // considers the initial end-placement scroll active. Finish this explicit
      // premeasure before dropping retained rows; otherwise its RO never sees
      // offscreen nodes and estimates change the range on a later gesture.
      const indexes = new Set(pending);
      measureActivityRows([...scroller.querySelectorAll<HTMLElement>(".act-virtual-row")].filter(row => indexes.has(Number(row.dataset.index))), (index, height, width) => {
        const item = view.items[index];
        virtualizer.resizeItem(index, height);
        if (item) heights.set(item.id, width, height);
      });
      setMeasuring([]);
      settleLayout();
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });
  let latestAfterScroll = false;
  let toolOpenedDuringGesture = false;
  const measuredOffset = (key: string) => {
    const mounted = activityReadingRows(scroller).offset(key);
    if (mounted !== undefined) return mounted;
    const index = view.items.findIndex((item) => `item-${item.id}` === key);
    const start = virtualizer.measurementsCache[index]?.start, virtual = scroller.querySelector<HTMLElement>(".act-virtual");
    if (index < 0 || start === undefined || !virtual) return undefined;
    return activityVirtualOffset(scroller, virtual, start);
  };
  const motion = createActivityScroll(() => scroller.scrollTop, (flush) => {
    settleWheel();
    const atEnd = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <= 1;
    const pinned = end.active();
    const keepToolAnchor = toolOpenedDuringGesture;
    toolOpenedDuringGesture = false;
    reading.remember();
    batch(() => { setLayoutHeld(false); flush(); });
    if ((pinned || (atEnd && !keepToolAnchor) || latestAfterScroll) && !preview()) { latestAfterScroll = false; setFollowing(true); clearUnseen(); reading.reset(); end.pin(); }
    else reading.changed();
  });
  const reading = createActivityAnchor({
    visible: () => activityReadingRows(scroller, true).visible(),
    offset: measuredOffset,
    adjust: (delta) => {
      activityReadingRows(scroller).adjust(delta);
      // The virtualizer learns the position only from the next scroll event,
      // one frame later. A window recomputed before then (premeasured rows
      // dropping after an older page lands) used the anchor's previous,
      // estimated write and painted one blank frame (zerus-oavj).
      virtualizer.scrollOffset = scroller.scrollTop;
    },
    scrollTop: () => scroller.scrollTop,
  }, () => !end.active() && !preview(), animationFrames, () => !motion.active() && !selectionInside());
  const glide = activityMotion();
  const settleLayout = () => {
    end.settle();
    settleReading();
    if (animateRows()) glide.settle(scroller);
  };
  const holdSelection = () => {
    if (selectionInside()) { setLayoutHeld(true); motion.selection(true); }
  };
  const settleReading = (before = false) => { if (before) reading.beforeChange(); else reading.changed(); };
  const expandItem = (item: TranscriptItem, open: boolean) => {
    // At Latest, pinning the bottom while a tool grows pulls its header up.
    // Take a reading anchor first so the new rows open below the click.
    if (open && (item.kind === "tools" || item.kind === "tool" || item.kind === "warm")) {
      toolOpenedDuringGesture = motion.active();
      end.release();
      setFollowing(false);
      reading.remember();
    }
    heights.invalidate(item.id);
    setExpanded(item.id, open);
  };
  const scrollIntent = (event?: Event) => {
    if (!placed()) return; // Initial placement owns the hidden loading layout.
    if (event?.type === "wheel") wheeling = true;
    else if (wheeling) settleWheel();
    setLayoutHeld(true); ownNavigation.cancelQueued(); setOwnReveal(undefined); motion.intent(); latestAfterScroll = false;
    end.release(); setFollowing(false); reading.remember();
  };
  const latest = () => {
    source().showLatestNative?.();
    ownNavigation.reset();
    setOwnReveal(undefined); setOwnPivot(undefined);
    setRestoring(undefined);
    holdSelection();
    if (motion.active()) { latestAfterScroll = true; return; }
    reading.reset(); end.pin();
    scroller.scrollTo({ top: scroller.scrollHeight, behavior: "instant" });
  };
  const [ownReveal, setOwnReveal] = createSignal<{ id: string; target: string | undefined; current?: () => boolean }>();
  const [ownPivot, setOwnPivot] = createSignal<string>();
  // A question, recording or journal fallback may already be visible. The
  // first measured history is the baseline for motion, even when it arrives late.
  createEffect(() => {
    if (historyPlaced() || !placed() || !view.loaded || measuring().length) return;
    // Let the end pin and the virtual range catch up to the new measurements.
    const frame = requestAnimationFrame(() => setHistoryPlaced(true));
    onCleanup(() => cancelAnimationFrame(frame));
  });
  const animateRows = createMemo(() => historyPlaced() && !layoutHeld() && !resizing() && !preview() && !restoring()
    && !ownReveal() && !pageHidden() && !motionReduced());
  createEffect(on([animateRows, following], ([enabled]) => {
    if (layoutHeld() && placed() && !motionReduced()) glide.suspend();
    else {
      glide.reset();
      if (enabled) glide.settle(scroller);
    }
  }));
  onCleanup(glide.reset);
  const ownNavigation = createOwnMessageNavigation({
    source, items: () => view.items,
    available: () => placed() && !preview() && !restoring() && !layoutHeld(),
    scrolling: layoutHeld,
    pivot: () => {
      const index = view.items.findIndex(item => `item-${item.id}` === ownPivot());
      return index < 0 ? view.items.length : index;
    },
    begin: () => { setRestoring(undefined); end.release(); setFollowing(false); reading.remember(); },
    reveal: id => setOwnReveal({ id, target: source().target()?.id }),
  });
  // Wait for the same projection/measurement gate as normal reading. A target
  // outside the virtual window first uses its estimate, then the named anchor
  // corrects it when the row mounts and receives its actual height.
  createEffect(() => {
    const request = ownReveal();
    if (!request || request.current?.() === false || request.target !== source().target()?.id || measuring().length || !markdownReady() || motion.active() || selectionInside()) return;
    const frame = requestAnimationFrame(() => {
      if (request.current?.() === false || request.target !== source().target()?.id || request !== ownReveal()) return;
      const key = `item-${request.id}`, offset = measuredOffset(key);
      if (offset === undefined) return;
      scroller.scrollTo({ top: scroller.scrollTop + offset, behavior: "instant" });
      virtualizer.scrollOffset = scroller.scrollTop;
      virtualizer.measure();
      reading.restore([{ key, offset: 0 }]);
      setOwnReveal(undefined);
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });
  createQueuedOriginalNavigation({
    selection: () => {
      const row = s(), view = mainComposer();
      return row && view && row.runId && row.conversationId ? {
        sessionKey: row.key, draftKey: view.key, handle: view.handle,
        runId: row.runId, conversationId: row.conversationId,
      } : undefined;
    },
    originals: outbox,
    ready: () => placed() && !preview() && !restoring() && !layoutHeld()
      && !motion.active() && !selectionInside() && !measuring().length && markdownReady(),
    reveal: (id, current) => {
      const request = { id, target: source().target()?.id, current };
      ownNavigation.reset(); setRestoring(undefined);
      end.release(); setFollowing(false); reading.remember();
      setOwnReveal(request);
      return () => { if (ownReveal() === request) setOwnReveal(undefined); };
    },
  });
  const showsReply = (key: string, reply: string) => {
    const shown = source();
    if (shown.readOnly || subagentOpen() || shown.target()?.id !== key || !scroller.isConnected) return false;
    return replyVisible({
      settled: () => placed() && !preview() && !motion.deferred(),
      below: () => {
        // A pending form is outside the recorded replies. Reading the last
        // reply still counts, but scrolling past it into a tall form does not.
        const transcript = scroller.querySelector(".qcard") && scroller.querySelector(".act-virtual");
        if (!transcript) return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
        const bottom = transcript.getBoundingClientRect().bottom, viewport = scroller.getBoundingClientRect();
        return bottom <= viewport.top ? Infinity : bottom - viewport.bottom;
      },
      viewport: () => scroller.clientHeight,
      // Read dwell uses the visible card, even during a live transition.
      offset: (id) => {
        const card = scroller.ownerDocument.getElementById(id);
        return card && scroller.contains(card)
          ? card.getBoundingClientRect().top - scroller.getBoundingClientRect().top - scroller.clientTop : undefined;
      },
    }, reply, shown.events(), shown.summary());
  };
  // Enter on a session row: this view jumps, once per request, even if it mounted after it.
  createEffect(() => { if (takeLatestRequest()) queueMicrotask(jumpToLatest); });
  onMount(() => {
    liveScroller = scroller;
    liveLatest = latest;
    liveReply = showsReply;
    setOwnMessageNavigation(ownNavigation);
    const pointerEnded = () => motion.release();
    window.addEventListener("pointerup", pointerEnded); window.addEventListener("pointercancel", pointerEnded); window.addEventListener("blur", pointerEnded);
    onCleanup(() => { window.removeEventListener("pointerup", pointerEnded); window.removeEventListener("pointercancel", pointerEnded); window.removeEventListener("blur", pointerEnded); });
    activityTexts.set(scroller, () => activityText(view.items, expanded, more));
    const selectionChanged = () => {
      if (!selectionCoversActivity(scroller)) activityAll.delete(scroller);
      const inside = selectionInside();
      setSelectionIndexes(inside ? activitySelectionIndexes(scroller, view.items.length) : []);
      if (inside) setLayoutHeld(true);
      motion.selection(inside);
    };
    document.addEventListener("selectionchange", selectionChanged);
    // The column includes Markdown, images, tool disclosures and the live
    // question. The viewport also resizes when the composer changes height.
    const changed = () => {
      // Preserve the asynchronous initial placement and the gesture gate.
      // Live changes need the final scroll offset before sampling the rows.
      if (animateRows() || (placed() && !historyPlaced())) settleLayout();
      else { end.changed(); settleReading(); }
    };
    // Resizes settle before the frame paints, so opening a session never shows
    // its content shifted by a late card, image or Markdown height for a frame.
    const column = scroller.querySelector<HTMLElement>(".act-col");
    // ResizeObserver supplies both widths for an initially empty pane.
    const hasRows = view.items.length > 0;
    if (hasRows) measurementWidth = column?.getBoundingClientRect().width ?? scroller.clientWidth;
    const measureWindow = () => {
      // Off-screen rows keep their last height as an estimate until mounted.
      // Restoring a width must not clear the entire virtual layout or mount it.
      const pending = activityMeasureWindow(virtualizer.range, view.items.length, overscan());
      batch(() => {
        for (const index of pending) {
          const size = heights.get(view.items[index].id, measurementWidth);
          if (size !== undefined) virtualizer.resizeItem(index, size);
        }
        setMeasuring(pending);
      });
    };
    let viewportWidth = hasRows ? scroller.clientWidth : 0;
    // A capped column can stay fixed while the surrounding viewport resizes.
    const widths = createActivityResize(setResizing, () => { end.settle(); settleReading(); });
    const resize = new ResizeObserver((entries) => {
      const viewport = entries.find(entry => entry.target === scroller)?.contentRect;
      const viewportChanged = viewport && Math.abs(viewport.width - viewportWidth) > .5;
      if (viewport) viewportWidth = viewport.width;
      // These borderless boxes already have current geometry. A synchronous
      // DOM read can flush another whole-page layout after virtual row writes.
      const width = entries.find(entry => entry.target === (column ?? scroller))?.contentRect.width ?? measurementWidth;
      if (viewportChanged && placed()) widths.resized();
      if (Math.abs(width - measurementWidth) > .5) {
        measurementWidth = width;
        if (placed()) { widths.resized(); measureWindow(); }
      }
      settleLayout();
    });
    resize.observe(scroller);
    const mutations = new MutationObserver(changed);
    if (column) {
      resize.observe(column);
      mutations.observe(column, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["class", "style", "src", "width", "height", "hidden", "open"] });
    }
    scroller.addEventListener("load", changed, true);
    scroller.addEventListener("contentvisibilityautostatechange", changed, true);
    const fontChanged = () => {
      heights.clear();
      if (placed()) measureWindow();
      changed();
    };
    document.fonts?.addEventListener("loadingdone", fontChanged);
    onCleanup(() => { widths.dispose(); document.removeEventListener("selectionchange", selectionChanged); resize.disconnect(); mutations.disconnect(); scroller.removeEventListener("load", changed, true); scroller.removeEventListener("contentvisibilityautostatechange", changed, true); document.fonts?.removeEventListener("loadingdone", fontChanged); });
  });
  onCleanup(() => {
    savePosition();
    end.dispose(); reading.dispose(); motion.dispose();
    activityTexts.delete(scroller);
    activityAll.delete(scroller);
    if (liveScroller === scroller) liveScroller = undefined;
    if (liveLatest === latest) liveLatest = undefined;
    if (liveReply === showsReply) liveReply = undefined;
    setOwnMessageNavigation(current => current === ownNavigation ? undefined : current);
  });
  const onScroll = () => {
    if (motion.active()) {
      ownNavigation.moved(); setOwnReveal(undefined);
      setOwnPivot(activityReadingRows(scroller).visible()[0]?.key);
      motion.moved(); reading.remember();
      if (!olderQueued && !preview() && scroller.scrollTop < OLDER_EDGE && readsOlder(source())) {
        const target = source().target()?.id;
        olderQueued = true;
        queueMicrotask(() => {
          olderQueued = false;
          if (target === source().target()?.id && scroller.scrollTop < OLDER_EDGE && readsOlder(source())) source().loadOlder();
        });
      }
      return;
    }
    if (end.scrolled()) return;
    reading.changed();
  };
  let sendIds: Set<string> | undefined;
  let layoutTarget: string | undefined | null = null;
  const savePosition = () => {
    if (!layoutTarget || !placed() || showingPreview) return;
    const anchors = activityReadingRows(scroller).visible();
    activityPositions.set(layoutTarget, { following: end.active(), anchors,
      after: activityPositionCursor(windowEvents, anchors), seq: activityAnchorSeq(windowEvents, anchors), expanded, more });
  };
  const resetTarget = () => {
    const target = displayTarget();
    if (layoutTarget === target) return;
    savePosition();
    layoutTarget = target;
    setLinkedHighlight(undefined);
    ownNavigation.reset(); setOwnReveal(undefined); setOwnPivot(undefined);
    const saved = activityPositions.get(target);
    setRestoring(saved && !saved.following ? saved : undefined);
    restoredPage = false; windowEvents = [];
    openingPages = 0; openingOldest = Infinity;
    // An explicit session switch ends its old selection. Do this before the
    // first new projection, so a held range cannot defer a cached first page.
    if (selectionInside()) document.getSelection()?.removeAllRanges();
    sendIds = undefined; setPlaced(false); setHistoryPlaced(false);
    motion.reset(); resetWheel(); setLayoutHeld(false); latestAfterScroll = false; toolOpenedDuringGesture = false;
    activityAll.delete(scroller);
    setExpanded(reconcile({}));
    setMore(reconcile({}));
    measuredContent.clear(); setMeasuring([]); setSelectionIndexes([]);
    heights.clear();
    virtualizer.measure();
    setFollowing(!restoring()); clearUnseen(); reading.reset(); newest = undefined;
    // Selection changes must place even when the next page has the same row count.
    if (restoring()) end.release(); else end.pin();
  };
  createEffect(on(displayTarget, resetTarget));
  createEffect(() => {
    const visit = linkedPosition(), row = s();
    if (!visit || source().readOnly || subagentOpen() || row?.key !== visit.key
      || !displayTarget() || source().target()?.id !== visit.key) return;
    setLinkedPosition(undefined);
    if (visit.run !== row.runId || visit.conversation !== row.conversationId || visit.expires < Date.now()) return;
    resetTarget();
    restoredPage = false;
    ownNavigation.reset(); setOwnReveal(undefined); setLinkedHighlight(undefined);
    end.release(); setFollowing(false);
    setRestoring({ following: false, exact: true, seq: visit.seq, rowId: visit.rowId, after: visit.seq === undefined ? undefined : visit.seq - 1,
      anchors: [], expanded: {}, more: {} });
  });
  // A full journal tail can shrink to a few messages in concise mode.
  // Without a scrollbar the usual near-top gesture cannot fetch older rows.
  // Wait for the summary (it has its own message window) and measured layout.
  createEffect(() => {
    const shown = source();
    const target = displayTarget();
    if (!target || !placed() || !view.loaded || !following() || restoring() || preview()
      || activityDetails() || layoutHeld() || measuring().length || subagentOpen()
      || openingPages >= OPENING_HISTORY_PAGES || !shown.summary() || shown.error() || shown.ended()
      || shown.hasEarlierNative?.() || shown.hasNewerNative?.() || !readsOlder(shown)) return;
    const events = shown.events();
    if (events.length < TAIL) return;
    // Live transcript messages have no journal seq. Mixed windows retain
    // arrival order, so earlier pages may appear after the newest rows.
    let oldest = Infinity, journalRows = 0;
    for (const event of events) {
      const seq = seqOf(event);
      if (seq === undefined) continue;
      oldest = Math.min(oldest, seq);
      journalRows++;
    }
    if (journalRows < TAIL || oldest <= 1 || oldest >= openingOldest) return;
    const frame = requestAnimationFrame(() => {
      if (target !== displayTarget() || !scroller.clientHeight || motion.active() || selectionInside()) return;
      if (scroller.scrollHeight > scroller.clientHeight + 1) {
        openingPages = OPENING_HISTORY_PAGES;
        return;
      }
      openingOldest = oldest;
      openingPages++;
      shown.loadOlder();
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });
  createEffect(() => {
    const saved = restoring();
    if (!saved || !view.loaded || measuring().length || !markdownReady()) return;
    const hasAnchor = saved.anchors.some(anchor => view.items.some(item => `item-${item.id}` === anchor.key));
    const shown = source();
    // A session visit starts with the newest tail. Re-read the saved
    // reading window once, using its cursor; never keep transcripts per session
    // or chase missing/expired rows through repeated older reads.
    const windowStart = activityPositionCursor(windowEvents, []);
    if (!hasAnchor && !restoredPage && saved.after !== undefined && windowStart !== undefined
      && saved.after < windowStart && readsOlder(shown)) {
      restoredPage = true;
      shown.loadOlder(saved.after);
      return;
    }
    if (shown.loadingOlder()) return;
    const target = displayTarget();
    const frame = requestAnimationFrame(() => {
      if (target !== displayTarget() || restoring() !== saved) return;
      let top: number | undefined, anchors = saved.anchors;
      for (const anchor of saved.anchors) {
        const offset = measuredOffset(anchor.key);
        if (offset !== undefined) { top = scroller.scrollTop + offset - anchor.offset; break; }
      }
      if (top === undefined) {
        // No saved row came back. The transcript around it changed, so never
        // restore its old pixel offset: put the nearest surviving message at
        // or before the saved top row at the top, still released. With none
        // left (a cleared or fully expired transcript), follow Latest.
        const key = (saved.exact ? exactActivityRow : activityNearestRow)(windowEvents, view.items.map(item => `item-${item.id}`), saved.seq, saved.rowId);
        const offset = key === undefined ? undefined : measuredOffset(key);
        if (key === undefined || offset === undefined) {
          if (saved.exact) toast("Zerus", tr("The linked message is unavailable. Showing the latest activity."));
          batch(() => { setRestoring(undefined); setFollowing(true); clearUnseen(); });
          reading.reset(); end.pin();
          return;
        }
        if (saved.exact) {
          clearTimeout(highlightTimer);
          setLinkedHighlight(key.slice(5));
          highlightTimer = setTimeout(() => setLinkedHighlight(undefined), 3000);
        }
        top = scroller.scrollTop + offset; anchors = [{ key, offset: 0 }];
      }
      scroller.scrollTo({ top, behavior: "instant" });
      virtualizer.scrollOffset = scroller.scrollTop;
      // The offset alone recomputes nothing. A scroll event reports a changed
      // offset only after this paint, and an unchanged one (a position clamped
      // at the end) never: recompute the window now, so the restored position
      // is never revealed with the previous window's rows (zerus-2n2vk).
      virtualizer.measure();
      reading.restore(anchors);
      batch(() => { setRestoring(undefined); setPlaced(true); });
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });
  createEffect(on([local, outbox, mainComposer], ([rows, queued, primary]) => {
    // An opening main composer has no queue snapshot yet. Its first loaded
    // snapshot is a baseline, not a new send that can dismiss a search hit.
    if (!subagentOpen() && !primary) { sendIds = undefined; return; }
    const sends = newLocalSends(sendIds, [...rows.map((row) => row.id), ...queued.map((row) => row.request_id)]);
    sendIds = sends.baseline;
    // Keep all queue IDs in the baseline through dispatch. A refresh or an
    // edit can introduce a new ID while the person is reading older replies.
    if (rows.some(row => sends.added.includes(row.id) && row.source !== "zerus_outbox"
      && row.source !== "zerus_terminal_status")) jumpToLatest();
  }));
  createEffect(on(createMemo(composer.queuedAnnouncement), queued => {
    if (queued && mainComposer()) jumpToLatest();
  }, { defer: true }));
  createEffect(on(preview, (match) => {
    ownNavigation.reset(); setOwnReveal(undefined); setOwnPivot(undefined);
    showingPreview = !!match;
    if (match) {
      setRestoring(undefined);
      setPlaced(true);
      motion.reset(); resetWheel(); setLayoutHeld(false); toolOpenedDuringGesture = false; end.release(); reading.reset(); setFollowing(false);
      centerSearchMatch();
    } else {
      setContextVisible(true);
      if (!restoring()) { setFollowing(true); end.pin(); }
    }
  }));
  function centerSearchMatch() {
    requestAnimationFrame(() => {
      if (!preview() || motion.active() || selectionInside()) return;
      const body = scroller.querySelector(".search-preview-body");
      const mark = body?.querySelector("mark");
      (mark ?? body)?.scrollIntoView({ block: mark ? "center" : "start", behavior: "instant" });
    });
  }
  // Events after the newest one seen count as new while the view does not follow (Qt's m_unseen).
  createEffect(on(() => source().events(), (events) => {
    const last = events.at(-1)?.seq;
    if (newest !== undefined && last !== undefined && last > newest && !following()) {
      let visible = 0, detailed = 0;
      for (let i = events.length - 1; i >= 0 && (events[i].seq ?? -Infinity) > newest; i--) {
        const event = events[i];
        if (isDetailedActivityEvent(event) || foldsIntoKeepWarm(event)) detailed++;
        else visible++;
      }
      setUnseenEvents(previous => ({ visible: previous.visible + visible, detailed: previous.detailed + detailed }));
    }
    if (last !== undefined) newest = last;
  }));

  const scope = createMemo(() => source().attachmentScope?.(), undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  // Rows can keep the same display key across a resume or a new conversation.
  // Keep the address in the host, mint a fresh opaque scope on each transition.
  const projection = createMemo(on([source, () => source().target(), scope, subagentOpen],
    ([, target]) => target ? Symbol() : undefined));
  const states = () => view.pane;
  // An unrelated catalog page must not invalidate each mounted preview.
  // The Activity source already identifies the exact computer and row.
  const fileSession = () => {
    const id = source().target()?.id;
    return id ? catalog.rows[id] : undefined;
  };
  const tasks = createMemo(() => !subagentOpen() && source().target()?.id === s()?.key
    ? recordedTasks(s(), source().summary()) : noTasks);
  // This Activity's Remove review: retired with it (zerus-5i2e5).
  const inboxScope = createInboxRemoveScope({
    ...inboxPorts,
    async remove(handle, run, conversation, message) {
      const target = displayTarget();
      const row = view.items.find(item => item.kind === "user" && item.inbox?.messageId === message
        && item.inbox?.run === run && item.inbox?.conversation === conversation);
      const reply = await inboxPorts.remove(handle, run, conversation, message);
      if (reply.outcome === "removed" && target === displayTarget()) {
        const previous = removedInbox();
        const prior = previous?.target === target ? previous : undefined;
        const requests = row?.id.startsWith("local-") ? [row.id.slice("local-".length)] : [];
        setRemovedInbox({ target, native: [...(prior?.native ?? []), message].slice(-64),
          requests: [...(prior?.requests ?? []), ...requests].slice(-64) });
      }
      return reply;
    },
  });
  return (
    <VoiceFeed.Provider value={voiceFeed}>
    <InboxScope.Provider value={inboxScope}>
    <OutboxScope.Provider value={{ rows: outbox, done: () => { focusTranscript(); },
      inbox: () => mainComposer() && s()?.cmd === "opencode"
        ? built().filter((item): item is ActivityItem => item.kind === "user" && !!item.inbox && !item.inherited) : [] }}>
    <ActivitySession.Provider value={fileSession}>
    <RecordedTasks.Provider value={tasks}>
    <TaskSession.Provider value={() => !props.source && !subagentOpen() && !source().readOnly && source().target()?.id === s()?.key ? s() : undefined}>
    <ActivityLayoutHeld.Provider value={layoutHeld}>
    <div class="activity" style={{ position: "relative" }}>
      <span class="sr-only" role="status">{mainComposer() && composer.queuedAnnouncement() ? tr("Queued in Zerus") : ""}</span>
      <Show when={!placed() && (showOpeningProgress() || openingControls())}>
        <div class="act-col" style={{ position: "absolute", inset: "0", "min-height": "0", "pointer-events": "none", "z-index": "1" }} role="status">
          <Show when={!openingControls()}><div class="act-label eyebrow">{tr("Recorded activity")}</div></Show>
          {/* Placement waits for a first page, which a shell session and a
              stalled read never have: their states show here, above the
              hidden column and its scroller, and take clicks (zerus-soudn). */}
          <Show when={!states().archived && !view.loaded} fallback={<div class="act-older hint">{tr("Reading activity…")}</div>}>
            <div classList={{ "act-pending": openingControls() }} style={{ "pointer-events": "auto" }}><ActivityPending source={source()} session={s()} /></div>
          </Show>
        </div>
      </Show>
      <LocalDeleteDialog />
      <RemoveQueuedDialog scope={inboxScope} />
      <LazyBoundary floating><SessionFileDialog /></LazyBoundary>
      <MediaViewerDialog />
      <ActivityTasks />
      <div class="act-scroll" ref={scroller} tabindex="-1" aria-busy={!placed()} onContextMenu={activityMenu} onScroll={onScroll} style={{ "overflow-anchor": "none" }}
        onMouseDown={holdContextSelection} onWheel={scrollIntent}
        onKeyDown={(e) => {
          if (e.defaultPrevented || (e.target as HTMLElement).closest("input,textarea,select,[contenteditable=true]")) return;
          const key = e.key.toLowerCase(), command = (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey;
          if (command && key === "a") { e.preventDefault(); selectActivityAll(scroller); return; }
          if (command && key === "c" && activityAll.get(scroller) && selectionCoversActivity(scroller)) {
            e.preventDefault();
            const text = activitySelectionText(scroller);
            if (text) copyText(text, tr("The selected text is on the clipboard"));
            return;
          }
          if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(e.key)
            && !(e.key === " " && (e.target as HTMLElement).closest("button,a"))) scrollIntent();
        }}
        onPointerDown={(e) => { if (e.button === 0 && !(e.target as HTMLElement).closest("button:not(.act-session-link),input,textarea,.col-edge")) {
          // The scrollbar releases follow. Selecting text merely pauses it;
          // the persistent range keeps ownership after pointerup.
          if (e.target === scroller) scrollIntent();
          else setLayoutHeld(true);
          motion.hold();
        } }}
        onTouchStart={() => { scrollIntent(); motion.hold(); }} onTouchMove={scrollIntent} onTouchEnd={() => motion.release()} onTouchCancel={() => motion.release()}>
        <div class="act-col" style={{ visibility: placed() ? "visible" : "hidden" }}>
          <Show when={!fullWidth()}><ColumnEdge /><ColumnEdge right /></Show>
          <Show when={source().summary()?.provider_history_notice === "Some inherited Codex history is unavailable."}>
            <div class="act-older hint">{tr("Some inherited Codex history is unavailable.")}</div>
          </Show>
          <Show when={subagentOpen()}>
            <div class="subagent-bar">
              <button class="btn small" onClick={() => setSubagentOpen(undefined)}><Icon name="arrow-right" size={12} style={{ rotate: "180deg" }} />{tr("Main activity")}</button>
              <b>{s()?.subagents?.find((k) => k.id === subagentOpen())?.name}</b>
              <span class="hint">{composer.view()?.subagent?.hint ?? tr("Loading subagent activity…")}</span>
            </div>
          </Show>
          <Show when={preview()}>{(p) => <section class="search-preview" aria-label={tr("Search result")}>
            <SearchNavigation context={contextVisible()} canShow={!!neighbours()} toggle={() => {
              setContextVisible((v) => !v); centerSearchMatch();
            }} />
            <For each={contextVisible() ? neighbours()?.before : undefined}>{message => <SearchContextMessage message={message} />}</For>
            <div class="act-label eyebrow">{tr("SEARCH RESULT — Saved message")}</div>
            <Show when={p().hit.content_truncated}><div class="hint">{tr("Excerpt around the match. This message is too long to display in full.")}</div></Show>
            {/* The message as Activity shows it, Markdown and links with the query marked (ActivityView.cpp:664, 1592-1605). */}
            <div class="search-preview-body">
              <HighlightQuery.Provider value={() => p().query}>
                <For each={searchHitItems(p().hit)}>{(item) => <Item item={item} projection={projection()} scope={scope()} sourceId={source().target()?.id} postersEnabled={false} expanded={item.kind === "tool" || item.kind === "tools"}
                  shown={(index) => hitMore()[outputKey(item.id, index)]} onMore={(index) => moreHit(item.id, index)} />}</For>
              </HighlightQuery.Provider>
            </div>
            <For each={contextVisible() ? neighbours()?.after : undefined}>{message => <SearchContextMessage message={message} />}</For>
          </section>}</Show>
          <Show when={!preview()}>
          <div class="act-history-header">
          {/* The two labels swap with "inherit", never "visible": a child set
              visible shows through the column that stays hidden until it is
              placed, so the loading heading was drawn twice (zerus-ig5q). */}
          <div class="act-label eyebrow" style={{ position: "relative", flex: "1", "min-width": "0" }}>
            <span style={{ visibility: source().loadingOlder() ? "hidden" : "inherit" }}>{tr("Recorded activity")}</span>
            <span class="act-older hint" style={{ position: "absolute", inset: "0", padding: "0", display: "flex", "align-items": "center", "justify-content": "center", "text-transform": "none", "letter-spacing": "normal", "font-weight": "normal", visibility: source().loadingOlder() ? "inherit" : "hidden" }} aria-hidden={!source().loadingOlder()}>{source().hasNewerNative?.() ? tr("Reading activity…") : tr("Reading earlier activity…")}</span>
          </div>
          <Show when={source().receiptError?.()}>{reason => <span role="status">{reason()}</span>}</Show>
          <Show when={source().inheritedError?.()}>{reason => <span role="status">{reason()}</span>}</Show>
          <Show when={source().nextReceiptCursor?.()}>
            <button type="button" class="btn small ghost" disabled={source().receiptLoading?.()} onClick={() => void source().loadEarlierReceipts?.()}>{tr("Earlier sent messages")}</button>
          </Show>
          <Show when={source().hasReceiptPage?.()}>
            <button type="button" class="btn small ghost" onClick={() => source().resetReceiptPage?.()}>{tr("Latest sent messages")}</button>
          </Show>
          <Show when={!source().olderDone() && (source().events().length > 0 || source().hasEarlierNative?.())}>
            <button type="button" class="btn small ghost act-read-older" disabled={source().loadingOlder()} onClick={() => source().loadOlder()}>{tr("Read earlier activity")}</button>
          </Show>
          <Show when={source().hasNewerNative?.()}>
            <button type="button" class="btn small ghost" disabled={source().loadingOlder()} onClick={() => source().loadNewerNative?.()}>{tr("Read newer activity")}</button>
            <button type="button" class="btn small ghost" onClick={jumpToLatest}>{tr("Latest")}</button>
          </Show>
          </div>
          <Show when={view.expired}>
            <div class="act-older hint">{tr("Older events have expired from the journal.")}</div>
          </Show>
          <Show when={!states().archived} fallback={<div class="notice"><Icon name="archive" size={14} /><div>{tr("This conversation is archived.")}</div></div>}>
            <Show when={openingVoice()}><ActivityPending source={source()} session={s()} /></Show>
            <Show when={view.loaded || openingVoice() || (!placed() && view.items.length && !openingQuestion())} fallback={<ActivityPending source={source()} session={s()} />}>
              <Show when={view.items.length} fallback={<Show when={!states().working}><div class="act-empty"><b>{empty().title}</b><p class="muted">{empty().text}</p></div></Show>}>
                {/* Reserve the current virtual extent through range swaps. Without
                    it, a synchronous layout between removing rows and updating
                    spacers makes WebKit clamp scrollTop even during a gesture.
                    A minimum still lets late, unmeasured content grow naturally. */}
                <div class="act-virtual" style={{ "min-height": `${virtualizer.getTotalSize()}px`, "margin-top": `${-wheelShift()}px` }}>
                  <div class="act-virtual-spacer" style={{ height: `${flow().padding}px` }} />
                  <div class="act-virtual-flow">
                  <For each={virtualKeys()}>{(id) => {
                    const item = () => byId().get(id);
                    // Solid writes data-index after this ref, so supply it before measuring.
                    return (
                      <div class="act-virtual-row" classList={{ "act-own-highlight": ownNavigation.highlight() === id || linkedHighlight() === id }} data-index={indexOf().get(id) ?? 0} data-start={flow().starts.get(id) ?? 0}
                        ref={(node) => {
                          const index = indexOf().get(id) ?? 0;
                          node.dataset.index = String(index);
                          const size = heights.get(id, measurementWidth);
                          if (size !== undefined) virtualizer.resizeItem(index, size);
                          virtualizer.measureElement(node);
                        }}
                        style={{ "margin-top": `${flow().margins.get(id) ?? 0}px` }}>
                        <Show when={item()}>{(it) => <Item item={it()} projection={projection()} scope={scope()} sourceId={source().target()?.id} postersEnabled={placed() && !pageHidden()} expanded={!!expanded[id]} onExpanded={(open) => expandItem(it(), open)}
                          shown={(index) => more[outputKey(id, index)]}
                          onMore={(index) => { heights.invalidate(id); setMore(outputKey(id, index), (more[outputKey(id, index)] ?? TOOL_OUTPUT.first) + TOOL_OUTPUT.step); }}
                          process={processLinks()} />}</Show>
                      </div>
                    );
                  }}</For>
                  </div>
                  <div class="act-virtual-spacer" style={{ height: `${Math.max(0, virtualizer.getTotalSize() - (virtualItems().at(-1)?.end ?? 0))}px` }} />
                </div>
              </Show>
            </Show>
            <Show when={states().working && s()?.caption === "Updating Codex"}>
              <div class="notice" role="status"><Icon name="refresh-cw" size={14} /><b>{tr("Updating Codex")}</b></div>
            </Show>
            <Show when={states().attention && s()?.caption === "Unlock project"}>
              <div class="notice warn">
                <Icon name="lock" size={14} />
                <div>{tr("The project launcher is waiting for Bitwarden in Terminal.")}</div>
                <button type="button" class="btn small" onClick={() => { terminal.opened(); setDetailTab("terminal"); }}>{tr("Open Terminal")}</button>
              </div>
            </Show>
            <Show when={states().attention && s()?.caption !== "Unlock project"}>
              <div class="notice warn"><Icon name="circle-alert" size={14} /><div><b>{captionText(s()?.caption ?? "")}.</b> {tr("Check Terminal for details.")}</div></div>
            </Show>
            <Show when={states().error}>
              <div class="notice danger"><Icon name="circle-alert" size={14} /><div><b>{captionText(s()?.caption ?? "")}.</b> {s()?.summary}</div></div>
            </Show>
            <Show when={states().offline}>
              <div class="notice warn"><Icon name="wifi-off" size={14} /><div><b>{tr("%1 is offline.", s()?.machine ?? "")}</b> {tr("This is the last activity received. It updates again when the machine reconnects.")}</div></div>
            </Show>
            <Show when={states().listDelayed}>
              <div class="notice" role="status">{tr("List update delayed")}</div>
            </Show>
            <Show when={states().ended}>
              <div class="notice"><Icon name="archive" size={14} /><div>{tr("This session left the list; its Activity stopped here.")}</div></div>
            </Show>
            <Show when={states().failure}>
              <div class="notice danger"><Icon name="circle-alert" size={14} /><div>{states().failure}</div></div>
            </Show>
          </Show>
          </Show>
          {/* Keep the live form mounted outside the virtual rows. Appends go
              above it and the same scroller owns both history and answers. */}
          <Show when={liveQuestions()}><QuestionSlot /></Show>
        </div>
      </div>
    </div>
    </ActivityLayoutHeld.Provider>
    </TaskSession.Provider>
    </RecordedTasks.Provider>
    </ActivitySession.Provider>
    {props.children}
    </OutboxScope.Provider>
    </InboxScope.Provider>
    </VoiceFeed.Provider>
  );
}
