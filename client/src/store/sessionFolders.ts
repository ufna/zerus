import type { Details, Target } from "../types";
import type { Session } from "../ui/sessions/types";
import type { ChildIdentity } from "../ui/sessions/actions-ui";
import { shellLaunch, snapshotOf } from "../ui/sessions/actions-ui";
import { absolute } from "../ui/sessions/path-forms";
import { platform } from "./shortcuts";
import type { MenuEntry } from "./ui";
import { computerOffline } from "./catalog";
import { stillListed } from "./actions";
import { toast } from "./notices";
import * as bridge from "../bridge";
import { tr, trNoop } from "../i18n";

// Only translate the desktop's own diagnostics. Keep OS messages and paths verbatim.
const FOLDER_ERRORS = [
  trNoop("Session folder is unavailable."),
  trNoop("The session state changed. Open its actions again."),
  trNoop("The session folder was deleted or moved."),
  trNoop("The session path is not a folder."),
  trNoop("Permission denied for the session folder."),
  trNoop("Could not check the session folder."),
  trNoop("Could not open the session folder in the file manager."),
];

function folderError(reason: string, directory: string): string {
  const known = FOLDER_ERRORS.find((source) => source === reason);
  return [known ? tr(known) : reason, directory].join("\n");
}

export interface FolderRequest {
  target: Target;
  archive_id: string | null;
  agent_id: string | null;
  directory: string;
  folder_launch?: { id: string; created: number };
}
export interface FolderStatus { folder: boolean; shell: boolean; folder_hint: string }

/** A child with no reported folder has no folder action; never borrow its parent's. */
export function folderRequest(s: Session, details?: Details, child?: ChildIdentity): FolderRequest {
  const launch = !child && shellLaunch(s);
  return {
    target: { computer: s.computer, name: s.name, run_id: details?.run_id || s.runId || "", conversation_id: details?.conversation_id || s.conversationId || "" },
    archive_id: s.archiveId || null,
    agent_id: child?.id ?? null,
    directory: child ? child.cwd ?? "" : details?.cwd ?? s.cwdPath ?? "",
    ...(launch && { folder_launch: { id: launch, created: s.created } }),
  };
}

/** The row and header both defer filesystem checks to the click. */
export function rowFolderEntry(s: Session, details?: Details) {
  return folderEntries(s, folderRequest(s, details)).folder;
}

/** The existing header buttons and menus share exactly the same click path. */
export function folderEntries(s: Session, request: FolderRequest, status?: Pick<FolderStatus, "folder" | "shell">): { folder: Extract<MenuEntry, { label: string }>; shell: Extract<MenuEntry, { label: string }> } {
  const shown = snapshotOf(s);
  const run = async (kind: "folder" | "shell") => {
    const live = stillListed(shown);
    if (!live || (request.folder_launch && shellLaunch(live) !== request.folder_launch.id)) return;
    try {
      const advisory = await bridge.sessionFolderOpen(request, kind);
      if (advisory) toast("Zerus: session opened, but not the way you asked", advisory, "warn");
    } catch (error) {
      if (kind === "folder") toast(tr("Open folder"), folderError(String(error), request.directory), "error", true);
      else toast(tr("Could not open folder shell"), String(error), "error", true);
    }
  };
  const identified = request.folder_launch
    ? shellLaunch(shown) === request.folder_launch.id && shown.created === request.folder_launch.created
      && !request.agent_id && !request.archive_id && !request.target.run_id && !request.target.conversation_id
    : !!request.target.run_id && !!request.target.conversation_id;
  const { target, directory } = request;
  const record = !request.folder_launch && !request.agent_id
    && (!!request.archive_id || (shown.tracked && !!shown.runId && shown.state !== "archived"));
  const canOpen = !shown.computer && !target.computer && (identified || record)
    && target.name === shown.name && request.archive_id === (shown.archiveId ?? null)
    && target.run_id === (shown.runId ?? "") && target.conversation_id === (shown.conversationId ?? "")
    && absolute(directory, platform === "windows" ? "windows" : "posix") && !/\p{Cc}/u.test(directory);
  return {
    folder: { label: tr("Open folder"), icon: "folder-open", disabled: !canOpen,
      hint: canOpen ? tr("Open session folder in file manager\n%1", request.directory)
        : s.computer ? tr("Available only for sessions on this computer") : tr("Session folder is unavailable"), action: () => { if (canOpen) void run("folder"); } },
    shell: { label: tr("Open shell in session folder"), icon: "square-terminal", disabled: !identified || !status?.shell || computerOffline(s.computer),
      hint: tr("Open shell in session folder"), action: () => { void run("shell"); } },
  };
}
