import { createContext, createMemo, ErrorBoundary, onCleanup, Show, useContext, type Accessor } from "solid-js";
import { activityTaskLinks } from "../../extensions/tasks";
import { resolveTaskReference } from "../../bridge";
import { notify } from "../../store/actions";
import { taskProject } from "../../store/taskContext";
import { tasks } from "../../store/tasks";
import { openLinkedReference } from "../../store/taskLinks";
import { linkBoard, openTask } from "../../store/taskNavigation";
import { sessionIdentity } from "../screens/tasks-ui";
import type { Session } from "./types";

export const TaskSession = createContext<Accessor<Session | undefined>>();

/** The active list is bounded by the existing project window. Never link by a
 * session name alone, or infer the task of an arbitrary reply from timing. */
export function ActivityTasks() {
  const session = useContext(TaskSession);
  const links = createMemo(() => {
    if (!activityTaskLinks.enabled()) return [];
    const current = session?.(), project = taskProject()?.id;
    const id = current && sessionIdentity(current);
    if (!current || !project || !id || tasks.project() !== project || tasks.error()) return [];
    return tasks.tasks().filter(t => t.stage === "active" && t.executor.known
      && t.executor.host === current.computer && t.executor.id === id)
      .map(({ uuid, id, title }) => ({ id, title, open: () => openTask(project, uuid) }));
  });
  return <Show when={links().length}>
    <ErrorBoundary fallback={null}><activityTaskLinks.strip links={links()} /></ErrorBoundary>
  </Show>;
}

export function dispatchedTask(body?: string) {
  if (!body?.startsWith("[Zerus task ")) return;
  return activityTaskLinks.dispatchedTask(body.slice(0, 1024).split("\n", 1)[0].replace(/\r$/, ""));
}

export function ActivityTaskLink(props: { body?: string }) {
  const session = useContext(TaskSession);
  const link = createMemo(() => {
    if (!activityTaskLinks.enabled()) return;
    const ref = dispatchedTask(props.body);
    const owner = ref && session?.();
    const project = owner && taskProject();
    if (!project || !ref || !owner || ref.includes("/") && ref.slice(0, ref.lastIndexOf("/")) !== project.name) return;
    return { project: project.id, ref, owner: owner.key };
  }, undefined, { equals: (a, b) => a?.project === b?.project && a?.ref === b?.ref && a?.owner === b?.owner });
  return <Show keyed when={link()}>{target => {
    // Retire this click on disable, row replacement or unmount, even if a
    // later visit happens to show the same short reference.
    let active = true, pending = false;
    onCleanup(() => { active = false; });
    const open = async () => {
      if (!active || pending) return;
      const current = linkBoard();
      const unchanged = () => active && current();
      pending = true;
      try {
        await openLinkedReference(target.project, target.ref, {
          resolve: resolveTaskReference, open: openTask, unchanged,
          notify: (...args) => { if (unchanged()) notify(...args); },
        });
      } finally { pending = false; }
    };
    return <ErrorBoundary fallback={null}><activityTaskLinks.message reference={target.ref} open={open} /></ErrorBoundary>;
  }}</Show>;
}
