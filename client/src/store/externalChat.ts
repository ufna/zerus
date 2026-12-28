import { createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { externalChat, onChatExport, type ChatScope, type ChatBinding, type ChatCommand, type ChatForum, type ChatSelection, type ChatView } from "../bridge";
import { machineCards } from "./machines";
import type { Session } from "../ui/sessions/types";
import type { Messenger } from "../extensions/messaging";
import { tr, trNoop } from "../i18n";

export function scopeLabel(scope: ChatScope) {
  return scope === "global" ? tr("All projects") : scope === "project" ? tr("Project override") : tr("Session override");
}

export type ChatTarget = { title: string; inactive?: boolean; selection: ChatSelection };
export const [chatTarget, setChatTarget] = createSignal<ChatTarget>();

const [linksRevision, setLinksRevision] = createSignal(0);
const refreshLinks = () => setLinksRevision(n => n + 1);

function watchExports(changed: () => void) {
  const stop = onChatExport(changed).catch(() => undefined);
  onCleanup(() => { void stop.then(unlisten => unlisten?.()); });
}

type Link = { provider: Messenger; binding: ChatBinding };
type Destination = { provider: Messenger; forum: ChatForum };
export function automaticFor(forum: ChatForum, project: string) {
  const override = forum.overrides?.[project];
  return typeof override === "boolean" ? override : !!forum.automatic;
}
const targetKey = (host: string, session: string, conversation: string) => JSON.stringify([host, session, conversation]);

/** One bounded local snapshot per enabled adapter, shared by every row and the strip. */
export function createChatBadges(providers: () => readonly Messenger[]) {
  watchExports(refreshLinks);
  const [index, setIndex] = createSignal<{
    machines: Map<string, Link>; aliases: Map<string, Link>; projects: Map<string | null, Destination>;
  }>();
  createEffect(() => {
    linksRevision();
    let stale = false;
    onCleanup(() => { stale = true; });
    const enabled = providers();
    if (!enabled.length) { setIndex(undefined); return; }
    void Promise.all(enabled.map(async provider => {
      const view = await externalChat(provider.id, { op: "bindings" }).catch(() => undefined);
      return { provider, view };
    })).then(groups => {
      if (stale) return;
      const machines = new Map<string, Link>(), aliases = new Map<string, Link>();
      const projects = new Map<string | null, Destination>();
      for (const { provider, view } of groups) {
        for (const binding of view?.bindings ?? []) {
          const { computer, machine, session, conversation } = binding;
          machines.set(targetKey(machine, session, conversation), { provider, binding });
          aliases.set(targetKey(computer, session, conversation), { provider, binding });
        }
        for (const forum of view?.forums ?? []) projects.set(forum.project, { provider, forum });
      }
      setIndex({ machines, aliases, projects });
    });
  });
  function session(row: Session) {
    const links = index();
    if (!links || !row.sessionId || !row.conversationId) return;
    // A resumed run keeps the binding. A different machine behind the same alias does not.
    const machine = machineCards[row.computer]?.machine_id;
    const link = machine
      ? links.machines.get(targetKey(machine, row.sessionId, row.conversationId))
      : links.aliases.get(targetKey(row.computer, row.sessionId, row.conversationId));
    return link?.provider.settings.visible() ? link : undefined;
  }
  function project(id: string) {
    const projects = index()?.projects;
    const dest = projects?.get(id) ?? projects?.get(null);
    return dest?.provider.settings.visible() ? dest : undefined;
  }
  return { session, project };
}

// The settings form loads lazily, after the session dialog has closed.
// Consume this navigation hint once, when its provider mounts.
let revealProgress: string | undefined;
export function showProgressOnOpen(provider: Messenger) {
  revealProgress = provider.id;
}

/** One screen owns one short-lived pairing. Never persist its ticket or the user's token. */
export function createChatView(provider: Messenger, selection?: ChatSelection) {
  const focusProgress = !selection && revealProgress === provider.id;
  if (!selection) revealProgress = undefined;
  const [view, setView] = createSignal<ChatView>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [tested, setTested] = createSignal(false);
  const [confirming, setConfirming] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let closed = false, generation = 0;
  const request = (command: ChatCommand) => externalChat(provider.id, command, selection);
  const cancel = (ticket: string) => void request({ op: "cancel", ticket }).catch(() => undefined);

  async function run(command: ChatCommand, refresh = false) {
    if (busy() || closed) return;
    clearTimeout(timer);
    const attempt = ++generation;
    if (!refresh) {
      setBusy(true);
      setError("");
      setTested(false);
    }
    try {
      const result = await request(command);
      if (closed) {
        if (result.pending && (command.op === "connect" || command.op === "select" || command.op === "select_forum")) cancel(result.pending);
        return;
      }
      if (attempt !== generation) return;
      if (refresh && view()?.pending && !result.pending && !result.binding && (!result.account || !!selection || !!view()?.account))
        setError(tr("Pairing expired. Start again."));
      if (refresh && view()?.binding !== result.binding) setConfirming(false);
      if (refresh && view()?.binding) setError("");
      setView(result);
      setTested(command.op === "test");
    } catch (reason) {
      if (closed || attempt !== generation) return;
      // Only fixed native errors are returned. The token must not be echoed.
      setError(chatError(provider, reason));
      if (["unlink", "disconnect", "confirm", "cancel", "dismiss", "export", "private_topic", "move_topic", "updates", "forum_updates", "group_progress", "update_defaults", "sync_profile", "voice", "automatic", "inherit_automatic", "remove_forum", "open_forum"].includes(command.op))
        setView(await request({ op: "status" }).catch(() => undefined));
    } finally {
      // Unlink can remove the binding even if leaving the group fails.
      if (["confirm", "unlink", "disconnect", "export", "private_topic", "move_topic", "remove_forum", "automatic", "inherit_automatic"].includes(command.op)) refreshLinks();
      if (!closed && attempt === generation) {
        setBusy(false);
        if (!refresh) setConfirming(false);
        const state = view();
        if (state?.binding || state?.profile?.status === "syncing" || (state?.pending && !state.candidate && !state.group))
          timer = setTimeout(() => void run({ op: "status" }, true), state.binding ? 2500 : 900);
        else if (state?.pending && state.expires_in_ms != null)
          timer = setTimeout(() => void run({ op: "status" }, true), state.expires_in_ms + 100);
      }
    }
  }

  onMount(() => void run({ op: "status" }));
  watchExports(() => { if (!view()?.pending) void run({ op: "status" }, true); });
  onCleanup(() => {
    closed = true;
    clearTimeout(timer);
    const pending = view()?.pending;
    if (pending) cancel(pending);
  });
  const problem = () => error() || (view()?.problem ? chatError(provider, view()?.problem) : "");
  return { view, busy, problem, tested, confirming, setConfirming, run, focusProgress };
}

// Translate only known messages. An arbitrary IPC error may contain a credential.
const commonErrors = [
  trNoop("Message not sent. Zerus could not verify an empty input line. Open Terminal, check for a draft or dialog, then resend here."),
  trNoop("Message not sent. Answer the pending request in Zerus, then resend here."),
  trNoop("Message not sent. The agent is busy. Resend when it is ready."),
  trNoop("Zerus declined the message. Open the session and check Activity and Terminal before resending."),
  trNoop("External Chat is active in another Zerus window."),
  trNoop("External Chat is unavailable for this agent."),
  trNoop("Resume this session before connecting an external chat."),
  trNoop("Unlock the credential store and retry removing the saved token."),
  trNoop("Activity history changed. Reconnect External Chat."),
  trNoop("Sending stopped because the original message changed or is unavailable. Reconnect External Chat."),
  trNoop("Answer the pending request in Zerus first."),
  trNoop("Could not save external chat state. Delivery stopped."),
  trNoop("Could not read the attachment in Zerus."),
  trNoop("Delivery is uncertain. Check Activity before resending."),
  trNoop("Delivery is uncertain. Check both chats before resending."),
  trNoop("Disconnect an external chat before adding another."),
  trNoop("This connection is paused. Disconnect and pair again."),
  trNoop("Pairing expired. Start again."),
  trNoop("The connection changed. Open the dialog again."),
  trNoop("The conversation changed. Disconnect and pair again."),
  trNoop("The session is unavailable."),
  trNoop("The session or conversation changed. Reconnect External Chat."),
  trNoop("This group or session is already connected."),
  trNoop("Unlock the system credential store and test the connection."),
  trNoop("Zerus could not send this message. Check the session."),
];

export function chatError(provider: Messenger, reason: unknown): string {
  const known = commonErrors.find(error => error === reason) ?? provider.errors.find(error => error === reason);
  return known ? tr(known) : tr("External chat is unavailable.");
}
