// @vitest-environment happy-dom
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import * as bridge from "../../bridge";
import { restoreSettings, setSetting, settingsReady } from "../../store/settings";
import { AgentCards } from "./AgentAttachment";
import { GENUI, recordedTasks } from "./genui";
import { sessionTasks } from "./ChatGPTTasks";
import { inspectorCards } from "./inspector-cards";
import { Body, HighlightQuery } from "./MarkdownBody";
import { loadMarkdown } from "./markdown";
import type { Session } from "./types";

const session = { agent: "codex", runId: "run", conversationId: "thread", sessionId: "session" } as Session;
const id = "Automation_abc123";
const marker = (data: unknown) => GENUI + JSON.stringify(data) + "\ue201";
const ref = marker({ display_automation: { automation_id: id, title: "Not trusted", status: "completed" } });
const record = { id, title: "Check voice playback", status: "scheduled", recorded_ms: 1798580900000, next_ms: 1798614000000, repeating: false };
const summary = { run_id: "run", conversation_id: "thread", session_id: "session", codex_automations: [record] };
let dispose: (() => void) | undefined;
beforeAll(async () => { await loadMarkdown(); await settingsReady; });
afterEach(() => {
  dispose?.(); dispose = undefined; document.body.replaceChildren(); vi.restoreAllMocks(); restoreSettings();
});

function renderReply(text: string, query = "") {
  const [tasks, setTasks] = createSignal(recordedTasks());
  dispose = render(() => createComponent(AgentCards.Provider, {
    value: tasks, get children() { return createComponent(HighlightQuery.Provider, {
      value: () => query, get children() { return createComponent(Body, { text }); },
    }); },
  }), document.body);
  return setTasks;
}

it("keeps the answer, expands a reference and updates the same disclosure only from this run's native observation", () => {
  const copy = vi.spyOn(bridge, "copyVerbatim").mockResolvedValue();
  const update = renderReply("Reminder at **10:00**\n" + ref + "\n\nAfter");
  const button = document.querySelector<HTMLButtonElement>(".agent-attachment-summary")!;
  expect(document.querySelector("b")?.textContent).toBe("10:00");
  expect(document.body.textContent).toBe("Reminder at 10:00\nChatGPT taskAfter");
  expect(button.getAttribute("aria-expanded")).toBe("false");
  button.click();
  expect(document.body.textContent).toContain("No status recorded");
  document.querySelector<HTMLButtonElement>('[aria-label="Copy task ID"]')!.click();
  expect(copy).toHaveBeenCalledExactlyOnceWith(id);
  for (const mismatch of [{ run_id: "other" }, { session_id: "other" }, { conversation_id: "other" }]) {
    update(recordedTasks(session, { ...summary, ...mismatch }));
    expect(document.querySelector("time")).toBeNull();
  }
  update(recordedTasks(session, summary));
  expect(button.getAttribute("aria-expanded")).toBe("true");
  expect(button.textContent).toContain(record.title);
  expect(button.textContent).toContain("Scheduled");
  expect(document.querySelector("time")?.getAttribute("datetime")).toBe("2026-12-30T07:00:00.000Z");
  expect(document.body.textContent).toContain("Last recorded");
  expect(document.body.textContent).toContain("One-time task");
  update(recordedTasks(session, { ...summary, codex_automations: [{ ...record, status: "paused" }] }));
  expect(button.textContent).toContain("Paused");
  update(recordedTasks(session, { ...summary, codex_automations: [{ ...record, status: "completed", last_ms: 1798614060000 }] }));
  expect(button.textContent).toContain("Completed");
  expect(button.querySelector("time")?.getAttribute("datetime")).toBe("2026-12-30T07:01:00.000Z");
  button.click();
  expect(document.body.textContent).not.toContain(id);
});

it("keeps examples and partial output literal and unknown attachments inert", () => {
  const raw = marker({ custom: "<img src=x> https://example.com" });
  renderReply(["\x60" + ref + "\x60", "\x60\x60\x60\n" + ref + "\n\x60\x60\x60", raw, ref.slice(0, -1)].join("\n\n"));
  expect(document.querySelectorAll(".agent-attachment")).toHaveLength(1);
  expect(document.querySelector("code")?.textContent).toBe(ref);
  expect(document.querySelector("pre")?.textContent).toBe(ref);
  expect(document.body.textContent).toContain(ref.slice(0, -1));
  expect(document.body.textContent).not.toContain("example.com");
  document.querySelector("button")!.click();
  expect(document.body.textContent).toContain(raw);
  expect(document.querySelector("img, a, iframe, script")).toBeNull();
});

it("leaves a marker literal outside an agent reply", () => {
  dispose = render(() => createComponent(Body, { text: ref }), document.body);
  expect(document.body.textContent).toBe(ref);
  expect(document.querySelector("button")).toBeNull();
});

it("keeps a large response readable and refuses forged task IDs or data", () => {
  const invalid = marker({ display_automation: { automation_id: "https://example.com" } });
  const set = renderReply("Long reply. ".repeat(12000) + "\n\n" + ref + "\n\n" + invalid);
  set(recordedTasks(session, { ...summary, codex_automations: [{ ...record, title: "bad\u202e" }] }));
  expect(document.querySelectorAll(".agent-attachment")).toHaveLength(2);
  expect(document.querySelector("time, a, [data-status]")).toBeNull();
  expect(document.body.textContent).not.toContain("display_automation");
});

it("reveals search hits on task IDs and scopes a list to recorded tasks", () => {
  const update = renderReply(ref + "\n\n" + marker({ list_automations: {} }), "abc123");
  update(recordedTasks(session, summary));
  expect(document.querySelector("mark")?.textContent).toBe("abc123");
  document.querySelectorAll<HTMLButtonElement>(".agent-attachment-summary")[1].click();
  expect(document.querySelectorAll('[data-status="scheduled"]')).toHaveLength(2);
});

it("groups the provider and hook copies, excludes unrelated messages and links the latest reply", async () => {
  const msg = { type: "AgentMessage", detail: ref, message_id: "msg_1", source: "codex_transcript", at: 1 };
  const data = { ...summary, provider_messages: [msg] };
  const other = { ...msg, detail: marker({ display_automation: { automation_id: "Automation_other" } }) };
  const hook = { type: "Stop", seq: 5, at: 1, detail: ref };
  const rows = sessionTasks(session, data, [hook, ...[
    { type: "UserMessage" }, { type: "PostToolUse" }, { agent_id: "child" }, { inherited_from: "parent" },
    { run_id: "other" }, { conversation_id: "other" }, { detail: "\x60" + other.detail + "\x60" },
    { detail: "[" + other.detail + "](https://example.com)" },
  ].map((extra, i) => ({ ...other, message_id: "other" + i, at: i + 12, ...extra }))]);
  expect([...rows.keys()]).toEqual([id]);
  expect(rows.get(id)?.rowId).toBe("s5");
  expect(sessionTasks(session, data, []).get(id)?.rowId).toBe("pcodex_transcript:AgentMessage:msg_1");
  expect(sessionTasks(session, data, [hook, { ...hook, at: 12, seq: 44 }]).get(id)?.rowId).toBe("s44");
  expect(sessionTasks(session, { ...data, run_id: "new" }, [hook]).size).toBe(0);
  const visit = vi.fn();
  dispose = render(() => createComponent(inspectorCards.automations, { read: () => rows, visit }), document.body);
  expect(document.querySelector(".icard-title")?.textContent).toBe("ChatGPT tasks");
  document.querySelector<HTMLButtonElement>(".agent-attachment-visit")!.click();
  expect(visit).toHaveBeenCalledExactlyOnceWith("s5");
  await setSetting("extensions/session.claude-loops", false, { persist: false });
  expect(document.querySelector(".icard")).toBeNull();
});
