import { lazy, Show, Suspense } from "solid-js";
import { tr } from "../i18n";
import { taskAssignmentPopover } from "../store/taskAssignment";
import { taskCancellation } from "../store/taskCancel";
import { followProjectTasks, taskProject } from "../store/taskContext";
import { taskExecutorReview } from "../store/taskExecutors";
import { followTaskLink, selectedTask } from "../store/taskNavigation";
import { taskSettings } from "../store/taskSettings";
import { taskStartReview } from "../store/taskStart";
import { tasks } from "../store/tasks";
import { detailTab } from "../store/ui";
import "../ui/styles/tasks.css";
import { extensions, TASKS_ID } from "./registry";

// Keep the badge eager, the board and each individual dialog lazy.
const TasksPanel = lazy(() => import("./taskPanel"));
const TaskAssignmentPopover = lazy(() => import("../ui/screens/TaskAssignmentPopover"));
const TaskExecutorReview = lazy(() => import("../ui/screens/TaskExecutorReview"));
const TaskStartReview = lazy(() => import("../ui/screens/TaskStartReview"));
const TaskSettingsDialog = lazy(() => import("../ui/screens/TaskSettingsDialog"));
const TaskCancelDialog = lazy(() => import("../ui/screens/TaskCancelDialog"));

function TaskTabBadge() {
  // A windowed list loads only some rows. Use its per-stage totals.
  const count = (stage: "review" | "todo") => tasks.project() === taskProject()?.id ? tasks.total(stage) : 0;
  return <Show when={taskProject() && tasks.loaded()}><span class="tk-tabbadge">
    <Show when={count("review")}>{n => <span class="tk-tb review">{n()}</span>}</Show>
    <Show when={count("todo")}>{n => <span class="tk-tb todo">{n()}</span>}</Show>
  </span></Show>;
}

// Opening a task from Activity has the same lifetime as opening it from the
// side panel. Follow the project only while the session frame is mounted.
export const taskWorkspace = {
  id: TASKS_ID,
  tabs: [{
    id: "taskview",
    entry: () => ({ id: "taskview" as const, label: tr("Task View"), show: detailTab() === "taskview" && !!selectedTask() }),
    screen: lazy(() => import("../ui/screens/TaskView")),
  }],
  inspector: {
    id: extensions[TASKS_ID].inspector, label: extensions[TASKS_ID].label,
    badge: TaskTabBadge, screen: TasksPanel,
  },
  mount() { followTaskLink(); },
  mountSession() { followProjectTasks(); },
  dialog: () => <>
    <Show when={taskAssignmentPopover()}><Suspense><TaskAssignmentPopover /></Suspense></Show>
    <Show when={taskExecutorReview()}><Suspense><TaskExecutorReview /></Suspense></Show>
    <Show when={taskStartReview()}><Suspense><TaskStartReview /></Suspense></Show>
    <Show when={taskSettings.dialog()}><Suspense><TaskSettingsDialog /></Suspense></Show>
    <Show when={taskCancellation()}><Suspense><TaskCancelDialog /></Suspense></Show>
  </>,
} as const;

export const taskWorkspaces = [taskWorkspace];
