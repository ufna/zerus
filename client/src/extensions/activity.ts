import { markdownReady, markdownTree, MAX_SOURCE } from "../ui/sessions/markdown";
import { MAX_REPLY_MEDIA, mediaReferences, toolMedia } from "../ui/sessions/media";
import { extensionEnabled, type ExtensionFor } from "./registry";

// The host issues new, opaque identities on a change of source or row mount.
// Neither the routing key nor even an event ID (which can include prompt text)
// crosses the boundary. Revisions are local to that mount, never journal seqs.
export interface ActivityRevision {
  readonly source: symbol;
  readonly row: symbol;
  readonly revision: number;
}

// A replay covers only the eligible results of one loaded tool group. Its
// offsets are local to this projection. No inference about journal coverage,
// native sequence gaps, running work or completion follows from the last page.
export type HistoryGap = "excerpt" | "events" | "text" | "output" | "overload" | "failure";
interface ToolHistoryPage {
  readonly identity: ActivityRevision;
  readonly offset: number;
  readonly results: readonly { readonly tool: string; readonly detail: string }[];
  readonly gaps: readonly HistoryGap[];
  readonly more: boolean;
}

export const toolMediaProcessor = {
  id: "activity.tool-media" satisfies ExtensionFor<"activity.history">,
  process: (page: ToolHistoryPage) => toolMedia(page.results),
} as const;

interface ActivityReply {
  readonly identity: ActivityRevision;
  readonly text: string;
}

// Only the projected text of a mounted agent reply crosses this boundary.
// Synchronous processors return display data. Activity owns the row lifetime,
// session scope and preview requests, including cancellation on replacement.
type ReplyId = ExtensionFor<"activity.reply">;
interface ReplyAdditions {
  readonly media?: readonly string[];
}
type ReplyProcessor = (reply: ActivityReply) => ReplyAdditions;

const processors: Record<ReplyId, ReplyProcessor> = {
  "activity.reply-media": ({ text }) => {
    markdownReady();
    return { media: mediaReferences(markdownTree(text)) };
  },
};
const ids = Object.keys(processors) as ReplyId[];
const warned = new Set<ReplyId>();

export function processActivityReply(reply: ActivityReply) {
  const media: string[] = [];
  if (reply.text.length > MAX_SOURCE) return { media };
  for (const id of ids) {
    if (!extensionEnabled(id)) continue;
    try {
      for (const href of processors[id](reply).media?.slice(0, MAX_REPLY_MEDIA) ?? []) {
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
