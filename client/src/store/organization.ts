import { createMemo, createSignal, untrack } from "solid-js";
import { createStore, produce, unwrap } from "solid-js/store";
import * as bridge from "../bridge";
import { catalog, orderChange, rowId } from "./catalog";
import { clearNotice, notify } from "./actions";
import type { Batch, EditOutcome, GroupingOut, HeaderOut } from "../types";
import type { Session } from "../ui/sessions/types";
import { trNoop, tr } from "../i18n";

// The shared project organization in the Sessions list: each row's project
// and rank and the project headers, as the Rust side sends them (it keeps the
// organization itself), and the organization edits. Every edit is one call,
// which the Rust side sends as one `hgs swarm apply`; its answer is shown
// once. A failed apply stays pending on the Rust side, which sends it again
// on the next tick as Qt's SwarmController does; the webview never repeats a
// call, also not a rejected one.

/** The reserved Inbox project; a drop on the list's blank area goes there (SessionList.cpp:484). */
export const INBOX = "ungrouped";
/** Project sync's notices replace each other and a success clears them, as Qt's one status line. */
export const SYNC_NOTICE = "project-sync";
export const STARTING = trNoop("Project sync is starting.");
export const GONE = trNoop("This project is no longer listed. Open the menu again.");
export const conflictsText = (n: number) => `${n} project conflict(s) need review in Swarm.`;
export const unavailable = (detail: string) => tr("Project sync unavailable: %1", detail);
export const LAYOUT_NOTICE_TITLE = trNoop("Project layout not saved");
export const LAYOUT_NOTICE_TEXT = trNoop("The saved project layout could not be read. The original is kept unchanged. Changes to the project layout in this session will not be saved.");

export const emptyGrouping = (): GroupingOut => ({
  loaded: false, default_project: INBOX, headers: [], ready: false, reason: STARTING,
  busy: false, status: "", status_error: false, conflicts: 0,
});

/** Qt's live and archive member identities (SessionOrganization.cpp:225). */
export const memberOf = (s: Row) => s.state === "archived" ? `${s.rawMachine}\narchive\n${s.archiveId ?? ""}` : `${s.rawMachine}\n${s.name}`;

type Say = (tone: "error" | "warn" | "info", text: string, sticky?: boolean, key?: string, title?: string) => void;
type Row = Pick<Session, "rawMachine" | "name"> & Partial<Pick<Session, "state" | "archiveId">>;
export type Assignment = { group: string; rank: number };

export function createOrganization(say: Say, unsay: (key: string) => void = () => {}, archived: (key: string) => string | undefined = () => undefined) {
  const [grouping, setGrouping] = createSignal<GroupingOut>(emptyGrouping());
  const [groups, setGroups] = createStore<Record<string, Assignment | undefined>>({});
  const [assignmentChange, publishAssignments] = createSignal<{
    sequence: number; ids?: string[]; projects?: Set<string>; unassigned?: boolean;
  }>({ sequence: 0 });
  const defaultProject = createMemo(() => grouping().default_project);
  /** The hub's notice last shown; a view without one clears it. */
  let shownNotice: string | undefined;
  let layoutPauseShown = false;

  /**
   * Applies a batch's grouping after the catalog applied its rows. A replace
   * keeps the assignments of the rows it keeps (grouping does not resend
   * them) and drops the others of that computer; a remove drops its row's.
   */
  function applyGrouping(b: Batch, loaded?: Record<string, Session>) {
    if (b.grouping) {
      // The Rust side resends a kept edit; once its status is no error any more, the sync notice it raised is stale.
      if (untrack(grouping).status_error && !b.grouping.status_error) unsay(SYNC_NOTICE);
      setGrouping(b.grouping);
      // The window's existing notice bus renders this as a titled sticky
      // toast. Later batches and dismissals do not repeat it this startup.
      if (b.grouping.layout_save_paused && !layoutPauseShown) {
        layoutPauseShown = true;
        say("warn", tr(LAYOUT_NOTICE_TEXT), true, undefined, tr(LAYOUT_NOTICE_TITLE));
      }
      // The hub's one-time warning, shown once until it clears (a dropped draft's reason).
      const notice = b.grouping.notice || undefined;
      if (notice && notice !== shownNotice) say("warn", notice, true);
      shownNotice = notice;
    }
    const assigned = b.groups ?? [];
    if (!assigned.length && !b.removes.length && !b.replaces.length) return;
    setGroups(produce((s) => {
      // Keep at most one bounded assignment delta. Deletions and large
      // snapshots use the complete grouping rules.
      const ids: string[] = [];
      const projects = new Set<string>();
      let unassigned = false, changed = false;
      let reset = !!(b.removes.length || b.replaces.length);
      const current = unwrap(groups);
      const remove = (id: string) => {
        if (current[id]) {
          delete s[id];
          changed ||= !loaded || !!loaded[id];
        }
      };
      for (const r of b.replaces) {
        const prefix = rowId(r.computer, "");
        const kept = new Set(r.rows.map((row) => rowId(r.computer, row.key)));
        for (const id of Object.keys(s)) if (id.startsWith(prefix) && !kept.has(id)) remove(id);
      }
      for (const k of b.removes) remove(rowId(k.computer, k.key));
      // Replayed assignments must not invalidate the entire list. Replace
      // each changed value as a unit so direct readers see its new rank.
      for (const g of assigned) if (g.archive_request === undefined) {
        const id = rowId(g.computer, g.key), old = current[id];
        if (old?.group === g.group && old.rank === g.rank) continue;
        s[id] = { group: g.group, rank: g.rank };
        // A project revision can include the entire native backlog.
        // Keep the latest rank for future pages. Only loaded rows can
        // invalidate membership or consume the bounded change set.
        if (loaded && !loaded[id]) continue;
        changed = true;
        if (ids.length >= 4096) reset = true;
        if (!reset) {
          ids.push(id);
          if (old) projects.add(old.group);
          else unassigned = true;
          projects.add(g.group);
        }
      }
      if (changed) publishAssignments(({ sequence }) => ({
        sequence: sequence + 1, ...(!reset && { ids, projects, unassigned }),
      }));
    }));
  }

  const fallbackGroup = (id: string) => archived(id) ?? defaultProject();
  const groupOf = (id: string) => groups[id]?.group ?? fallbackGroup(id);
  const headerOf = (project: string): HeaderOut | undefined => grouping().headers.find((h) => h.id === project);

  /** Why an edit cannot run now (the disabled entries' reason). */
  function refusal(...projects: (string | undefined)[]): string | undefined {
    const g = grouping();
    if (!g.ready) return g.reason ?? tr(STARTING);
    if (projects.some((p) => p !== undefined && !headerOf(p))) return tr(GONE);
    return undefined;
  }

  function report(out: EditOutcome) {
    switch (out.outcome) {
      // One project sync notice, as Qt's status line: the next outcome replaces it, a clean success clears it.
      case "done": if (out.conflicts > 0) say("warn", conflictsText(out.conflicts), true, SYNC_NOTICE); else unsay(SYNC_NOTICE); return;
      // Qt's status line for the failure (SwarmController.cpp:69, 195); the Rust side resends.
      case "kept": say("error", out.detail, true, SYNC_NOTICE); return;
      case "refused": say("info", out.detail); return;
    }
  }

  async function run(why: string | undefined, call: () => Promise<EditOutcome>): Promise<EditOutcome> {
    let out: EditOutcome;
    if (why) out = { outcome: "refused", detail: why };
    else {
      try { out = await call(); } catch (error) {
        const detail = typeof error === "string" ? error : error instanceof Error ? error.message : String(error);
        out = { outcome: "kept", detail: unavailable(detail) };
      }
    }
    report(out);
    return out;
  }

  const invalidArchive = (rows: readonly Row[]) => rows.some((r) => r.state === "archived" && !r.archiveId)
    ? tr("Invalid archived session identity. Refresh the archive.") : undefined;

  /** Move to project: one call for every row, as one `swarm apply` (zerus-5wmh.18, .20). */
  function moveToProject(rows: readonly Row[], projectId: string, before?: Row): Promise<EditOutcome> {
    if (!rows.length) return Promise.resolve({ outcome: "refused", detail: tr("Choose the sessions to move.") });
    return run(invalidArchive(before ? [...rows, before] : rows) ?? refusal(projectId), () => bridge.moveToProject(rows.map(memberOf), projectId, before ? memberOf(before) : null));
  }
  const createProject = (name: string, rows: readonly Row[] = []) =>
    run(invalidArchive(rows) ?? refusal(), () => bridge.createProject(name, rows.map(memberOf)));
  const setProjectColor = (projectId: string, color: string) => run(refusal(projectId), () => bridge.setProjectColor(projectId, color));
  const renameProject = (projectId: string, name: string) => run(refusal(projectId), () => bridge.renameProject(projectId, name));
  const deleteProject = (projectId: string, destination: string) =>
    run(refusal(projectId, destination), () => bridge.deleteProject(projectId, destination));
  const moveProject = (projectId: string, before: string | undefined) => run(refusal(projectId), () => bridge.moveProject(projectId, before ?? null));
  const sortProject = (projectId: string) => run(refusal(projectId), () => bridge.sortProject(projectId));
  async function setDefaultProject(projectId: string): Promise<boolean> {
    const why = refusal(projectId);
    if (why) { say("info", why); return false; }
    try { await bridge.setDefaultProject(projectId); return true; }
    catch (error) { say("error", String(error), true); return false; }
  }
  const changeProjectFolder = (project: string, change: import("../ui/screens/project-folders").FolderChange) => run(refusal(project, change.kind === "transfer" ? change.destination : undefined), () => bridge.projectFolderChange(project, change));
  /** Expand or collapse: this device's layout; the next batch shows it. */
  const setProjectCollapsed = (projectId: string, collapsed: boolean) => { void bridge.setProjectCollapsed(projectId, collapsed).catch(() => {}); };

  return { grouping, groups, assignmentChange, defaultProject, applyGrouping, groupOf, fallbackGroup, headerOf, moveToProject, createProject,
           renameProject, setProjectColor, deleteProject, moveProject, sortProject, setProjectCollapsed, setDefaultProject, changeProjectFolder };
}

export type Organization = ReturnType<typeof createOrganization>;

type ArchivePage = ReadonlyMap<string, { readonly group: string }>;
const emptyArchive: ArchivePage = new Map();
let readArchive = () => emptyArchive;
/** Each loaded archive page owns an immutable snapshot of its placements. */
export function bindArchivedGroups(read: () => ArchivePage) { readArchive = read; }
export function archivedGroups() { return readArchive(); }

const app = createOrganization(notify, clearNotice, (key) => archivedGroups().get(key)?.group);
export const applyGrouping = (b: Batch) => app.applyGrouping(b, unwrap(catalog).rows);
export const { grouping, groups, defaultProject, groupOf, fallbackGroup, headerOf, moveToProject, createProject,
               renameProject, setProjectColor, deleteProject, moveProject, sortProject, setProjectCollapsed, setDefaultProject, changeProjectFolder } = app;

/** Project settings… asks the Projects screen to show this project. */
export const [projectToShow, setProjectToShow] = createSignal<string | undefined>();

/** One reader per derived view. A suffix is valid only when both the
 * catalog and assignments agree that no existing row could have moved. */
export function createMembershipReader() {
  let orderSeen = 0, groupsSeen = 0;
  let previousDefault: string | undefined;
  return () => {
    const order = unwrap(catalog.order), fallback = defaultProject();
    const step = orderChange(), changes = app.assignmentChange();
    let append = step.sequence === orderSeen + 1 && step.from >= 0 && fallback === previousDefault;
    let single: { id: string; from: number } | undefined;
    if (append && changes.sequence !== groupsSeen) {
      const fresh = new Set(order.slice(step.from));
      const prior = changes.sequence === groupsSeen + 1 ? changes.ids?.filter(id => !fresh.has(id)) : undefined;
      append = prior?.length === 0;
      // The ranked view can verify a single late assignment against its
      // previous membership. Other readers still get the full pass.
      if (prior?.length === 1) single = { id: prior[0], from: step.from };
    }
    // With identical membership and fallback, a rank or project edit
    // invalidates only the source and destination projects.
    let affected = step.sequence === orderSeen && changes.sequence === groupsSeen + 1
      && previousDefault === fallback ? changes.projects : undefined;
    // A transient default in a larger batch may differ from both ends.
    if (affected && changes.unassigned) affected = new Set(affected).add(fallback);
    orderSeen = step.sequence;
    groupsSeen = changes.sequence;
    previousDefault = fallback;
    return { order, from: append ? step.from : 0, single, affected, fallback, assigned: unwrap(groups) };
  };
}
