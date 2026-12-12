// Real Activity and Composer components with a local synthetic conversation.
// Use ?skin=zerus-light for light mode, ?stress for wide Markdown and ?tools for disclosure.
import { render } from "solid-js/web";
import { batch, createSignal } from "solid-js";
import { applyBatch, toSession } from "../store/catalog";
import { setSelectedKey } from "../store/ui";
import { emptyBatch, type ActivityEvent, type ComposerView, type LocalMessage, type ViewRow, type WaitingMessage } from "../types";
import { applySkin, skin } from "../skin/runtime";
import type { ActivitySource } from "../store/activitySource";
import "../ui/styles/base.css";
import "../ui/styles/app.css";
import "../ui/styles/detail.css";
import "../ui/styles/client.css";
import "../ui/styles/motion.css";

const params = new URLSearchParams(location.search);
const stress = params.has("stress");
const tools = params.has("tools");
const touchTools = params.get("tools") === "touch";
const sendTransition = params.has("send-transition");
const row: ViewRow = {
  name: "claude/example/release-review", agent: "claude", state: "running", status: "ready", caption: "Ready",
  run_id: "preview-run", conversation_id: "preview-conversation", cwd: "/example/release-review",
};
const key = "run:preview-run";
const event = (seq: number, type: string, detail: string, extra?: Partial<ActivityEvent>): ActivityEvent => ({
  seq, type, detail, source: "claude_transcript", message_id: `preview-${seq}`, at: 1793001600 + seq * 73, ...extra,
});
const events = [
  event(1, "UserMessage", "Can you check whether the desktop release is ready?"),
  event(2, "AgentMessage", "The desktop smoke tests passed. I’m checking the migration separately because it runs only for existing installations.\n\n"
    + "**Passed**\n\n- A clean install opens Activity and loads the newest messages.\n- Updating preserves drafts and keeps existing sessions running."),
  event(3, "UserMessage", "Please verify the migration against an existing profile and give me the exact result."),
  event(4, "Notification", "The previous build is available for comparison.", { origin: "peer_message", sender: "release-check" }),
  event(5, "AgentMessage", "The migration completed successfully against the existing profile. All five saved drafts reopened, and the reading position stayed in place.\n\n"
    + "The build is ready for **Dev**. I recorded the result in the release checklist."),
  ...(stress ? [
    event(6, "UserMessage", "Review ".repeat(18) + "example/session/migration-check-".repeat(4)),
    event(7, "AgentMessage", "The Markdown below keeps its own scroll when the pane is narrow.\n\n"
      + "| Check | Expected | Result | Platform | Profile | Evidence |\n|---|---|---|---|---|---|\n| Migration | Drafts retained | Passed | Linux | Existing | Local |\n\n"
      + "```text\n" + "very-long-example-path/".repeat(12) + "\n```"),
  ] : []),
  ...(tools ? [
    event(8, "PreToolUse", "Checking the migration checklist", { tool: "Read" }),
    event(9, "PostToolUse", "Opened docs/release-checklist.md", { tool: "Read" }),
    event(10, "PostToolUse", "Updated docs/release-checklist.md", { tool: "apply_patch" }),
    event(11, "PostToolUse", Array.from({ length: 10 }, (_, index) => `Migration check ${index + 1} passed`).join("\n"), { tool: "Bash" }),
  ] : []),
];
const [previewEvents, setPreviewEvents] = createSignal(events);
const source: ActivitySource = {
  target: () => ({ id: toSession("", key, row).key }), events: previewEvents, summary: () => ({ conversation_id: row.conversation_id }),
  loaded: () => true, loadingOlder: () => false, olderDone: () => true,
  ended: () => false, error: () => undefined, loadOlder: () => {}, readOnly: !sendTransition,
};
const view: ComposerView = {
  handle: 1, key: "\nclaude/example/release-review", loaded: true, rev: 1, text_epoch: 1, text: "", position: 0, anchor: 0,
  question: null, input_visible: true, queue: null, attachments: [], removed: null, attaching: false,
  sending: false, waiting: null, uncertain: false, status: "", status_error: false, can_send: false,
  send_label: { source: "Send" }, available: true, unavailable_reason: "", block_reason: null, attachments_available: true, attachments_reason: "",
  session_status: "", session_status_error: false, session_blocks_input: false, inspect_error: false,
  cache: { visible: true, tone: "success", label: "Cache ~22m", short_label: "~22m" }, cache_warning: "", cache_details: "",
  context: { visible: true, tone: "success", text: "28% (57.4k/205k)", tooltip: "Context used", warning: false, percent: 28, accessible_name: "Context used" },
  local: [], cancel_send: false, compacting: false,
  clear: { enabled: false, dismiss: false, title: "", text: "", confirm: "", run: "preview-run", conversation: "preview-conversation",
    cache_enabled: false, running: false, reason: "", cache_reason: "" },
};
let copiedText: string | undefined;
Object.assign(window, { __TAURI_INTERNALS__: {
  transformCallback: () => 1,
  invoke: async (name: string, args?: { text?: string }) => {
    if (name === "copy_verbatim") copiedText = args?.text;
    return name === "composer_open" ? view
      : name === "voice_support" || name === "voice_video" ? { available: false, reason: "" } : null;
  },
} });
const report = (value: unknown) =>
  (window as unknown as { webkit?: { messageHandlers: { result: { postMessage(value: string): void } } } })
    .webkit?.messageHandlers.result.postMessage(JSON.stringify(value));
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

async function run() {
  applySkin(skin());
  if (!sendTransition) document.documentElement.dataset.reduceMotion = "1";
  applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }], upserts: [{ computer: "", key, row }] });
  setSelectedKey(toSession("", key, row).key);
  const { loadMarkdown } = await import("../ui/sessions/markdown");
  if (tools) await (await import("../store/settings")).setSetting("workspace/activityDetailedOutput", true, { persist: false });
  await loadMarkdown();
  const { ActivityView, following } = await import("../ui/sessions/Activity");
  const { Composer } = await import("../ui/sessions/Composer");
  const { composer } = await import("../store/composer");
  composer.apply(view);
  const root = document.getElementById("root")!;
  render(() => <>
    <header class="preview-title">release-review</header>
    <div class="detail-tabs preview-tabs"><strong>Activity</strong><span class="muted">Terminal</span><span class="muted">Details</span></div>
    <section class="activity-wrap" style={{ "--col": "800px" }}>
      <ActivityView source={source}>
        <div class="cmp-col"><Composer /></div>
      </ActivityView>
    </section>
  </>, root);
  const end = performance.now() + 5000;
  while (root.querySelector(".act-scroll")?.getAttribute("aria-busy") !== "false" && performance.now() < end) await sleep(20);
  await sleep(120);
  const column = root.querySelector(".act-scroll .act-col")!.getBoundingClientRect();
  const scroller = root.querySelector(".act-scroll")!;
  const users = [...scroller.querySelectorAll(".act-msg.k-user")];
  const user = users[0], agent = root.querySelector(".act-msg.k-agent")!;
  const failures: string[] = [];
  const near = (a: number, b: number) => Math.abs(a - b) <= 1;
  const paintFrame = () => new Promise(resolve => requestAnimationFrame(() => setTimeout(resolve, 0)));
  const timeRight = column.right - 12;
  const probe = document.createElement("span");
  probe.hidden = true;
  root.append(probe);
  const themeColor = (token: string) => {
    probe.style.backgroundColor = `var(--z-color-${token})`;
    return getComputedStyle(probe).backgroundColor;
  };
  const tile = themeColor("tile"), bubbleColor = themeColor("bubble"), surface = themeColor("surface");
  probe.remove();
  if ([...users, agent].some(message => {
    const bounds = message.getBoundingClientRect();
    return !near(bounds.left, column.left) || !near(bounds.right, column.right)
      || getComputedStyle(message).backgroundColor !== (message === agent ? tile : bubbleColor);
  })) failures.push("Messages use full-width cards with the original colors");
  if (getComputedStyle(root).backgroundColor !== surface
    || [...root.querySelectorAll(".activity-wrap, .activity")].some(el => getComputedStyle(el).backgroundColor !== "rgba(0, 0, 0, 0)")
    || getComputedStyle(root.querySelector(".act-msg.k-system")!).backgroundColor !== tile)
    failures.push("Activity uses the original background and notice color");
  const replyBody = agent.querySelector(".act-body")!;
  const body = replyBody.getBoundingClientRect();
  if (body.left <= column.left || !near(body.right, timeRight)) failures.push("Agent response uses the padded card");
  if (!replyBody.previousElementSibling?.matches("header.act-message-head")
    || agent.querySelector(".act-message-head > b")?.textContent !== "Agent")
    failures.push("The reply header names the agent");
  for (const message of [user, agent]) {
    const time = message.querySelector(".act-message-head > b + .act-time")?.getBoundingClientRect();
    const author = message.querySelector(".act-message-head > b")!.getBoundingClientRect();
    const button = message.querySelector<HTMLButtonElement>(".act-copy");
    const copy = button?.getBoundingClientRect();
    if (!time || !near(time.left, author.right + 8)) failures.push("The timestamp is next to the sender");
    if (!copy || !time || !near(copy.right, timeRight) || !near((copy.top + copy.bottom) / 2, (time.top + time.bottom) / 2))
      failures.push("Copy is in the top-right corner of the message card");
    if (button && matchMedia("(hover: hover)").matches && !message.matches(":hover") && getComputedStyle(button).opacity !== "0")
      failures.push("Copy is hidden until hover or keyboard focus");
  }
  const otherTimes = () => [...scroller.querySelectorAll(".act-time")].filter(el => !el.closest(".act-msg:is(.k-user, .k-agent)"));
  if (otherTimes().some(el => !near(el.getBoundingClientRect().right, timeRight))) failures.push("Notices and tools share a date alignment");
  for (const [message, original] of [[user, events[0].detail], [agent, events[1].detail]] as const) {
    message.querySelector<HTMLButtonElement>(".act-copy")?.click();
    await Promise.resolve();
    if (copiedText !== original) failures.push("Copy uses the original message text");
  }
  if (!user.querySelector("header + .act-body")) failures.push("User metadata belongs to the card");
  if (scroller.scrollWidth !== scroller.clientWidth) failures.push("Transcript has horizontal overflow");
  if (stress && [...root.querySelectorAll(".act-table-wrap, .act-code")].filter(el => el.scrollWidth > el.clientWidth).length < 2)
    failures.push("Wide Markdown does not own its horizontal scroll");
  const traces: Record<string, { top: number; height: number; width: number; gap: number }[]> = {};
  if (sendTransition) {
    const request = "00000000-0000-4000-8000-000000000001";
    const files = params.has("with-file") ? [{
      name: "overview.png", reference: "[Image #1]", mime: "image/png", bytes: 2048, request_id: request, index: 0,
    }] : [];
    const history = Array.from({ length: 96 }, (_, index) => event(index + 1, "AgentMessage",
      `Earlier reply ${index + 1}: ` + "The release checklist is up to date. ".repeat(index % 10 + 1),
      { message_id: `earlier-${index}`, at: 1793001000 + index }));
    setPreviewEvents([...history, ...events.map(row => ({ ...row, seq: row.seq! + history.length }))]);
    await sleep(250);
    const pending: LocalMessage = {
      id: request,
      text: "### Please check\n\n- Migration\n- Recovery\n\nSend the exact results.",
      status: "sending", attachments: files,
      run_id: row.run_id!, conversation_id: row.conversation_id!, submitted_at: 1793002600,
      error: "", uncertain: false, message_id: null, submitted_text: null, source: "zerus_claude_outbox", voice: null,
    };
    const outgoing = () => document.getElementById(`item-local-${pending.id}`)!;
    const watch = async (label: string, target: () => HTMLElement | null, sameHeight?: number) => {
      const frames: (typeof traces)[string] = [];
      traces[label] = frames;
      for (let frame = 0; frame < 10; frame++) {
        await paintFrame();
        const bounds = target()?.getBoundingClientRect();
        if (bounds) frames.push({ top: bounds.top, height: bounds.height, width: bounds.width,
          gap: scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight });
      }
      const last = frames.at(-1);
      if (!last || !frames.every(frame => near(frame.top, last.top) && near(frame.height, sameHeight ?? last.height)
        && near(frame.width, last.width) && Math.abs(frame.gap) <= 1))
        failures.push(`${label}: card changed position or size after it appeared`);
      return last;
    };
    const waiting: WaitingMessage = {
      request_id: pending.id, run_id: pending.run_id, conversation_id: pending.conversation_id, queued_at: pending.submitted_at,
      state: "waiting", preview: pending.text, text: pending.text, attachments: files,
    };
    const nextDraft = { ...view, text_epoch: 2, text: "The next draft", offers_outbox: true };
    composer.apply({ ...nextDraft, rev: 2, waiting_in_zerus: [waiting] });
    const queued = await watch("Queued", outgoing);
    const original = outgoing();
    const send = root.querySelector<HTMLButtonElement>(".cmp-send")!;
    const sendAppearance = () => {
      const style = getComputedStyle(send), rect = send.getBoundingClientRect();
      return [style.opacity, style.backgroundColor, style.color, rect.x, rect.y, rect.width, rect.height].join("/");
    };
    const beforeReservation = sendAppearance();
    if (send.disabled) failures.push("Send accepts a draft while the earlier message is waiting");
    composer.apply({ ...nextDraft, rev: 3, waiting_in_zerus: [{ ...waiting, state: "reserved" }] });
    await watch("Checking delivery", outgoing, queued?.height);
    if (outgoing().querySelector(".act-stamp")?.textContent?.trim() !== "Checking delivery")
      failures.push("The reserved card shows the delivery check");
    if (!send.disabled || sendAppearance() !== beforeReservation)
      failures.push("Send stays in place and keeps its appearance during the reservation");
    composer.apply({ ...view, rev: 4, text_epoch: 3, local: [pending] });
    await watch("Sending", outgoing, queued?.height);
    const bubble = outgoing().querySelector(".act-body")!;
    const before = bubble.getBoundingClientRect();
    const date = outgoing().querySelector(".act-time")!.textContent;
    if (outgoing().querySelector(".act-stamp")?.textContent !== "Sending…") failures.push("Outgoing message shows the pending status");
    composer.apply({ ...view, rev: 5, local: [{ ...pending, status: "sent" }] });
    await watch("Sent", outgoing, queued?.height);
    const after = bubble.getBoundingClientRect();
    const stamp = outgoing().querySelector(".act-stamp");
    if (stamp?.textContent !== "Sent" || stamp.getAttribute("title") !== "Submitted to terminal"
      || outgoing().querySelector(".act-time")?.textContent !== date || outgoing().querySelector(".act-body") !== bubble
      || !near(before.width, after.width) || !near(before.height, after.height) || !near(before.top, after.top))
      failures.push("Changing the send status keeps the bubble and date in place");
    batch(() => {
      setPreviewEvents(previous => [...previous, event(history.length + 12, "UserPromptSubmit", pending.text, {
        source: "hgs_delivery", message_id: pending.id, run_id: pending.run_id, conversation_id: pending.conversation_id,
        at: pending.submitted_at, claude_queued_outbox: true, attachments: files,
      })]);
      composer.apply({ ...view, rev: 6, local: [] });
    });
    await watch("In history", outgoing, queued?.height);
    if (original !== outgoing() || outgoing().querySelector(".act-receipt")?.textContent !== "Sent"
      || (scroller.textContent?.match(/Send the exact results\./g) ?? []).length !== 1)
      failures.push("The history receipt updates the original card in place");
    setPreviewEvents(previous => [...previous, event(history.length + 13, "AgentMessage",
      "### Migration\n\nThe verification passed.\n\n- Saved drafts reopened.\n- Existing sessions kept running.", { at: pending.submitted_at + 20 })]);
    await watch("New reply", () => scroller.querySelector<HTMLElement>(".act-virtual-row:last-child > .act-msg.k-agent"));
    scroller.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -180 }));
    scroller.scrollBy({ top: -180, behavior: "instant" });
    await sleep(350);
    const visible = [...scroller.querySelectorAll<HTMLElement>(".act-virtual-row")];
    const edge = scroller.getBoundingClientRect().top;
    const anchor = visible.find(item => item.getBoundingClientRect().bottom > edge);
    const position = anchor?.getBoundingClientRect().top;
    setPreviewEvents(previous => [...previous, event(history.length + 14, "AgentMessage", "A later reply while reading.",
      { at: pending.submitted_at + 120 })]);
    for (let frame = 0; frame < 10; frame++) {
      await paintFrame();
      if (!anchor?.isConnected || position === undefined || !near(anchor.getBoundingClientRect().top, position) || following()) {
        failures.push("A new reply must keep the reading position while Latest is released");
        break;
      }
    }
  }
  if (tools) {
    const header = root.querySelector<HTMLButtonElement>(".act-tools-head")!;
    const before = header.getBoundingClientRect();
    if (touchTools) {
      header.dispatchEvent(new Event("touchstart", { bubbles: true }));
      header.dispatchEvent(new Event("touchend", { bubbles: true }));
    }
    header.click();
    if (touchTools) setPreviewEvents(previous => [...previous, event(12, "AgentMessage", "The release checklist is up to date.")]);
    await sleep(450);
    const after = header.getBoundingClientRect(), output = root.querySelector(".act-tool-events")?.getBoundingClientRect();
    if (header.getAttribute("aria-expanded") !== "true" || !output || output.top < after.bottom || Math.abs(after.top - before.top) > 1 || following())
      failures.push(`Tools did not expand below a stable heading (${before.top} → ${after.top})`);
    if (otherTimes().some(el => !near(el.getBoundingClientRect().right, timeRight))) failures.push("Expanded tools share the date alignment");
    header.scrollIntoView({ block: "start", behavior: "instant" });
    await sleep(100);
  }
  report({ failures, traces });
}
void run().catch(error => report({ failures: [String(error)] }));
