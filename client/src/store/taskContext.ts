import { createEffect, createMemo, onCleanup } from "solid-js";
import { unwrap } from "solid-js/store";
import type { Session } from "../ui/sessions/types";
import { machineCards } from "./machines";
import { archiveEvidence } from "./taskArchives";
import { continuity } from "../ui/screens/task-continuity";
import { catalog, sessionTargets, orderedRows, computerFresh, computerOffline } from "./catalog";
import { archivedGroups, createMembershipReader, groupOf, grouping, INBOX } from "./organization";
import { selected } from "./ui";
import { tasks } from "./tasks";
import { pageHidden } from "./visibility";
import { STAGES, projectTask, type TaskRef, type Stage, type Task } from "../ui/screens/tasks-ui";

export const taskProject = () => {
  const s = selected();
  if (!s || s.state === "archived") return undefined;
  const id = groupOf(s.key);
  return grouping().headers.find((p) => p.id !== INBOX && p.id === id);
};
// The task chooser follows catalog arrival order, independent of list
// ranks. One membership pass covers all projects. Assignments are always
// replaced or deleted as a whole. Preserve the archive/default fallback
// for unassigned keys and keep the live proxies for task consumers.
const readMembership = createMembershipReader();
let archiveSeen = 0;
let fallbackPage: ReturnType<typeof archivedGroups> | undefined;
const targetsByProject = createMemo<Map<string, Session[]>>(previous => {
  const { order, assigned, from, single, affected, fallback } = readMembership();
  const archive = sessionTargets.archiveRevision();
  // An unassigned row can use a loaded archive placement. Keep that
  // subscription across appends without revisiting earlier rows.
  const stable = archive === archiveSeen && (!fallbackPage || fallbackPage === archivedGroups());
  let start = stable ? from : 0;
  // A late rank cannot change arrival order. Only reuse the prefix if
  // the same live row was already in the destination project.
  if (stable && single) {
    const placement = assigned[single.id];
    if (placement && previous.get(placement.group)?.includes(catalog.rows[single.id])) start = single.from;
  }
  // A move may leave a project known only to the archive, outside affected.
  const changed = stable && !fallbackPage ? affected : undefined;
  archiveSeen = archive;
  if (!start) fallbackPage = undefined;
  const targets = start || changed ? new Map(previous) : new Map<string, Session[]>();
  if (changed) for (const id of changed) targets.delete(id);
  const rows = orderedRows();
  for (let i = start; i < rows.length; i++) {
    if (changed && !changed.has(assigned[order[i]]?.group ?? fallback)) continue;
    const row = rows[i];
    const { key, state } = unwrap(row);
    if (state === "archived") continue;
    const placement = assigned[key];
    if (!placement) fallbackPage ??= archivedGroups();
    const id = placement?.group ?? fallbackPage?.get(key)?.group ?? fallback;
    const list = targets.get(id);
    if (!list) targets.set(id, [row]);
    else if (start && list === previous.get(id)) targets.set(id, list.concat(row));
    else list.push(row);
  }
  return targets;
}, new Map());

const taskProjectId = createMemo(() => taskProject()?.id);
export const projectSessions = createMemo(() => {
  const id = taskProjectId();
  return id === undefined ? [] : targetsByProject().get(id) ?? [];
});
export const findTaskSession = createMemo(() => {
  const id = taskProjectId();
  return (ref: TaskRef) => {
    if (id === undefined || ref.host === null || (!ref.id && !ref.known)) return;
    const match = sessionTargets.resolve(ref.host, ref.id, ref.name, key => groupOf(key) === id ? catalog.rows[key] : undefined);
    return match === "ambiguous" ? undefined : match;
  };
});
export function withExecutor(task: Task, find = findTaskSession()) {
  const t = projectTask(task, find);
  if (t.stage !== "active") return t;
  const host = t.executor.host;
  const verified = host !== null && computerFresh(host) && machineCards[host]?.machine_id === t.executor.machine;
  const state = continuity(t, find(t.executor), verified, host !== null && computerOffline(host));
  const archive = state === "archive-check" ? archiveEvidence(t) : undefined;
  return { ...t, continuity: archive && archive !== "unknown" ? "archived" as const : state };
}
export const projectTasks = createMemo(() => tasks.project() === taskProject()?.id ? tasks.tasks().map((t) => withExecutor(t)) : []);
/**
 * The session filter or search, as hgs pages it: each stage's rows,
 * projected; undefined when the board filters its loaded rows instead. A To
 * do row keeps its place in the whole list when the window holds it, and has
 * none otherwise.
 */
export const sessionTaskRows = createMemo(() => {
  const view = tasks.session;
  if (!view.active() || tasks.project() !== taskProject()?.id) return undefined;
  const find = findTaskSession();
  const queue = new Map(tasks.tasks().filter((t) => t.stage === "todo").map((t) => [t.uuid, t.queue]));
  return Object.fromEntries(STAGES.map((s) => [s, view.rows(s).map((t) => withExecutor({ ...t, queue: queue.get(t.uuid) ?? 0 }, find))])) as Record<Stage, Task[]>;
});
export function followProjectTasks() {
  createEffect(() => tasks.follow(!pageHidden() && taskProject()?.accessible ? taskProject()!.id : undefined));
  onCleanup(() => tasks.follow(undefined));
}
