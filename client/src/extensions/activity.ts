import { markdownReady, markdownTree } from "../ui/sessions/markdown";
import { MAX_REPLY_MEDIA, mediaReferences } from "../ui/sessions/media";
import { extensionEnabled, type ExtensionFor } from "./registry";

// Only the projected text of a mounted agent reply crosses this boundary.
// Synchronous processors return display data. Activity owns the row lifetime,
// session scope and preview requests, including cancellation on replacement.
type ReplyId = ExtensionFor<"activity.reply">;
interface ReplyAdditions {
  readonly media?: readonly string[];
}
type ReplyProcessor = (text: string) => ReplyAdditions;

const processors: Record<ReplyId, ReplyProcessor> = {
  "activity.reply-media": (text) => {
    markdownReady();
    return { media: mediaReferences(markdownTree(text)) };
  },
};
const ids = Object.keys(processors) as ReplyId[];
const warned = new Set<ReplyId>();

export function processActivityReply(text: string) {
  const media: string[] = [];
  for (const id of ids) {
    if (!extensionEnabled(id)) continue;
    try {
      for (const href of processors[id](text).media ?? []) {
        if (media.length >= MAX_REPLY_MEDIA) break;
        if (!media.includes(href)) media.push(href);
      }
    } catch {
      // Avoid logging reply contents or flooding the console on a long transcript.
      if (!warned.has(id)) {
        warned.add(id);
        console.warn("Activity reply processor failed", id);
      }
    }
  }
  return { media };
}
