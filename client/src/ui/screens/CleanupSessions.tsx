import { For, Show, createMemo, createSignal, onCleanup } from "solid-js";
import { catalog, computerConnected } from "../../store/catalog";
import { closeCleanup } from "../../store/terminationCleanup";
import { setDetailTab, setPage, setSelectedKey } from "../../store/ui";
import { tr } from "../../i18n";
import { allowedOp, archivesOnTerminate, snapshotOf, terminates } from "../sessions/actions-ui";
import { statusCaption } from "../sessions/SessionCard";
import { sameInstance } from "../sessions/selection";
import type { Session } from "../sessions/types";

/** Inspections contain names, not session handles. Keep unresolved names
 * visible, and never pick a duplicate or an archive as the live session. */
export function cleanupSessionLookup(names: () => readonly string[], computers: () => readonly string[]) {
  const index = createMemo(() => {
    const wanted = new Set(names()), hosts = new Set(computers());
    const matches = new Map<string, Session | null>();
    if (wanted.size && hosts.size) {
      for (const row of Object.values(catalog.rows)) {
        if (row.archiveId || row.state === "archived" || !hosts.has(row.computer) || !wanted.has(row.name)) continue;
        matches.set(row.name, matches.has(row.name) ? null : row);
      }
    }
    return matches;
  });
  return (name: string) => index().get(name) ?? undefined;
}

function active(row: Session) {
  return row.state === "running" && row.processState === "running" && row.status !== "offline" && computerConnected(row.computer);
}

function describe(row: Session | undefined) {
  if (!row) return tr("Session status unavailable");
  if (row.state === "running" && (row.status === "offline" || !computerConnected(row.computer))) return tr("Offline");
  if (active(row)) return tr("Active session — %1", statusCaption(row, false));
  if (row.state === "running" && row.processState === "unverified") return tr("Session availability unverified");
  if (row.state === "paused" || row.state === "stopped" || row.state === "saved") return tr("Saved session");
  return statusCaption(row, false);
}

export function canReviewStop(row: Session | undefined, path: string) {
  return !!row && active(row) && !!row.runId && !!row.conversationId && terminates(row) && archivesOnTerminate(row) && allowedOp(row, "terminate")
    && row.gitWorktree !== false && !!path && (row.gitRoot || row.cwdCanonical || row.cwdPath) === path;
}

export function CleanupSessions(props: {
  names: string[];
  path: string;
  session: (name: string) => Session | undefined;
  archive?: (names: string[]) => void;
  disabled: boolean;
  canReview: boolean;
}) {
  const [opening, setOpening] = createSignal(false);
  const [error, setError] = createSignal("");
  let closed = false;
  onCleanup(() => { closed = true; });
  const open = (name: string) => {
    const row = props.session(name);
    if (!row) return;
    closeCleanup();
    setSelectedKey(row.key);
    setDetailTab("activity");
    setPage("sessions");
  };
  const stop = async (name: string) => {
    const row = props.session(name);
    const path = props.path, remove = props.names.length === 1;
    if (opening() || props.disabled || !props.canReview || !row || !canReviewStop(row, path)) return;
    const before = snapshotOf(row);
    setOpening(true);
    setError("");
    try {
      const { reviewFolderStop } = await import("../sessions/ActionDialogs");
      if (closed) return;
      const live = props.session(name);
      if (props.disabled || !props.canReview || props.path !== path || remove !== (props.names.length === 1)
        || !live || live.key !== before.key || live.computer !== before.computer || !sameInstance(before, live)
        || !canReviewStop(live, path) || !reviewFolderStop(live, { path, remove, onRemove: closeCleanup })) {
        setError(tr("This session is unavailable or has changed. Check the folder again."));
      }
    } catch (e) { if (!closed) setError(String(e)); }
    finally { if (!closed) setOpening(false); }
  };
  return <>
    <ul class="cleanup-sessions"><For each={props.names}>{name => {
      const row = () => props.session(name);
      return <li>
        <div class="cleanup-identity">
          <strong classList={{ warn: !!row() && active(row()!) }} role="status">{describe(row())}</strong>
          <bdi dir="auto">{name}</bdi>
        </div>
        <div class="cleanup-session-actions">
          <button type="button" class="btn small" disabled={opening() || !row()} onClick={() => open(name)}>{tr("Open")}</button>
          <Show when={props.canReview && canReviewStop(row(), props.path)} fallback={
            <Show when={props.archive && row()?.state !== "running"}>
              <button type="button" class="btn small" disabled={props.disabled || !row()} onClick={() => props.archive?.([name])}>{tr("Archive…")}</button>
            </Show>
          }>
            <button type="button" class="btn small danger" disabled={props.disabled || opening()} onClick={() => void stop(name)}>
              {props.names.length === 1 ? tr("Stop and remove folder…") : tr("Stop and archive…")}
            </button>
          </Show>
        </div>
      </li>;
    }}</For></ul>
    <Show when={error()}><div role="alert" class="dlg-error">{error()}</div></Show>
  </>;
}
