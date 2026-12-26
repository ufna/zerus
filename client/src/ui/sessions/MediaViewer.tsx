import { For, Show, createEffect, createSignal, onCleanup, onMount, untrack } from "solid-js";
import { closeMediaViewer, copyMediaImage, mediaTile, mediaUrl, mediaViewer, openMedia, openMediaExternally, previewMedia, type MediaScope, type MediaViewerFile } from "../../store/media";
import { MEDIA_TILE, mediaClock, mediaFailure, mediaKind, mediaName, mediaNote } from "./media";
import { attachVideo, previewFrame, type VideoSource } from "./activity-video";
import { Icon } from "../lib/icons";
import { tr } from "../../i18n";

// Media previews (a 320 x 180 tile per picture, animation or video an agent
// names, its name on a dark strip and a play mark on a video) and the media
// viewer (a picture or animation at
// up to 1280 x 860, or a player with Pause/Play, a position slider and the
// time). Images copy through the same file grant as the viewer.

function VideoFrame(props: VideoSource & { failed: () => void }) {
  let canvas!: HTMLCanvasElement;
  onMount(() => onCleanup(previewFrame(canvas, props, props.failed)));
  return <canvas ref={canvas} aria-hidden="true" />;
}

function MediaTile(props: { scope: MediaScope; href: string; quiet?: boolean }) {
  const [broken, setBroken] = createSignal(false);
  const [visible, setVisible] = createSignal(false);
  // A quiet guess can already be missing at mount. A later explicit retry
  // can restore its button without remounting this tile.
  const observe = (button: HTMLButtonElement) => {
    let active = true;
    onCleanup(() => { active = false; setVisible(false); });
    if (typeof IntersectionObserver === "undefined") { setVisible(true); return; }
    const observer = new IntersectionObserver(([entry]) => { if (active) setVisible(entry.isIntersecting); });
    observer.observe(button);
    onCleanup(() => observer.disconnect());
  };
  createEffect(() => {
    const scope = props.scope, href = props.href;
    if (visible()) {
      const cancel = untrack(() => previewMedia(scope, href));
      if (cancel) onCleanup(cancel);
    }
  });
  const tile = () => mediaTile(props.scope, props.href);
  const kind = () => tile()?.kind && tile()!.kind !== "none" ? tile()!.kind! : mediaKind(props.href);
  const url = () => tile()?.state === "ready" && tile()?.token ? mediaUrl(tile()!.token!) : "";
  createEffect(() => { url(); setBroken(false); });
  const note = () => broken() ? mediaFailure(kind()) : mediaNote(tile(), props.scope.machine);
  const manual = () => tile()?.state === "click";
  const name = () => tile()?.name || mediaName(props.href);
  // A guessed picture (a tool group's) that is not on this computer is not
  // shown: only a picture the agent named says "Not found".
  const hidden = () => props.quiet && tile()?.state === "error" && (tile() as { code?: string } | undefined)?.code === "missing";
  return (
    <Show when={!hidden()}>
    <button ref={observe} disabled={!tile() || tile()?.state === "loading"} class="media-tile" classList={{ manual: manual(), video: kind() === "video", empty: !url() || broken() }} data-media={props.href}
      style={{ width: `${MEDIA_TILE.width}px`, height: `${MEDIA_TILE.height}px` }} title={props.href}
      aria-label={manual() ? tr("Download %1", name()) : kind() === "video" ? tr("Play %1", name()) : tr("Open %1", name())} onClick={() => openMedia(props.scope, props.href)}>
      <Show when={url() && !broken()}>
        <Show when={kind() === "video"} fallback={<img src={url()} alt="" draggable={false} onError={() => setBroken(true)} />}>
          <Show when={visible() && url()} keyed>
            {(src) => <VideoFrame url={src} token={tile()!.token!} size={tile()?.size ?? 0} failed={() => setBroken(true)} />}
          </Show>
        </Show>
      </Show>
      <Show when={manual()}><span class="media-download"><Icon name="download" size={16} />{tr("Download")}</span></Show>
      <Show when={kind() === "video" && !manual()}><span class="media-play" aria-hidden="true"><svg viewBox="0 0 48 48" width="44" height="44"><path d="M18 12L36 24L18 36Z" /></svg></span></Show>
      <Show when={note()}><span class="media-note">{note()}</span></Show>
      <span class="media-name ell">{name()}</span>
    </button>
    </Show>
  );
}

/** The previews under a message or a tool group. */
export function MediaStrip(props: { scope: MediaScope | undefined; refs: readonly string[]; quiet?: boolean }) {
  return (
    <Show when={props.scope && props.refs.length}>
      <div class="media-strip"><For each={props.refs}>{(href) => <MediaTile scope={props.scope!} href={href} quiet={props.quiet} />}</For></div>
    </Show>
  );
}

function Player(props: { file: MediaViewerFile }) {
  let video!: HTMLVideoElement;
  const [playing, setPlaying] = createSignal(false);
  const [position, setPosition] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [error, setError] = createSignal(false);
  onMount(() => {
    const detach = attachVideo(video, props.file, () => {
      detach();
      setError(true);
    });
    onCleanup(detach);
  });
  return (
    <div class="media-player">
      <Show when={!error()} fallback={<div class="media-broken" role="status">{tr("This video cannot be played.")}</div>}>
        <video ref={video} class="media-video" playsinline
          onPlaying={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => setPlaying(false)}
          onLoadedMetadata={(e) => setDuration(Number.isFinite(e.currentTarget.duration) ? e.currentTarget.duration * 1000 : 0)}
          onTimeUpdate={(e) => setPosition(e.currentTarget.currentTime * 1000)} />
        <div class="media-controls">
          <button class="btn small" data-media-play disabled={!duration()} onClick={() => { if (video.paused) void video.play().catch(() => {}); else video.pause(); }}>{playing() ? tr("Pause") : tr("Play")}</button>
          <input type="range" class="media-position" aria-label={tr("Seek")} disabled={!duration()} min={0} max={Math.max(1, Math.round(duration()))} value={Math.round(position())}
            onInput={(e) => { video.currentTime = Number(e.currentTarget.value) / 1000; }} />
          <span class="media-time tabular">{mediaClock(position())} / {mediaClock(duration())}</span>
        </div>
      </Show>
    </div>
  );
}

const copyChord = () => document.documentElement.dataset.platform === "macos" ? "⌘C" : "Ctrl+C";

// A page-level menu would be inert behind the modal viewer. Use the same
// top layer as a dropdown inside a dialog and keep Escape local to the menu.
function PictureMenu(p: { x: number; y: number; copy: () => void; close: () => void }) {
  let layer!: HTMLDialogElement;
  let menu!: HTMLDivElement;
  onMount(() => {
    layer.showModal();
    menu.style.left = Math.max(8, Math.min(p.x, innerWidth - menu.offsetWidth - 8)) + "px";
    menu.style.top = Math.max(8, Math.min(p.y, innerHeight - menu.offsetHeight - 8)) + "px";
    window.addEventListener("blur", p.close);
    onCleanup(() => { window.removeEventListener("blur", p.close); layer.close(); });
  });
  return (
    <dialog class="dropdown-layer" ref={layer} aria-label={tr("Copy image")}
      onCancel={(e) => { e.preventDefault(); e.stopPropagation(); p.close(); }}
      onClick={(e) => { if (e.target === layer) p.close(); }}>
      <div ref={menu} class="menu" role="menu" data-shortcut-context="none">
        <button class="menu-item" role="menuitem" onClick={p.copy}>
          <Icon name="copy" size={14} />{tr("Copy image")}<span class="kbd">{copyChord()}</span>
        </button>
      </div>
    </dialog>
  );
}

/** The media viewer, an in-app dialog. */
export function MediaViewerDialog() {
  return (
    <Show when={mediaViewer()} keyed>
      {(file) => {
        let dialog: HTMLDialogElement | undefined;
        const [broken, setBroken] = createSignal(false);
        const picture = file.kind === "image" || file.kind === "animation";
        const [loaded, setLoaded] = createSignal(false);
        const [menu, setMenu] = createSignal<{ x: number; y: number }>();
        const [state, setState] = createSignal<"idle" | "copying" | "copied" | "changed" | "failed">("idle");
        const ready = () => picture && loaded() && !broken() && state() !== "copying";
        let reset: ReturnType<typeof setTimeout> | undefined;
        onCleanup(() => clearTimeout(reset));
        const copy = async () => {
          if (!ready() || mediaViewer() !== file) return;
          setMenu(undefined);
          clearTimeout(reset);
          setState("copying");
          try {
            await copyMediaImage(file);
            if (mediaViewer() !== file) return;
            setState("copied");
            reset = setTimeout(() => setState("idle"), 1800);
          } catch (error) {
            if (mediaViewer() === file) setState(error === "changed" ? "changed" : "failed");
          }
        };
        // Some system Edit menus send a copy event directly. Leave selected
        // text alone and consume the key before it can also dispatch copy.
        const shortcut = (e: KeyboardEvent | ClipboardEvent) => {
          if (!picture || e.defaultPrevented) return;
          if ("key" in e && (e.isComposing || e.altKey || e.shiftKey || e.metaKey === e.ctrlKey ||
              (e.code !== "KeyC" && e.key.toLowerCase() !== "c"))) return;
          const selection = document.getSelection();
          if (selection && !selection.isCollapsed && dialog?.contains(selection.anchorNode)) return;
          e.preventDefault();
          e.stopPropagation();
          if (!("repeat" in e && e.repeat)) void copy();
        };
        const previous = document.activeElement;
        onMount(() => dialog?.showModal());
        onCleanup(() => { dialog?.close(); if (previous instanceof HTMLElement && previous.isConnected) previous.focus(); });
        const title = () => tr("%1 — Zerus", file.name);
        return (
          <dialog class="dlg media-viewer" ref={dialog} aria-label={title()} data-kind={file.kind} onKeyDown={shortcut} onCopy={shortcut}
            onCancel={(event) => { event.preventDefault(); closeMediaViewer(); }} onClose={() => { if (mediaViewer() === file) closeMediaViewer(); }}>
            <div class="dlg-head"><Icon name={file.kind === "video" ? "video" : "image"} size={18} class="accent" /><h2 class="ell">{title()}</h2><span class="grow" />
              <button class="icon-btn" aria-label={tr("Close")} onClick={closeMediaViewer}><Icon name="x" size={16} /></button></div>
            <div class="dlg-body media-body">
              <Show when={file.kind === "video"} fallback={
                <Show when={!broken()} fallback={<div class="media-broken">{tr("This picture cannot be shown.")}</div>}>
                  <img class="media-picture" src={file.url} alt={file.name} draggable={false}
                    onLoad={() => setLoaded(true)} onError={() => { setMenu(undefined); setBroken(true); }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      if (ready()) setMenu({ x: e.clientX, y: e.clientY });
                    }} />
                </Show>
              }><Player file={file} /></Show>
            </div>
            <Show when={menu()} keyed>
              {(point) => <PictureMenu x={point.x} y={point.y} copy={copy} close={() => setMenu(undefined)} />}
            </Show>
            <div class="dlg-foot">
              <span class="grow media-copy-status" classList={{ ell: state() === "copied", error: state() === "changed" || state() === "failed" }} role="status">
                {state() === "copied" ? tr("Copied") : state() === "changed" ? tr("The image changed or is no longer available. Reopen it and try again.")
                  : state() === "failed" ? tr("Could not copy the image.") : ""}
              </span>
              <Show when={picture}>
                <button class="btn" data-media-copy title={tr("Copy image") + " (" + copyChord() + ")"} disabled={!ready()} onClick={copy}>
                  <Icon name={state() === "copied" ? "check" : "copy"} size={14} />{tr("Copy image")}
                </button>
              </Show>
              <button class="btn" data-media-external onClick={() => openMediaExternally(file)}>{tr("Open in default app")}</button>
              <button class="btn primary" onClick={closeMediaViewer}>{tr("Close")}</button>
            </div>
          </dialog>
        );
      }}
    </Show>
  );
}
