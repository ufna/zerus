import { For, Show, Switch, Match, batch, createEffect, createMemo, createSignal, on, onCleanup, onMount, type JSX } from "solid-js";
import { tr } from "../../i18n";
import { selected } from "../../store/ui";
import { teamPlanPreferences, type TeamMode } from "../../store/teamPlan";
import { canDropTeamTask, requestTeamTask, teamTaskBlocked, teamTaskDragOver, teamTaskDrop } from "../../store/teamTaskIntake";
import { tasks } from "../../store/tasks";
import { machineCards } from "../../store/machines";
import { newRequestId, teams, type TeamCall, type TeamFailure, type TeamOutcome, type UnresolvedCall } from "../../store/teams";
import { rowIdentity, rowIsSession } from "./session-binding";
import { navigationTeamFor } from "./lead-navigation";
import { WINDOW_ONLY_MEMBER_ACTIONS, type TaskButton } from "./actions";
import { createTeamEditors, TeamEditButtons, type EditAction } from "./TeamEditors";
import { MemberCard } from "./MemberCard";
import { isRunningMemberSession, memberSessions } from "./member-session";
import { TeamBar } from "./team-bar";
import { TeamLeadContact } from "./TeamLeadContact";
import { TeamLeadAvailability } from "./TeamLeadAvailability";
import { TeamSettingsDialog } from "./TeamSettingsDialog";
import { TaskActions } from "./TeamActions";
import { TeamConfirmDialog } from "./TeamConfirmDialog";
import { taskState } from "./planTasks";
import { roleLabel } from "./TeamChips";
import { stageLine } from "./task-line";
import { TextInput } from "../lib/TextField";
import { composing } from "../lib/keys";
import { Icon } from "../lib/icons";
import type { TeamView } from "./types";
import { stageAgrees } from "./pipeline-view";
import { followTeamScope, type TeamScope } from "./team-tab-scope";
import { TaskDependencies } from "./TaskDependencies";
import { TaskPlacement } from "./TaskPlacement";
import { TaskEvidence } from "./TaskEvidence";
import { PlanView } from "./PlanView";
import { ActionFailureNotice } from "./TeamActionFailure";
import { LanesView } from "./LanesView";
import { TeamBoard } from "./TeamBoard";
import { TeamDiagnostics } from "./TeamDiagnostics";
import { TeamAdvanceBase } from "./TeamAdvanceBase";
import { PhasePane } from "./PhasePane";
import { phaseFocus } from "../../store/team-phases";
import { TeamDrawerButtons, TeamDrawers } from "./TeamDrawers";
import type { TeamDrawer } from "../../store/teamDrawers";
import { openTeamNode, setOpenTeamNode } from "./openNode";
import { OpenTeamPageButton } from "./team-navigation";
import { openTeamTask } from "./team-task-navigation";
import { TeamBody } from "./TeamBody";
import "../styles/teams.css";
import "../styles/team-scroll.css";

// The Team workspace adapts the fork's team bar, members, paged Board, task
// detail and decisions. Graph and Layers share the core's projection. Feed,
// Inbox, Reports and Cards read bounded pages; Lead chat uses the bound lead's
// ordinary guarded composer. Team actions use the store's existing intents.

/** Board pages read to find the node Open task names before a notice says so. */
export const OPEN_NODE_PAGES = 4;

/** The workspace, from a view the store has already projected. */
export function TeamWorkspace(props: {
  view: TeamView;
  providerHome?: string;
  busy: boolean;
  readOnly?: string;
  failure: { code: string; message: string } | null;
  actionFailure?: TeamFailure | null;
  onDismissFailure?: () => void;
  onAction: EditAction;
  /** A queue page by its cursor; null is the first page. */
  onPage: (cursor: string | null, request?: string) => void;
  onAddTask: () => void;
  onSettingsSave?: (call: TeamCall) => Promise<TeamOutcome>;
  settingsBlocked?: boolean;
  placementUnresolved?: (node: number) => boolean;
  /** Why Add task cannot run from here, shown on its disabled button. */
  addTaskBlocked?: () => string | undefined;
  /** An extra control in the team bar (the tab's Open team page). */
  barExtra?: JSX.Element;
  /** Open Settings once when the workspace first shows (the row menu's Settings…). */
  openSettings?: boolean;
}) {
  const planMode = () => teamPlanPreferences.get(props.view.bar.id).mode ??
    (props.view.settings?.queue === false || props.view.bar.status === "planning" ||
      props.view.groups.some(group => group.cards.some(card => !!card.phase)) ? "graph" : "board");
  const setPlanMode = (mode: TeamMode) => teamPlanPreferences.update(props.view.bar.id, { mode });
  const [settingsView, setSettingsView] = createSignal<TeamView>();
  onMount(() => { if (props.openSettings && props.onSettingsSave) setSettingsView(props.view); });
  const [selectedNode, setSelectedNode] = createSignal<number | null>(null);
  const [drawer, setDrawer] = createSignal<TeamDrawer | null>(null);
  /** The member whose start card Launch again looks for in Cards (review of #2558). */
  const [focusCard, setFocusCard] = createSignal<number>();
  const [launchMember, setLaunchMember] = createSignal<string>();
  const [launchRequest, setLaunchRequest] = createSignal(0);
  createEffect(on(drawer, (kind) => { if (kind !== "cards") { setLaunchMember(undefined); setFocusCard(undefined); } }, { defer: true }));
  const [advance, setAdvance] = createSignal(false);
  const [narrow, setNarrow] = createSignal(false);
  const [membersOpen, setMembersOpen] = createSignal(false);
  let workspace!: HTMLDivElement;
  let inspector!: HTMLElement;
  let returnFocus: HTMLElement | null = null;
  // Match the workspace container query, including a narrow split pane in a
  // wide window. This observes layout only; it never reads team data.
  onMount(() => {
    const measure = (width: number) => { if (width > 0) setNarrow(width <= 960); };
    measure(workspace.getBoundingClientRect().width);
    const observer = new ResizeObserver((entries) => measure(entries[0].contentRect.width));
    observer.observe(workspace);
    onCleanup(() => observer.disconnect());
  });
  const rememberFocus = () => {
    const active = document.activeElement;
    if (active instanceof HTMLElement && workspace.contains(active) && !inspector.contains(active)) returnFocus = active;
  };
  const focusTarget = () => returnFocus?.isConnected ? returnFocus : (workspace.querySelector<HTMLElement>('.team-task-selected,.team-plan-card[aria-pressed="true"],[data-lane-task][aria-pressed="true"]') ?? workspace.querySelector<HTMLElement>('.team-board-head button[aria-pressed="true"]'));
  const restoreFocus = (target: HTMLElement | null) => {
    target?.focus({ preventScroll: true });
    returnFocus = null;
  };
  /** The stage Open task named, shown in its parent card's detail. */
  const [focusStage, setFocusStage] = createSignal<number | null>(null);
  const [openNotice, setOpenNotice] = createSignal("");
  const [asking, setAsking] = createSignal<TaskButton | null>(null);
  const [reason, setReason] = createSignal("");
  // Selection may come from the graph, a cross-page link or an owner card.
  // Never reuse a previous task's reason with a newly selected node.
  createEffect(on(selectedNode, () => { setAsking(null); setReason(""); }, { defer: true }));
  let lookups = 0;
  let lookup: ReturnType<typeof openTeamNode> = null;
  /** A requested cursor must arrive before another status/page can settle it. */
  let awaitingPage: string | null | undefined;
  let awaitingRequest: string | undefined;
  let recoverySeen: string | undefined;
  /** The page cursors this lookup has been on: a cursor seen again ends it. */
  const looked = new Set<string>();
  // Only another team resets the selection: a refreshed view of the same team
  // keeps the open card and a reason being typed.
  const teamId = createMemo(() => props.view.bar.id);
  const [selectionTeam, setSelectionTeam] = createSignal(teamId());
  createEffect(on(teamId, () => setDrawer(null), { defer: true }));
  createEffect(on(teamId, () => setAdvance(false), { defer: true }));
  createEffect(on(teamId, (next) => batch(() => {
    setSettingsView(undefined); setMembersOpen(false); returnFocus = null;
    setSelectedNode(null); setFocusStage(null); setOpenNotice(""); setAsking(null); setReason("");
    lookup = null; awaitingPage = undefined; awaitingRequest = undefined; lookups = 0; looked.clear();
    // Both kinds of navigation wait for this team's reset to finish.
    setSelectionTeam(next);
  }), { defer: true }));
  createEffect(() => { if (phaseFocus()?.team === selectionTeam()) { setSelectedNode(null); setPlanMode("layers"); } });
  const all = createMemo(() => props.view.groups.flatMap((group) => group.cards));
  // The service returns fresh objects on every poll. Key by the team and
  // seat so open details and keyboard focus survive only for the same seat.
  const seats = createMemo(() => new Map(props.view.members.map(member => [JSON.stringify([props.view.bar.id, member.id]), member])));
  // One bounded pass finds every member's own session row (G2 of zerus-rzvct).
  const memberRows = createMemo(() => memberSessions(props.view.members));
  const liveSessions = createMemo(() => {
    const live = new Set<string>();
    for (const member of props.view.members) {
      if (member.state === "removed") continue;
      const row = memberRows().get(member.id)?.row;
      if (row && isRunningMemberSession(row)) live.add(row.key);
    }
    return live.size;
  });
  const lead = () => props.view.members.find((member) => member.lead && member.id === props.view.bar.lead);
  const pendingLead = () => teams.unresolved().some(({ call }) => call.team === teamId() && call.action.member === props.view.bar.lead);
  // Waiting for you's Open task: the node it names, or the card a stage of that
  // number is folded into, is selected once. A node not on this page is looked
  // for from the first page through at most OPEN_NODE_PAGES pages; then a
  // notice says it was not found. The link is never dropped silently.
  createEffect(() => {
    const currentTeam = props.view.bar.id;
    if (selectionTeam() !== currentTeam) return;
    const wanted = openTeamNode();
    if (!wanted) { lookup = null; awaitingPage = undefined; awaitingRequest = undefined; return; }
    if (wanted.team !== currentTeam) return;
    if (lookup !== wanted) {
      lookup = wanted; lookups = 0; looked.clear(); awaitingPage = undefined; awaitingRequest = undefined;
      recoverySeen = props.view.queue_recovery?.id;
    }
    if (awaitingRequest !== undefined && props.view.queue_request !== awaitingRequest) return;
    const recovery = props.view.queue_recovery;
    if (recovery && recovery.id !== recoverySeen && recovery.after === awaitingPage && !props.view.after) {
      recoverySeen = recovery.id;
      looked.add(recovery.after);
      awaitingPage = null;
    }
    if (props.view.queue_pending || (awaitingPage !== undefined && (props.view.after ?? null) !== awaitingPage)) {
      setOpenNotice(tr("Looking for task #%1 on the board's pages…", wanted.node));
      return;
    }
    awaitingPage = undefined;
    awaitingRequest = undefined;
    const cards = all();
    const own = cards.find((candidate) => candidate.node === wanted.node);
    const parent = own ? undefined : cards.find((candidate) => candidate.stages.some((stage) => stage.node === wanted.node));
    if (own || parent) {
      setSelectedNode((own ?? parent)!.node); setFocusStage(parent ? wanted.node : null);
      setOpenNotice(""); setOpenTeamNode(null); lookups = 0; looked.clear();
      return;
    }
    if (lookups > 0 && props.view.after) looked.add(props.view.after);
    const next = props.view.next && !looked.has(props.view.next) ? props.view.next : null;
    const cursor = lookups === 0 && props.view.after ? null : lookups < OPEN_NODE_PAGES ? next : null;
    if (cursor !== null || (lookups === 0 && props.view.after)) {
      lookups++;
      awaitingPage = cursor;
      awaitingRequest = newRequestId();
      setOpenNotice(tr("Looking for task #%1 on the board's pages…", wanted.node));
      props.onPage(cursor, awaitingRequest);
      return;
    }
    setOpenNotice(tr("Task #%1 is not on the board's pages that were read.", wanted.node));
    setOpenTeamNode(null); lookups = 0; looked.clear();
  });
  const select = (node: number) => { rememberFocus(); batch(() => { setMembersOpen(false); setSelectedNode(node); setFocusStage(null); setOpenNotice(""); }); };
  const openRelated = (node: number) => {
    if (all().some(t => t.node === node)) select(node);
    else setOpenTeamNode({ team: props.view.bar.id, node });
  };
  const cancelLookup = () => {
    setOpenNotice(""); lookups = 0; looked.clear();
    if (openTeamNode()?.team === props.view.bar.id) setOpenTeamNode(null);
  };
  // Dismissal is viewer state only. Drop this team's outstanding Open task
  // lookup too, so its late page response cannot select a task again.
  const clearPreview = () => {
    setSelectedNode(null);
    setFocusStage(null);
    setAsking(null);
    setReason("");
    cancelLookup();
  };
  const dismissPreview = () => {
    const target = focusTarget();
    batch(() => { clearPreview(); setMembersOpen(false); });
    restoreFocus(target);
  };
  const showMembers = () => {
    rememberFocus();
    batch(() => { clearPreview(); setMembersOpen(true); });
  };
  const dismissKey = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || event.defaultPrevented || composing(event)) return;
    const target = event.target;
    if (!(target instanceof Element) || target.closest('input,textarea,select,[role="combobox"],[contenteditable]:not([contenteditable="false"]),[role="textbox"]')) return;
    const overlay = [...document.querySelectorAll('dialog[open],[aria-modal="true"],[role="dialog"],[role="menu"]')]
      .some((element) => element !== inspector && !element.closest('dialog:not([open]),[hidden],[aria-hidden="true"]'));
    if (overlay) return;
    // This native listener runs before the graph's delegated Escape handler.
    // Let that handler cancel its current link/edge gesture on the first key.
    const graph = target.closest("[data-team-graph]");
    if (graph?.querySelector('.team-plan-edge.selected,[role="status"] button')) return;
    if (selectedNode() === null && !openNotice() && !membersOpen()) return;
    event.preventDefault();
    event.stopPropagation();
    dismissPreview();
  };
  const dismissBlank = (event: MouseEvent) => {
    if (event.defaultPrevented || event.button !== 0 || !(event.target instanceof Element)) return;
    if (event.target.closest('.team-board-tools,.team-task-card,button,a,input,textarea,select,[contenteditable],[role="button"]')) return;
    dismissPreview();
  };
  const card = createMemo(() => all().find((candidate) => candidate.node === selectedNode()) ?? null);
  /** The inspector's evidence is of another revision than its decisions (review of #2531). */
  const [acceptBlocked, setAcceptBlocked] = createSignal<string>();
  const [evidenceUpdating, setEvidenceUpdating] = createSignal(false);
  const evidenceWait = () => evidenceUpdating() ? tr("The report and verdicts are being read again.") : undefined;
  /** Why an open reason form's Send waits: Accept and Return wait for matching evidence. */
  const formWaits = (button: TaskButton) => button.id === "accept" || button.id === "return" ? evidenceWait() : undefined;
  const inspectorOpen = () => !!card() || membersOpen();
  createEffect(on(() => [narrow(), card()?.node, membersOpen()] as const, () => {
    if (!narrow() || !inspectorOpen()) return;
    rememberFocus();
    queueMicrotask(() => {
      if (!narrow() || !inspectorOpen()) return;
      const active = document.activeElement;
      // Resizing an open inspector must keep its unsent input and focus.
      if (active instanceof HTMLElement && inspector.contains(active) && !active.closest("[hidden]")) return;
      inspector.querySelector<HTMLElement>('[data-team-detail] button[aria-label], [data-team-members]:not([hidden]) button[data-team-members-close]')?.focus({ preventScroll: true });
    });
  }));
  const editors = createTeamEditors(() => props.view, props.onAction);
  const addTaskWhy = () => props.addTaskBlocked ? props.addTaskBlocked() : teamTaskBlocked(props.view.bar, tasks.project());
  const send = (kind: string, fields: Record<string, unknown> = {}) => { if (kind === "swap_member") { editors.open(kind, String(fields.member)); return; } props.onAction(kind, fields); setAsking(null); setReason(""); };
  return (
    <div ref={workspace} class="team-tab" data-team-tab on:keydown={dismissKey}>
      <div class="team-overview">
      <TeamBar view={props.view} liveSessions={liveSessions()} busy={props.busy} onAction={(kind) => kind === "advance_base" ? setAdvance(true) : send(kind)}
        onSettings={props.onSettingsSave ? () => setSettingsView(props.view) : undefined} settingsBlocked={props.settingsBlocked}
        drawers={<><TeamDrawerButtons value={drawer()} counts={props.view.bar.counts} leadNotices={props.view.bar.counts.lead_notices} onOpen={(kind) => setDrawer(drawer() === kind ? null : kind)} />{props.barExtra}</>} />
      <Show when={props.view.bar.status === "running"}>
        <TeamLeadAvailability lead={lead()} row={memberRows().get(props.view.bar.lead)?.row}
          busy={props.busy} readOnly={props.readOnly} pending={pendingLead()} onAction={(kind, member) => send(kind, { member })} />
      </Show>
      <div class="team-shortcuts">
      <TeamLeadContact team={props.view.bar.id} revision={props.view.revision} status={props.view.bar.status}
        busy={props.busy} onAction={props.onAction} />
      <details class="team-manage">
        <summary>{tr("Manage team")}</summary>
      <TeamEditButtons view={props.view} busy={props.busy} open={editors.open} />
      </details>
      </div>
      </div>
      <Show when={settingsView()}><TeamSettingsDialog view={props.view} providerHome={props.providerHome} busy={props.busy || !!props.settingsBlocked}
        onSave={(call) => props.onSettingsSave!(call)} onClose={() => setSettingsView(undefined)} /></Show>
      <Show when={advance()}><TeamAdvanceBase team={props.view.bar.id} busy={props.busy}
        onCancel={() => setAdvance(false)} onAdvance={(commit, revision) => { props.onAction("advance_base", { commit }, revision); setAdvance(false); }} /></Show>
      <Show when={drawer()} keyed>{(kind) => <TeamDrawers kind={kind} view={props.view} busy={props.busy} onAction={props.onAction} onClose={() => setDrawer(null)}
        focusCard={kind === "cards" ? focusCard() : undefined} focusMember={kind === "cards" ? launchMember() : undefined} focusRequest={launchRequest()} />}</Show>

      {editors.dialogs()}
      <Show when={openNotice()}>{(text) => <div class="notice team-notice" role="status" data-team-open-notice><Icon name="info" size={16} /><span>{text()}</span></div>}</Show>
      <Show when={props.actionFailure}>{(reason) => <ActionFailureNotice failure={reason()} onDismiss={() => props.onDismissFailure?.()} />}</Show>
      <Show when={props.failure}>
        {(failure) => (
          <div class="notice danger team-notice" role="alert" data-team-failure>
            <Icon name="triangle-alert" size={16} />
            <span>{failure().code === "cursor_reset" ? failure().message : tr("Teams read failed: %1", failure().message)}</span>
          </div>
        )}
      </Show>
      <div class="team-body">
        <section class="team-main">
          <header class="team-board-head">
            <div class="team-mode-tabs" role="group" aria-label={tr("Team view")}>
              <button type="button" class="btn small" data-team-graph-mode aria-pressed={planMode() === "graph"} onClick={() => setPlanMode("graph")}>{tr("Graph")}</button>
              <button type="button" class="btn small" data-team-board-mode aria-pressed={planMode() === "board"} onClick={() => setPlanMode("board")}>{tr("Board")}</button>
              <button type="button" class="btn small" data-team-layers-mode aria-pressed={planMode() === "layers"} onClick={() => { setSelectedNode(null); setPlanMode("layers"); }}>{tr("Layers")}</button>
              <button type="button" class="btn small" data-team-lanes-mode aria-pressed={planMode() === "lanes"} onClick={() => setPlanMode("lanes")}>{tr("Lanes")}</button>
              <button type="button" class="btn small" data-team-profile-mode aria-pressed={planMode() === "profile"} onClick={() => setPlanMode("profile")}>{tr("Profile")}</button>
              <button type="button" class="btn small" data-team-tests-mode aria-pressed={planMode() === "tests" || planMode() === "builds"} onClick={() => setPlanMode("tests")}>{tr("Checks")}</button>
            </div>
            <span class="grow" /><button type="button" class="btn small team-members-toggle" data-team-members-toggle onClick={showMembers}><Icon name="users" size={12} />{tr("Members")}</button><button type="button" class="btn small" data-team-add-task disabled={!!addTaskWhy() || !["running", "paused"].includes(props.view.bar.status)} title={addTaskWhy()} onClick={props.onAddTask}><Icon name="plus" size={12} />{tr("Add task")}</button></header>
          <div class="team-canvas" data-team-task-drop={planMode() === "board" ? props.view.bar.id : undefined} classList={{ "team-canvas-board": planMode() === "board", "team-task-drop": planMode() === "board" && canDropTeamTask(props.view.bar) }}
            onDragOver={(event) => { if (planMode() === "board") teamTaskDragOver(event, props.view.bar); }}
            onDrop={(event) => { if (planMode() === "board") teamTaskDrop(event, props.view.bar); }}>
            <Switch>
              <Match when={planMode() === "board"}>
                <TeamBoard view={props.view} selected={selectedNode()} onSelect={select} onBlank={dismissBlank} />
              </Match>
              <Match when={planMode() === "graph"}>
                <Show when={all().length} fallback={<div class="empty team-empty"><Icon name="list-todo" size={24} /><h3>{tr("No tasks to draw yet")}</h3>
                  <button type="button" class="btn small" onClick={() => setPlanMode("layers")}>{tr("Open planned phases")}</button></div>}>
                  <PlanView view={props.view} busy={props.busy} selected={selectedNode()} onSelect={select} onSetDeps={(node, deps) => send("set_deps", { node, deps })} />
                </Show>
              </Match>
              <Match when={planMode() === "lanes"}>
                <LanesView view={props.view} selected={selectedNode()} onOpen={select} />
              </Match>
              <Match when={planMode() === "layers"}><PhasePane view={props.view} busy={props.busy} onOpen={select} /></Match>
              <Match when={true}><TeamDiagnostics view={props.view} mode={planMode()} setMode={setPlanMode} onOpen={select} /></Match>
            </Switch>
          </div>
          <div class="team-toolbar">
            <Show when={planMode() === "board" && ["running", "paused"].includes(props.view.bar.status)}><span class="team-note">{tr("Drop a Backlog or To do task here to send it to this team.")}</span></Show>
            {/* Add task says why it cannot open the form here, in the board's own
                toolbar row so the board keeps its grid (zerus-63rru.199 A6). */}
            <Show when={addTaskWhy()}>{(why) => <span class="team-note" data-team-add-task-why>{why()}</span>}</Show>
            <Show when={props.view.truncated}><span class="team-note">{tr("Some cards are not shown.")}</span></Show>
            <span class="grow" />
            <Show when={props.view.after}><button type="button" class="btn small" data-team-first-page onClick={() => { cancelLookup(); props.onPage(null); }}>{tr("First page")}</button></Show>
            <Show when={props.view.next}>
              {(cursor) => <button type="button" class="btn small" onClick={() => { cancelLookup(); props.onPage(cursor()); }}>{tr("More…")}</button>}
            </Show>
          </div>
        </section>
        <aside ref={inspector} class="team-inspector" classList={{ "team-inspector-open": inspectorOpen() }} data-team-inspector
          data-team-inspector-overlay={narrow() && inspectorOpen() ? "" : undefined}
          role={narrow() && inspectorOpen() ? "dialog" : "complementary"}
          aria-label={card() ? tr("Task details") : tr("Members")}>
            <Show when={card()}>
              {(shown) => (
                <div class="team-task-detail" data-team-detail>
                  <header class="team-task-detail-head">
                    <h3>{shown().title || tr("Task %1", shown().node)}</h3>
                    <button type="button" class="btn small" data-team-inspector-members onClick={showMembers}>{tr("Members")}</button>
                    <button type="button" class="icon-btn" aria-label={tr("Close")} title={tr("Close")} onClick={dismissPreview}><Icon name="x" size={16} /></button>
                  </header>
                  <div class="team-task-detail-body">
                    <dl class="team-facts">
                      <dt>{tr("Task")}</dt><dd>
                        <Show when={shown().task} fallback={tr("not sent yet")}>
                          {/* The task by its project with Open task; its UUID only in the tooltip (G15). */}
                          {(task) => <span class="team-task-ref" data-task-ref title={tr("Task %1 in %2", task().uuid, task().project)}>
                            <span class="team-block">{task().project}</span>
                            <button type="button" class="btn small" data-open-task onClick={() => openTeamTask(task().project, task().uuid)}>{tr("Open task")}</button>
                          </span>}
                        </Show>
                      </dd>
                      <dt>{tr("Role")}</dt><dd>{shown().role ? roleLabel(shown().role) : tr("Unknown")}</dd>
                      <dt>{tr("Pipeline")}</dt><dd>{shown().pipeline || tr("none")}</dd>
                      <dt>{tr("Assigned to")}</dt><dd>{shown().assignee || tr("free")}</dd>
                      <Show when={shown().kind === "stage"} fallback={<><dt>{tr("Implemented by")}</dt><dd>{shown().implementer || tr("nobody yet")}</dd></>}>
                        <dt>{tr("Checks the work of")}</dt><dd>{shown().implementer || tr("nobody yet")}</dd>
                      </Show>
                      <dt>{tr("Round")}</dt><dd>{shown().round}</dd>
                      <Show when={shown().assigned_base}>{(base) => <><dt>{tr("Assigned base")}</dt><dd class="mono" data-assigned-base title={base()}>{base().slice(0, 12)}</dd></>}</Show>
                      <Show when={shown().decided_by}><dt>{tr("Decided by")}</dt><dd>{tr(shown().decided_by)}</dd></Show>
                    </dl>
                    <Show when={shown().stages.length}>
                      <dl class="team-facts">
                        <For each={shown().stages}>{(stage) => (
                          <>
                            <dt aria-current={focusStage() === stage.node ? "true" : undefined} data-stage-focus={focusStage() === stage.node ? "" : undefined}>{tr("Stage %1", stage.index + 1)}</dt>
                            <dd data-stage-node={stage.node}><span class="team-block">{taskState(stage)}</span><span class="team-block">{stageLine(stage)}</span>
                              <Show when={!stageAgrees(shown(), stage)}><span class="team-block" data-stage-inconsistent>{tr("Its facts disagree with this task.")}</span></Show></dd>
                          </>
                        )}</For>
                      </dl>
                    </Show>
                    <TaskDependencies cards={all()} onOpen={openRelated} task={shown()} status={props.view.bar.status} busy={props.busy} onSetDeps={(deps) => send("set_deps", { node: shown().node, deps })} />
                    <TaskEvidence team={props.view.bar.id} card={shown()} revision={props.view.revision} onUpdating={setEvidenceUpdating}
                      onAcceptBlocked={setAcceptBlocked} onCards={card => batch(() => {
                        setLaunchMember(undefined); setFocusCard(card); setLaunchRequest(n => n + 1); setDrawer("cards");
                      })} onReports={() => setDrawer("reports")} />
                    <TaskActions card={shown()} teamStatus={props.view.bar.status} busy={props.busy} onAction={(kind) => send(kind, { node: shown().node })}
                      evidenceUpdating={evidenceWait()} acceptBlocked={acceptBlocked()}
                      onReason={(button) => { setAsking(button); setReason(""); }} />
                    <Show when={asking()}>
                      {(button) => (
                        <div class="team-reason">
                          <TextInput class="field" aria-label={tr("Reason")} historyKey={`team-reason-${shown().node}`}
                            placeholder={button().id === "return" ? tr("What must change?") : tr("Why is it cancelled?")}
                            value={reason()} onInput={(event) => setReason(event.currentTarget.value)} />
                          {/* An open Return waits with the toolbar while the evidence is of
                              another revision; its draft is kept (review of #2531). */}
                          <button type="button" class="btn small primary" disabled={!reason().trim() || !!formWaits(button())}
                            title={formWaits(button())} data-reason-send
                            onClick={() => send(button().id, { node: shown().node, reason: reason() })}>{tr("Send")}</button>
                          <button type="button" class="btn small" onClick={() => setAsking(null)}>{tr("Cancel")}</button>
                        </div>
                      )}
                    </Show>
                    <TaskPlacement view={props.view} task={shown()} busy={props.busy}
                      unresolved={!!props.placementUnresolved?.(shown().node)} otherFormOpen={!!asking()}
                      onOpen={() => setAsking(null)} onAction={props.onAction} />
                  </div>
                </div>
              )}
            </Show>
            <section class="team-members" data-team-members hidden={!!card()} aria-label={tr("Members")}>
              <header class="team-section-head"><Icon name="users" size={14} /><h3>{tr("Members")}</h3><span class="count">{props.view.members.length}</span><span class="grow" /><button type="button" class="icon-btn team-members-close" data-team-members-close aria-label={tr("Close")} title={tr("Close")} onClick={dismissPreview}><Icon name="x" size={16} /></button></header>
              <For each={[...seats().keys()]}>
                {(key) => <MemberCard project={props.view.bar.project} member={seats().get(key)!} teamStatus={props.view.bar.status} cards={all()} busy={props.busy} onSelect={select}
                  session={memberRows().get(seats().get(key)!.id)} onAction={(kind, id) => { if (WINDOW_ONLY_MEMBER_ACTIONS.has(kind)) { batch(() => { setFocusCard(undefined); setLaunchMember(id); setLaunchRequest((n) => n + 1); setDrawer("cards"); }); } else send(kind, { member: id }); }} />}
              </For>
            </section>
        </aside>
      </div>
    </div>
  );
}

/** The two exits from an uncertain action; nothing repeats it by itself. */
export function TeamUncertain(props: { detail: string; busy: boolean; onCheck: () => void; onDismiss: () => void }) {
  return (
    <div class="notice warn team-uncertain" role="alert" data-team-uncertain>
      <Icon name="triangle-alert" size={16} />
      <span>{props.detail}</span>
      <span class="team-finding-actions">
        <button type="button" class="btn small primary" disabled={props.busy} onClick={props.onCheck}>{tr("Check")}</button>
        <button type="button" class="btn small" disabled={props.busy} onClick={props.onDismiss}>{tr("Dismiss")}</button>
      </span>
    </div>
  );
}

/** The two store seams stay separate from rendering and following. */
function selectedLeadBinding() {
  const row = selected();
  if (!row) return { state: "none" as const };
  const opened = navigationTeamFor(row);
  if (opened) return { state: "lead" as const, team: opened };
  const identity = rowIdentity(row);
  // Without the computer's machine UUID no binding can be verified: no lookup.
  return identity.machine ? teams.teamOfSession(identity) : { state: "unknown" as const };
}
const actionReason = (source: string) => teams.failureFor(source);

/** Every unresolved call keeps its own identity and explicit Check/Dismiss. */
export function TeamUnresolvedList(props: { entries: readonly UnresolvedCall[]; busy: boolean; onCheck: (entry: UnresolvedCall) => void; onDismiss: (entry: UnresolvedCall) => void }) {
  return <For each={props.entries}>{(entry) => <section class="team-unresolved-entry" data-team-request={entry.call.request_id}>
    <div class="team-unresolved-name">{entry.call.team_name || entry.call.team}</div>
    <TeamUncertain detail={entry.detail} busy={props.busy} onCheck={() => props.onCheck(entry)} onDismiss={() => props.onDismiss(entry)} />
  </section>}</For>;
}

/** Selection and list changes rebind the tab; old reads settle before new ones. */
export function TeamTab() {
  const binding = createMemo(selectedLeadBinding);
  const target = createMemo(() => {
    const row = selected(), found = binding();
    return { key: JSON.stringify([row?.key, machineCards[row?.computer ?? ""]?.machine_id, row?.launchId, row?.runId]), team: found.state === "lead" ? found.team : undefined };
  }, undefined, { equals: (a, b) => a.key === b.key && a.team === b.team });
  const scope = followTeamScope(target, { close: () => teams.closeTeam(), open: (id) => teams.openTeam(id) });
  const sourceFor = (scope: TeamScope) => `team-tab:${scope.key}:${scope.team ?? ""}`;
  const source = () => sourceFor(target());
  createEffect(on(target, (_next, previous) => {
    if (previous) {
      teams.clearFailure(sourceFor(previous));
      if (teams.confirmation()?.call.team === previous.team) teams.cancelConfirmation();
    }
  }));
  onCleanup(() => { teams.clearFailure(source()); });
  const leadChanged = createMemo(() => {
    const row = selected(), current = target(), ready = scope.ready(), shown = teams.team();
    return !!row && !!shown && !!navigationTeamFor(row) && ready?.key === current.key && ready.team === current.team && shown?.bar.id === current.team
      && !rowIsSession(row, shown.members.find((member) => member.id === shown.bar.lead)?.session);
  });
  const view = createMemo(() => {
    const current = target(), ready = scope.ready(), shown = teams.team();
    return !leadChanged() && ready?.key === current.key && ready.team === current.team && shown?.bar.id === current.team ? shown : undefined;
  });
  return <>
    <Show when={scope.failure()}>{(reason) => <div class="notice danger team-notice" role="alert"><Icon name="triangle-alert" size={16} /><span>{reason()}</span></div>}</Show>
    <Show when={view()} fallback={
      <div class="team-loading" role="status" data-team-waiting>
        <span class="dim">{leadChanged() ? tr("The team's lead session has changed. Open it from Teams again.") : binding().state === "none" ? tr("This session is not a team lead.") : binding().exhausted ? tr("Could not find this session's team here. Open it from Teams.") : tr("Finding the team of this session…")}</span>
      </div>
    }>{(current) => <TeamBody view={current()} source={source()} barExtra={<OpenTeamPageButton team={current().bar.id} />}
      onAddTask={() => { const fresh = view(); if (fresh) requestTeamTask(fresh.bar); }} />}</Show>
    <Show when={!view() && actionReason(source())}>{(reason) => <ActionFailureNotice failure={reason()} onDismiss={() => teams.clearFailure(source())} />}</Show>
    <TeamUnresolvedList entries={teams.unresolved()} busy={teams.busy()} onCheck={(entry) => void teams.check(entry, source())} onDismiss={(entry) => void teams.dismiss(entry, source())} />
    <TeamConfirmDialog source={source()} />
  </>;
}
