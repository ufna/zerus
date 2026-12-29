import { describe, expect, it } from "vitest";
import { jumpButton, searchContext, searchHitItems } from "./search-hit";
import type { SearchHit } from "../../store/content-search-model";
import type { ActivityItem } from "./types";

// zerus-5wmh.13.17.5 (ActivityView.cpp:1592-1636): a shown search hit renders
// as Activity renders the message, and the jump button reads Back to latest
// activity while it shows.
const hit = (event: SearchHit["event"], truncated = false): SearchHit => ({ name: "codex/demo/api", run_id: "r", conversation_id: "c", archive_id: "", message_id: "m",
  at: 1_793_000_000, role: "assistant", snippet: "", event, content_truncated: truncated, session: null, group: "" });

describe("a shown search hit", () => {
  it("is the message as Activity shows it: Markdown for a reply, with Copy unless it is only an excerpt", () => {
    const [reply] = searchHitItems(hit({ seq: 1, type: "AgentMessage", at: 1_793_000_000, detail: "Use **needle** here" })) as ActivityItem[];
    expect(reply).toMatchObject({ kind: "agent", body: "Use **needle** here" });
    expect(reply.excerpt).toBeFalsy();
    const [excerpt] = searchHitItems(hit({ seq: 1, type: "AgentMessage", at: 1_793_000_000, detail: "…needle…" }, true)) as ActivityItem[];
    expect(excerpt).toMatchObject({ kind: "agent", excerpt: true });
    const [prompt] = searchHitItems(hit({ seq: 1, type: "UserPromptSubmit", at: 1_793_000_000, detail: "find the needle" })) as ActivityItem[];
    expect(prompt).toMatchObject({ kind: "user", body: "find the needle" });
    const [tool] = searchHitItems(hit({ seq: 1, type: "PostToolUse", tool: "Bash", at: 1_793_000_000, detail: "needle output" })) as ActivityItem[];
    expect(tool.kind).toBe("tool");
  });

  it("keeps the jump button as Back to latest activity while a search hit shows, even when following", () => {
    expect(jumpButton({ following: true, unseen: 0, searchShown: false })).toEqual({ enabled: false, caption: "Jump to latest activity" });
    expect(jumpButton({ following: false, unseen: 3, searchShown: false })).toEqual({ enabled: true, caption: "Jump to latest activity (3 new)" });
    expect(jumpButton({ following: true, unseen: 0, searchShown: true })).toEqual({ enabled: true, caption: "Back to latest activity" });
    expect(jumpButton({ following: false, unseen: 2, searchShown: true })).toEqual({ enabled: true, caption: "Back to latest activity" });
  });
});

it("uses the exact loaded message for context and skips child, peer and tool records", () => {
  const item = { ...hit({ type: "AgentMessage", detail: "result" }), message_id: "match" };
  const events = [{ type: "UserPromptSubmit", detail: "earlier" }, { type: "AgentMessage", agent_id: "child", detail: "foreign" },
    { type: "AgentMessage", message_id: "match", detail: "result" }, { type: "PostToolUse", detail: "tool" },
    { type: "UserPromptSubmit", origin: "peer_message", detail: "peer" }, { type: "UserPromptSubmit", detail: "later" }];
  expect(searchContext(events, item)).toEqual({ before: [{ mine: true, text: "earlier" }], after: [{ mine: true, text: "later" }] });
  expect(searchContext(events.slice(3), item)).toBeUndefined();
  expect(searchContext([...events, events[2]], item)).toBeUndefined();
});

it("keeps verified history around an old excerpt even when Activity is empty", () => {
  const context = { before: [{ mine: true, at: 1, text: "ask" }], after: [{ mine: false, at: 3, text: "answer" }] };
  const item = { ...hit({ type: "AgentMessage", detail: "…result…" }, true), context };
  expect(searchContext([], item)).toBe(context);
  expect(searchContext([{ type: "AgentMessage", message_id: "m", detail: "different" }], item)).toBe(context);
});

it("limits the legacy Activity fallback to two messages per side in reading order", () => {
  const events = ["one", "two", "three", "match", "four", "five", "six"]
    .map((detail, i) => ({ type: "AgentMessage", detail, message_id: String(i), at: i }));
  const context = searchContext(events, { ...hit(events[3]), message_id: "3" });
  expect(context?.before.map(row => row.text)).toEqual(["two", "three"]);
  expect(context?.after.map(row => row.text)).toEqual(["four", "five"]);
});

it("renders a sanitized tool result as a tool rather than an agent reply", () => {
  const item = hit({ type: "AgentMessage", detail: "result" });
  expect(searchHitItems({ ...item, category: "output" })[0].kind).toBe("tool");
});
