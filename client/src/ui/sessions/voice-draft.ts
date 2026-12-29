import { createContext, createMemo, createSignal } from "solid-js";
import type { SessionVoice } from "../../store/voice";
import type { MediaMessage, TranscriptItem } from "./types";
import { mediaMessage, timeText } from "./transcript";


/** Scoped to one live Activity and its mounted composer. Only the native
 * composer's own preview is allowed to expose actions or local bytes. */
export function createVoiceFeed(scope: () => {handle: number; key: string; run: string; conversation: string; offline: boolean} | undefined) {
  const [driver, setDriver] = createSignal<SessionVoice>();
  const preview = createMemo(() => {
    const current = driver()?.shown();
    return current?.id && current.preview && !current.video_preview ? current : undefined;
  });
  // Only a live automatic send creates an outgoing row. Keep its identity
  // during submission, never reconstruct a countdown from saved metadata.
  type Outgoing = { voice: SessionVoice; owner: NonNullable<ReturnType<typeof scope>>; row: MediaMessage };
  const attempt = createMemo<Outgoing | undefined>(previous => {
    const v = preview(), voice = driver();
    if (!v || !voice || v.combined) return;
    if (v.clips && (v.clips.length !== 1 || v.clips[0].id !== v.id)) return;
    const same = previous?.voice === voice && previous.row.draftId === v.id && previous.row.draftKey === v.key;
    if (v.state === "submitting") return same ? previous : undefined;
    if (v.state !== "preview" || v.countdown == null) return;
    if (same) return previous;
    const owner = scope();
    if (!owner || owner.key !== v.key) return;
    const createdAt = Date.now() / 1000;
    return { voice, owner, row:{
      id:"v" + v.id, kind:"media", media:"voice", state:"uploading",
      draftKey:v.key, draftId:v.id, createdAt, at:timeText(createdAt),
      durationMs:v.duration_ms ?? v.clips?.[0]?.duration_ms ?? 0,
      waveform:v.waveform ?? v.clips?.[0]?.waveform ?? [],
    }};
  });
  const outgoing = createMemo(() => {
    const active = attempt(), current = scope();
    if (!active || !current) return;
    const { owner, row } = active;
    if (current.key === owner.key && current.handle === owner.handle
        && current.run === owner.run && current.conversation === owner.conversation) return row;
  });
  // Bridge the receipt until the owner's Activity snapshot takes over.
  const draft = createMemo<MediaMessage | undefined>(() => {
    const receipt = driver()?.receipt();
    if (receipt && typeof receipt.id === "string" && typeof receipt.created_at === "number") {
      const current = scope();
      if (current && current.conversation === receipt.conversation_id && current.run === receipt.run_id) {
        const media = mediaMessage({ voice:receipt, at:receipt.created_at, message_id:receipt.id }, "v" + receipt.id);
        return { ...media, draftKey:current.key, draftId:receipt.id };
      }
    }
    return outgoing();
  });
  type Review = (id: string, seconds: number) => void;
  let review: Review | undefined;
  return {
    attach(voice: SessionVoice) {
      setDriver(voice);
      return () => setDriver(current => current === voice ? undefined : current);
    },
    draft, scope,
    inActivity(voice: SessionVoice) {
      return driver() === voice && !!outgoing();
    },
    onReview(open: Review) {
      review = open;
      return () => { if (review === open) review = undefined; };
    },
    listen(voice: SessionVoice, id: string, seconds: number) {
      if (driver() !== voice || outgoing()?.draftId !== id || !review) return false;
      voice.stopCountdown();
      review(id, seconds);
      return true;
    },
    session() {
      const current = driver();
      return current?.shown()?.key === scope()?.key ? current : undefined;
    },
    driverFor(item: MediaMessage) {
      const current = preview();
      if (!current || current.key !== scope()?.key || item.inherited) return;
      if (!item.delivery && item.draftId === current.id && item.draftKey === current.key && outgoing()?.draftId === current.id) return driver();
      // A receipt can exist while clearing the local copy failed. Keep the
      // original driver's Check action so it can finish that cleanup.
      if (current.state === "uncertain" && item.delivery?.id === current.id && item.delivery.run === scope()?.run
        && item.delivery.conversation === scope()?.conversation) return driver();
    },
  };
}

export const VoiceFeed = createContext<ReturnType<typeof createVoiceFeed>>();

/** Keep one row anchored where the recording ended as more activity arrives.
 * The native receipt takes over the same key even before the draft is cleared. */
export function voiceInsertion() {
  let anchor: { id: string; key: string; last?: string; adopted?: boolean } | undefined;
  return (items: TranscriptItem[], key?: string, draft?: MediaMessage): TranscriptItem[] => {
    if (!draft || !key || key !== draft.draftKey) { anchor = undefined; return items; }
    if (anchor?.id !== draft.id || anchor.key !== key) anchor = { id:draft.id, key, last:items.at(-1)?.id };
    if (anchor.adopted) return items;
    if (items.some(row => row.id === draft.id || (row.kind === "media" && !row.inherited && row.file?.request_id === draft.draftId))) {
      anchor.adopted = true;
      return items;
    }
    const position = anchor.last ? items.findIndex(row => row.id === anchor!.last) : -1;
    const result = items.slice();
    result.splice(anchor.last && position < 0 ? items.length : position + 1, 0, draft);
    return result;
  };
}
