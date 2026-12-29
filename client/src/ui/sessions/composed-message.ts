import type { ActivityItem, ItemAttachment } from "./types";
import type { ActivityEvent } from "../../types";
import type { VoiceClip } from "../../store/voice";

export function terminalFileName(name: string, index: number) {
  return `${String(index + 1).padStart(2, "0")}-${name.replace(/[^A-Za-z0-9._-]/gu, "_").slice(0, 100)}`;
}

// Composed recordings have no numbered reference. The terminal appends
// their instructions after the transcript. Rebuild the complete submission
// from the original card, using the final path only for string comparison.
// Playback always uses the receipt's request and attachment index.
export function recordingEchoMatches(item: ActivityItem, receipt: ActivityEvent): boolean {
  const files = item.attachments;
  const raw = receipt.submitted_text, originals = receipt.attachments;
  if (typeof raw !== "string" || !raw || !item.body || !files?.length || files.length !== originals?.length
    || !files.at(-1)?.recordingBytes || !splitRecordings(item)) return false;
  const suffix = "\n\nRead the attached file at ";
  const last = raw.lastIndexOf(suffix);
  if (last < 0) return false;
  let path: unknown;
  try { path = JSON.parse(raw.slice(last + suffix.length)); } catch { return false; }
  if (typeof path !== "string" || !/(?:^|[\\/])attachments[\\/]message-[A-Za-z0-9]+[\\/][^\\/]+$/.test(path)) return false;
  const dir = path.slice(0, Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
  const refs = new Map<string, number>();
  const instructions: string[] = [];
  for (const [index, file] of files.entries()) {
    const saved = originals[index], ref = saved.reference;
    if (file.name !== saved.name || file.mime !== saved.mime || typeof ref !== "string"
      || (file.recordingBytes && saved.bytes !== file.recordingBytes)) return false;
    if (ref) {
      if (file.recordingBytes || refs.has(ref) || !/^\[(Image|File) #[1-9]\d{0,8}\]$/.test(ref)
        || ref.startsWith("[Image ") !== file.mime.startsWith("image/")) return false;
      refs.set(ref, index);
    }
    const verb = file.mime.startsWith("image/") ? "Inspect the attached image at" : "Read the attached file at";
    instructions.push(`${verb} ${JSON.stringify(dir + terminalFileName(file.name, index))}`);
  }
  // Match attachments::ordered_parts, including repeated or removed labels.
  const used = new Set<number>();
  let expected = item.body.replace(/\[(?:Image|File) #[1-9]\d{0,8}\]/g, ref => {
    const index = refs.get(ref);
    if (index === undefined || used.has(index)) return ref;
    used.add(index);
    return `${ref} (${instructions[index]})`;
  });
  originals.forEach((file, index) => {
    if (!used.has(index)) expected += "\n\n" + (file.reference ? file.reference + " " : "") + instructions[index];
  });
  return expected === raw;
}

/** Both the card's copy button and Select All use the authored content.
 * Preserve ordinary attachments and any labels the author typed. */
export function forMessageCopy(item: ActivityItem): ActivityItem {
  const parts = splitRecordings(item);
  if (!parts) return item;
  const body = [parts.item.body, ...parts.clips.map(clip => clip.transcript)].filter(Boolean).join("\n\n");
  return { ...parts.item, body };
}

// Recognition text travels as ordinary input. Only collapse the complete,
// length-checked suffix paired with the generated recordings, in order.
// Partial receipts and older clients keep readable text and ordinary files.
export function splitRecordings(item: ActivityItem) {
  if ((item.kind !== "user" && item.kind !== "receipt") || item.bodyTruncated || !item.body || !item.attachments?.length) return;
  const files = item.attachments;
  const start = files.findIndex(file => file.recordingBytes != null);
  if (start < 0 || files.length - start > 5) return;
  const clips: (VoiceClip & { file:ItemAttachment })[] = [];
  const bytes = new TextEncoder().encode(item.body);
  const decoder = new TextDecoder("utf-8", {fatal:true});
  let end = bytes.length;
  try {
    for (let i=files.length-1; i>=start; --i) {
      const file = files[i];
      const video = file.mime === "video/mp4";
      const match = video
        ? /^zerus-video-([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})-([1-9]\d{0,4})-([1-9]\d{2,4})\.mp4$/.exec(file.name)
        : /^zerus-voice-([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})-([1-9]\d{0,4})-([0-9a-f]{32})\.wav$/.exec(file.name);
      if (!match || !file.recordingBytes || !Number.isSafeInteger(file.recordingBytes) || clips.some(clip => clip.id === match[1])) return;
      if (video) {
        if (files.length - start !== 1 || Number(match[3]) > 60000 || file.recordingBytes < 1 || file.recordingBytes > 10 * 1024 * 1024) return;
      } else if (file.mime !== "audio/wav" || file.recordingBytes < 3244 || file.recordingBytes > 3840044) return;
      const label = (video ? "Video " : "Voice ") + (i-start+1) + "\n";
      const from = end - Number(match[2]);
      if (from < label.length || decoder.decode(bytes.subarray(from-label.length,from)) !== label) return;
      const transcript = decoder.decode(bytes.subarray(from,end));
      const waveform = video ? [] : Array.from(match[3]).flatMap(d => [parseInt(d,16)*17,parseInt(d,16)*17]);
      clips.unshift({id:match[1],file,transcript,waveform,duration_ms:video ? Number(match[3]) : Math.floor((file.recordingBytes-44)/32)});
      end = from-label.length;
      if (end || i>start) {
        if (end<2 || bytes[end-1]!==10 || bytes[end-2]!==10) return;
        end-=2;
      }
    }
    return {item:{...item,body:decoder.decode(bytes.subarray(0,end)), attachments:start ? files.slice(0,start) : undefined}, clips};
  } catch { return; }
}
