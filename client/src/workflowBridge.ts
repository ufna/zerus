// Commands owned by the linked Tasks and Agent Teams workspaces.
import { invoke } from "@tauri-apps/api/core";
import type { AccountModelCatalog } from "./bridge";
import { desktop, DESKTOP_ONLY, inTauri, onEvent } from "./desktopIpc";
import type { CreationAdmission, Fetched, LaunchPlan, TaskFileSource } from "./types";

export async function followTasks(project: string | null): Promise<void> {
  if (!inTauri()) { if (project) throw new Error("Tasks need a live hgs event stream."); return; }
  await invoke("tasks_follow", { project });
}

export const taskEditorOpen = (target: import("./store/taskEditor").TaskEditorTarget) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_open", { ...target });
export const reviewTaskCopy = (project: string, uuid: string, fingerprint?: string) => desktop<import("./store/taskCopyReview").CopyReviewReply>("task_copy_review", { project, uuid, fingerprint: fingerprint ?? null });
export const taskEditorEdit = (input: Pick<import("./store/taskEditor").TaskEditorView, "handle" | "rev" | "text" | "position" | "anchor">) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_edit", { input });
export const taskEditorPick = (handle: number, start: number, end: number) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_pick", { handle, start, end });
export const taskEditorRemove = (handle: number, index: number) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_files", { handle, change: { kind: "remove", index } });
export const taskEditorSubmit = (handle: number, rev: number, recover: boolean, delivery?: import("./store/taskEditor").TaskMessageDelivery) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_submit", { input: { handle, rev, recover, delivery: delivery ?? null } });
export const taskEditorRelease = (handle: number, rev: number, record: import("./store/taskEditor").TaskRecoveryRecord) => desktop<import("./store/taskEditor").TaskEditorView>("task_editor_release", { input: { handle, rev, ...record } });
export const taskExecutorSubmit = (input: import("./store/taskExecutors").TaskLaunchContext & { plan: LaunchPlan }) => desktop<CreationAdmission>("task_executor_submit", { input });
export const taskExecutorOpen = (project: string, task: string) => desktop<import("./store/taskExecutors").ExecutorView | null>("task_executor_open", { project, task });
export const taskExecutorRelease = (id: string, snapshot: string) => desktop<void>("task_executor_release", { id, snapshot });
export const onTaskExecutors = (listener: () => void) => onEvent<null>("task-executors", listener);
export const taskStartOpen = (project: string, task: string) => desktop<import("./store/taskStart").StartView>("task_start_open", { project, task });
export const readTaskSettings = (project: string) => desktop<import("./store/taskSettings").TaskSettings>("task_settings", { project, changes: null });
export const saveTaskSettings = (project: string, changes: Partial<import("./store/taskSettings").TaskSettings>) => desktop<import("./store/taskSettings").TaskSettings>("task_settings", { project, changes });
export const taskStart = (input: import("./store/taskStart").StartInput) => desktop<import("./store/taskStart").StartView>("task_start", { input });
export const taskStartRelease = (view: import("./store/taskStart").StartView) => desktop<import("./store/taskStart").StartView>("task_start_release", { project: view.project, task: view.task, id: view.id, snapshot: view.snapshot });
export const taskStartCheck = (view: import("./store/taskStart").StartView) => desktop<import("./store/taskStart").StartView>("task_start_check", { project: view.project, task: view.task, id: view.id, snapshot: view.snapshot });
export const taskStartDiscardCheck = (view: import("./store/taskStart").StartView) => desktop<import("./store/taskStart").StartView>("task_start_discard_check", { project: view.project, task: view.task, id: view.id, snapshot: view.snapshot, checkId: view.unsent_check_id });
export const cancelTaskExecution = (project: string, task: string, execution: import("./store/taskCancel").Execution, reason: string) => desktop<string | null>("task_cancel_execution", { project, task, execution, reason });
export const cancelTaskAttempt = (project: string, task: string, attempt: string, reason: string) => desktop<void>("task_cancel_attempt", { project, task, attempt, reason });
export const taskBoardAction = (project: string, task: string, expectedStage: string, action: import("./store/taskBoard").BoardAction) => desktop<void>("task_board_action", { project, task, expectedStage, action });
export const taskFormOpen = (target: import("./store/taskEditor").TaskEditorTarget<import("./store/taskForms").FormKind>) => desktop<import("./store/taskEditor").TaskEditorView<import("./store/taskForms").FormKind>>("task_form_open", { project: target.project, task: target.task, kind: target.mode });
export const taskFormEdit = (kind: import("./store/taskForms").FormKind, input: Pick<import("./store/taskEditor").TaskEditorView, "handle" | "rev" | "text" | "position" | "anchor">) => desktop<import("./store/taskEditor").TaskEditorView<import("./store/taskForms").FormKind>>("task_form_edit", { kind, input });
export const taskFormFiles = (handle: number, rev: number, change: import("./store/taskEditor").TaskFileChange) =>
  desktop<import("./store/taskEditor").TaskEditorView<import("./store/taskForms").FormKind>>("task_form_files", { handle, rev, change });
export const taskEditorFiles = (handle: number, rev: number, change: import("./store/taskEditor").TaskFileChange) =>
  desktop<import("./store/taskEditor").TaskEditorView>("task_editor_files", { handle, rev, change });
export const taskFormSubmit = (input: import("./store/taskForms").FormSubmit) => desktop<import("./store/taskEditor").TaskEditorView<import("./store/taskForms").FormKind>>("task_form_submit", { input });
export const taskFormCancel = (kind: import("./store/taskForms").FormKind, handle: number, rev: number) => desktop<import("./store/taskEditor").TaskEditorView<import("./store/taskForms").FormKind>>("task_form_cancel", { kind, handle, rev });
export const readTaskExecutorArchive = (computer: string, machine: string, name: string, identity: string) =>
  desktop<import("./types").ViewRow | null>("task_executor_archive", { computer, machine, name, identity });
export const assignTask = (project: string, task: string, target: { computer: string; name: string; run_id: string; conversation_id: string } | null, catalogKey: string | null, sessionId: string | null, mode?: "session" | "subagent" | "new_session", recovery?: import("./store/taskRecovery").RecoveryDecision) => desktop<void>("task_assign", { input: { project, task, target, catalog_key: catalogKey, session_id: sessionId, mode: mode ?? null, ...(recovery && { recovery }) } });
export const readTaskDetails = (project: string, task: string, before: string | null) => desktop<unknown>("task_details", { project, task, before });
/** The UUID of the task a deep link's short reference names, after one bounded read that checks it. */
export const resolveTaskReference = (project: string, reference: string) => desktop<string>("task_reference", { project, reference });
/** One further page of a board stage after a cursor (`task list --stage --limit --after`). */
/** One session's view of a stage: its identity (`launch_id:...` or `run_id:...`) on its computer (empty: this one). */
export type TaskScope = { host: string; sessionId: string };
export const readTaskPage = (project: string, stage: string, limit: number, after: string | null, scope?: TaskScope, query?: string, reviewLane?: string, reviewBefore?: string, quickReviewLane?: string) =>
  desktop<unknown>("task_page", { project, stage, limit, after, ...(scope ? { session: scope.sessionId, host: scope.host || null } : {}), ...(query ? { query } : {}), ...(reviewLane ? { reviewLane } : {}), ...(quickReviewLane ? { quickReviewLane } : {}), ...(reviewLane || quickReviewLane ? { reviewBefore: reviewBefore || null } : {}) });
export const classifyTaskReview = (project: string, task: string, revision: string, owner: string, criterion: string) =>
  desktop<void>("task_classify_review", { project, task, revision, owner, criterion });
export const changeTaskQuickReview = (project: string, task: string, change: import("./ui/screens/quick-review").QuickReviewChange) =>
  desktop<void>("task_quick_review", { project, task, change });
export const openTaskAttachment = (path: string) => desktop<string | null>("task_attachment_open", { path });
/** One file of a task, read when its card needs it, checked against its page and kept in the private cache. */
export const readTaskAttachment = (project: string, task: string, source: TaskFileSource) =>
  desktop<Fetched>("task_attachment_read", { project, task, entry: source.entry, file: source.file, meta: source.meta });

/** Teams Add member and Swap (zerus-efeo3 G16; #2533 review): a named
 * account's own catalog, the one Default model and effort reads, or for the
 * freest account the models every account of the agent lists. Read only,
 * from the agent's own account rows; the native side keeps each catalog for
 * the accounts revision it was read at. */
export interface MemberModels {
  /** The named account, or "" for the freest. */
  account: string; revision: string;
  /** The named account's catalog, or the models every account of the agent lists. */
  catalog: AccountModelCatalog;
  /** The named account, or every account of the agent (the launch planner's inputs). */
  accounts: { id: string; label: string }[];
  /** The freest account's models that only some accounts list, and which. */
  on_some: { id: string; label: string; accounts: string[] }[];
}
export async function teamMemberModels(agent: string, account: string): Promise<MemberModels> {
  if (!inTauri()) throw new Error(DESKTOP_ONLY);
  return invoke("team_member_models", { agent, account });
}
