import { For, Index, Show, batch, createEffect, createMemo, createResource, createSignal, on, onCleanup } from "solid-js";
import { boardBinding } from "../../extensions/boardWorkspace";
import {
  boardHistory, boardMembers, boardProviders, boardRights, boardUuid, changeBoard, changeBoardAccess, readBoard, validStages, watchBoard,
  type AccessChange, type BoardLink,
  type BoardBinding, type BoardChange, type BoardEvent, type BoardHistory, type BoardPage, type BoardProvider, type BoardTask,
} from "../../extensions/boards";
import { tr, trNoop } from "../../i18n";
import { selected, setPage } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { Dropdown } from "../lib/Dropdown";
import { TextArea, TextInput } from "../lib/TextField";
import { Icon } from "../lib/icons";
import { BoardWorkflowPreview } from "./BoardWorkflowPreview";
import { BoardAccessPanel } from "./ExtensionBoardAccess";
import { BoardTaskLink, localTaskTarget } from "./ExtensionBoardLink";
import { BoardJobs } from "./ExtensionBoardJobs";
import "../styles/extension-board.css";

const lanes = ["todo", "working", "review", "accepted"] as const;
const statuses = {
  todo: trNoop("To do"), working: trNoop("In progress"), review: trNoop("In review"), accepted: trNoop("Accepted"),
};
const events = {
  create: trNoop("Created"), start: trNoop("Started"), submit: trNoop("Report submitted"),
  return: trNoop("Returned for rework"), accept: trNoop("Accepted"), reassign: trNoop("Reassigned"),
  link: trNoop("Linked Zerus task"), unlink: trNoop("Unlinked Zerus task"),
} satisfies Record<BoardEvent["action"], string>;

type Context = { provider: BoardProvider; binding?: BoardBinding };
const sameProvider = (a: BoardProvider, b?: BoardProvider) => a.id === b?.id && a.digest === b.digest && a.packageRevision === b.packageRevision;
const sameContext = (a?: Context, b?: Context) => a === b || !!a && !!b && sameProvider(a.provider, b.provider)
  && a.binding?.machine === b.binding?.machine && a.binding?.conversation === b.binding?.conversation;
// The page and tab share a preference, never a cached board or a draft.
const [preferred, prefer] = createSignal<BoardProvider>();

export const BoardScreen = () => <BoardHost scope="page" />;
export const BoardTab = () => <BoardHost scope="tab" />;

function BoardHost(props: { scope: "page" | "tab" }) {
  const sources = createMemo(() => boardProviders(props.scope));
  const context = createMemo<Context | undefined>(() => {
    const providers = sources();
    const provider = providers.find(p => sameProvider(p, preferred())) ?? providers[0];
    if (!provider) return;
    if (props.scope === "page") return { provider };
    const binding = boardBinding(selected());
    if (binding) return { provider, binding };
  }, undefined, { equals: sameContext });
  return <Show keyed when={context()}>{target =>
    <section class="xb" aria-label={tr("Task boards")}>
      <header class="xb-head">
        <h2><Icon name="layers" size={18} />{tr("Task boards")}</h2>
        <Show when={sources().length > 1} fallback={<bdi class="ell" dir="ltr">{target.provider.id}</bdi>}>
          <Dropdown class="field" aria-label={tr("Extensions")} value={target.provider.id}
            options={sources().map(p => ({ value: p.id, label: p.id }))}
            onChange={id => {
              const next = sources().find(p => p.id === id);
              if (next) prefer(next);
            }} />
        </Show>
        <Show when={target.binding && boardProviders("page").some(p => sameProvider(p, target.provider))}>
          <button type="button" class="btn ghost" onClick={() => {
            if (context() !== target || !boardProviders("page").some(p => sameProvider(p, target.provider))) return;
            prefer(target.provider); setPage("boards");
          }}>{tr("Open full board")}<Icon name="arrow-up-right" size={13} /></button>
        </Show>
      </header>
      <BoardSession {...target} />
    </section>
  }</Show>;
}

const occupied = trNoop("Another operation is in progress. Refresh the board in a moment.");
const stale = trNoop("This board changed. Refresh before continuing.");
const unreadable = trNoop("Could not load this board.");
const unknown = trNoop("Could not confirm the change. Refresh the board before trying again.");
const invalid = trNoop("Check the title, assignee and notes.");
const denied = trNoop("Access denied. Check the token and the role needed for this action.");
const ACCESS = "@access"; // Outside the task id alphabet.

function BoardSession(props: Context) {
  const [identity, setIdentity] = createSignal<{ token?: string }>({});
  return <Show keyed when={identity()}>{session =>
    <BoardView {...props} token={session.token} enter={token => setIdentity({ token })} />
  }</Show>;
}

// A view lives for one package digest and one exact conversation (or none).
// Never update a draft or retry a mutation in response to a background read.
function BoardView(props: Context & { token?: string; enter(token?: string): void }) {
  const { provider, binding } = props;
  const auth: [string] | [] = props.token ? [props.token] : [];
  const [page, showPage] = createSignal<BoardPage>();
  const [busy, setBusy] = createSignal(false);
  const [blocked, block] = createSignal<string>();
  const [error, fail] = createSignal<string>();
  const [editor, edit] = createSignal<string>();
  const [history, showHistory] = createSignal<BoardHistory>();
  const [lastEvent, setLastEvent] = createSignal<BoardEvent>();
  const [olderTasks, setOlderTasks] = createSignal(false);
  const [olderHistory, setOlderHistory] = createSignal(false);
  const current = createMemo(() => page()?.tasks.find(t => t.task === editor()));
  let disposed = false, watching = false;
  onCleanup(() => { disposed = true; });

  const problem = (reason: unknown) => block(reason === "permissions" ? denied : reason === "busy" ? occupied : reason === "stale" || reason === "conflict" ? stale : unreadable);
  async function load(cursor?: number, minimum?: number) {
    if (disposed || busy()) return;
    setBusy(true);
    try {
      const next = await readBoard(provider, binding, cursor, ...auth);
      if (disposed) return;
      if (next.revision < (minimum ?? page()?.revision ?? 0) || cursor != null && page()?.revision !== next.revision) {
        block(stale);
        return;
      }
      batch(() => {
        const keepEditor = cursor == null && !olderTasks() && page()?.revision === next.revision;
        showPage(next);
        setOlderTasks(cursor != null);
        block(undefined);
        fail(undefined);
        // Keep the new-task draft. A task action needs a new inspection
        // after changing pages or refreshing a superseded revision.
        if (editor() && editor() !== ACCESS && !keepEditor) close();
      });
    } catch (reason) { if (!disposed) problem(reason); }
    finally { setBusy(false); }
  }

  createEffect(on(pageHidden, hidden => {
    if (hidden) return;
    if (!page()) void load();
    const timer = setInterval(async () => {
      const viewed = page();
      if (!viewed || watching || busy() || blocked()) return;
      watching = true;
      try {
        const changed = await watchBoard(provider, binding, viewed.revision, ...auth);
        if (!disposed && !busy() && viewed === page() && changed) block(stale);
      } catch (reason) {
        // Contention during a background read is transient. Leave the
        // current view intact and let the next scheduled read check again.
        if (reason !== "busy" && !disposed && !busy() && viewed === page()) problem(reason);
      } finally { watching = false; }
    }, 4000);
    onCleanup(() => clearInterval(timer));
  }));

  async function inspect(task: string, cursor?: number) {
    if (disposed || busy() || blocked() || !page()?.tasks.some(row => row.task === task)) return;
    setBusy(true);
    try {
      const result = await boardHistory(provider, task, binding, cursor, ...auth);
      if (disposed) return;
      if (result.revision !== page()?.revision) { block(stale); return; }
      batch(() => {
        fail(undefined);
        showHistory(result);
        if (cursor == null) {
          // A link can change while a report awaits review. Keep the report
          // visible only for this exact task, attempt and stage.
          const row = page()?.tasks.find(item => item.task === task);
          setLastEvent(result.events.find(event => event.note && event.attempt === row?.attempt &&
            (event.action === "return" ? event.nextStage ?? event.stage ?? 1 : event.stage ?? 1) === (row.stage ?? 1)) ?? result.events[0]);
        }
        setOlderHistory(cursor != null);
        edit(task);
      });
    } catch (reason) { if (!disposed) problem(reason); }
    finally { setBusy(false); }
  }

  async function send(change: BoardChange) {
    const viewed = page();
    if (disposed || !viewed || blocked() || busy() || pageHidden()) return;
    if (change.action === "create" ? editor() !== "" : change.task !== current()?.task) return;
    const row = current(), rights = boardRights(viewed, row);
    if (!(change.action === "start" || change.action === "submit" ? rights.work
      : change.action === "accept" || change.action === "return" ? rights.review : rights.lead)) return;
    if ("link" in change && change.link && !localTaskTarget(change.link)) return;
    if (row && change.action !== "create" && (viewed.protected || row.stages)) {
      change = { ...change, attempt: row.attempt, stage: row.stage ?? 1 };
    }
    setBusy(true);
    fail(undefined);
    let revision: number;
    try {
      revision = await changeBoard(provider, viewed.revision, change, binding, ...auth);
    } catch (reason) {
      if (!disposed) {
        if (reason === "invalid") fail(invalid);
        else if (reason === "permissions") fail(denied);
        else block(reason === "busy" ? occupied : reason === "stale" || reason === "conflict" ? stale : unknown);
      }
      return;
    } finally { setBusy(false); }
    if (!disposed) {
      edit(undefined);
      await load(undefined, revision);
    }
  }

  async function manage(input: AccessChange) {
    const viewed = page();
    if (disposed || !viewed || !boardRights(viewed).lead || binding || editor() !== ACCESS || locked() || pageHidden()) return;
    setBusy(true);
    try {
      const credential = await changeBoardAccess(provider, viewed.revision, input, ...auth);
      if (disposed) return;
      setBusy(false);
      await load(undefined, viewed.revision + 1);
      if (!disposed) return credential;
    } catch (reason) {
      if (!disposed) block(reason === "permissions" ? denied : reason === "stale" ? stale : unknown);
    } finally { setBusy(false); }
  }

  const close = () => { edit(undefined); showHistory(undefined); setLastEvent(undefined); fail(undefined); };
  const visible = () => editor() !== undefined;
  const locked = () => !!blocked() || busy();
  const workspace = () => !binding || boardProviders("page").some(p => sameProvider(p, provider));
  const access = () => { close(); edit(ACCESS); };
  return <>
    <div class="xb-tools">
      <div class="xb-note">{binding ? tr("Tasks created here are linked to this session.")
        : tr("This computer hosts the board. Assigning a name does not notify anyone or start an agent.")}</div>
      <Show when={props.token}>
        <Show when={page()}>{access =>
          <span class="xb-role" title={access().actor}>{access().role === "lead" ? tr("Lead") : tr("Member")}</span>
        }</Show>
        <button type="button" class="btn ghost" disabled={busy()} onClick={() => props.enter()}>{tr("Use desktop access")}</button>
      </Show>
      <Show when={workspace() && (page()?.protected || !binding && page()?.protected === false)}>
        <button type="button" class="btn" disabled={busy() || editor() === ACCESS} onClick={access}>
          {tr("Board access")}
        </button>
      </Show>
      <button type="button" class="btn ghost" disabled={busy()} onClick={() => void load()}>
        <Icon name="refresh-cw" size={14} />{tr("Refresh")}
      </button>
      <Show when={page() && boardRights(page()!).lead}>
        <button type="button" class="btn primary" disabled={locked() || editor() === ""}
          onClick={() => { close(); edit(""); }}><Icon name="plus" size={14} />{tr("New task")}</button>
      </Show>
    </div>
    <Show when={blocked()}>{message => <div class="xb-error" role="alert">{tr(message())}</div>}</Show>
    <Show when={page()} fallback={<Show when={busy()}><p role="status">{tr("Loading…")}</p></Show>}>{snapshot =>
      <div class="xb-body" classList={{ inspecting: visible() }} aria-busy={busy()}>
        <div class="xb-list">
          <Show when={snapshot().tasks.length} fallback={
            <div class="xb-empty"><Icon name="layers" size={26} />{binding ? tr("No tasks linked to this session.") : tr("No tasks yet")}</div>
          }>
            <div class="xb-grid">
              <For each={lanes}>{lane => {
                const tasks = createMemo(() => snapshot().tasks.filter(row => row.status === lane));
                return <section class="xb-lane" data-lane={lane}>
                  <h3>{tr(statuses[lane])}<span>{tasks().length}</span></h3>
                  <For each={tasks()}>{row =>
                    <button class="xb-card" type="button" aria-pressed={editor() === row.task}
                      disabled={locked()} onClick={() => void inspect(row.task)}>
                      <strong dir="auto">{row.title}</strong>
                      <Show when={row.stages}>{stages =>
                        <span class="xb-progress">
                          <span>{tr("Stage %1 of %2", row.stage ?? 1, stages().length)}</span>
                          <bdi>{stages()[(row.stage ?? 1) - 1]}</bdi>
                          <Show when={row.round}>{round => <span>{tr("Round %1", round())}</span>}</Show>
                        </span>
                      }</Show>
                      <Show when={row.escalated}><span class="xb-alert">{tr("Needs reassignment")}</span></Show>
                      <span class="xb-line"><bdi class="ell">{row.assignee}</bdi>
                        <Show when={row.binding}><span title={tr("Linked session")}><Icon name="link" size={13} /></span></Show>
                        <Show when={row.link}><span title={tr("Linked Zerus task")}><Icon name="list-todo" size={13} /></span></Show>
                      </span>
                    </button>
                  }</For>
                </section>;
              }}</For>
            </div>
          </Show>
          <Show when={olderTasks()}>
            <button type="button" class="btn ghost" disabled={locked()} onClick={() => void load()}>{tr("Latest")}</button>
          </Show>
          <Show when={snapshot().next != null}>
            <button type="button" class="btn ghost" disabled={locked()} onClick={() => void load(snapshot().next)}>{tr("Older")}</button>
          </Show>
        </div>
        <Show when={visible()}>
          <aside class="xb-editor">
            <div class="xb-editor-head">
              <h3>{editor() === ACCESS ? tr("Board access") : current() ? tr("Task details") : tr("New task")}</h3>
              <button type="button" class="btn ghost" disabled={busy()} onClick={close}>{tr("Close")}</button>
            </div>
            <Show when={error()}>{message => <p role="alert" class="xb-error">{tr(message())}</p>}</Show>
            <Show when={editor() === ACCESS}>
              <BoardAccessPanel {...props} page={snapshot()} linked={!!binding} change={manage} locked={locked()} />
            </Show>
            <Show when={editor() === ""}>
              <NewTask {...props} page={snapshot()} locked={locked()} send={send} />
            </Show>
            <Show when={current()}>{item =>
              <>
                <Show keyed when={item().task}>{_task => <>
                  <TaskActions {...props} row={item()} latest={lastEvent()} page={snapshot()} locked={locked()} send={send} />
                  <Show when={workspace()}>
                    <BoardJobs provider={provider} binding={binding} page={snapshot()} row={item()} token={props.token}
                      locked={locked()} refresh={() => block(stale)} />
                  </Show>
                </>}</Show>
                <Show when={history()}>{rows =>
                  <section class="xb-history">
                    <h3>{tr("Task history")}</h3>
                    <ol>
                      <For each={rows().events}>{event =>
                        <li>
                          <div class="xb-line"><strong>{event.escalated && event.action === "return"
                            ? tr("Reassignment requested") : tr(events[event.action])}</strong>
                            <Show when={event.attempt > 0}><span>{tr("Attempt %1", event.attempt)}</span></Show>
                          </div>
                          <bdi>{event.assignee}</bdi>
                          <Show when={event.stageName}><p>
                            <Show when={event.round}>{round => <>{tr("Round %1", round())} / </>}</Show>
                            {tr("Stage %1", event.stage ?? 1)} / <bdi>{event.stageName}</bdi>
                          </p></Show>
                          <Show when={event.nextRound && event.nextRound !== event.round}>
                            <p>{tr("Next up in round %1", event.nextRound!)} / <bdi>{item().stages?.[event.nextStage! - 1]}</bdi></p>
                          </Show>
                          <Show when={event.actor && event.actor !== "local"}><code dir="ltr">{event.actor === "owner" ? tr("Owner") : event.actor}</code></Show>
                          <Show when={event.note && event.revision !== lastEvent()?.revision}><p dir="auto">{event.note}</p></Show>
                        </li>
                      }</For>
                    </ol>
                    <Show when={olderHistory()}>
                      <button type="button" class="btn ghost" disabled={locked()}
                        onClick={() => void inspect(item().task)}>{tr("Latest")}</button>
                    </Show>
                    <Show when={rows().next != null}>
                      <button type="button" class="btn ghost" disabled={locked()}
                        onClick={() => void inspect(item().task, rows().next)}>{tr("Older")}</button>
                    </Show>
                  </section>
                }</Show>
              </>
            }</Show>
          </aside>
        </Show>
      </div>
    }</Show>
  </>;
}

type Editor = Context & { page: BoardPage; token?: string; locked: boolean; send(change: BoardChange): Promise<void> };
const valid = (value: string, limit: number) => value.trim().length > 0 && [...value.trim()].length <= limit;

function NewTask(props: Editor) {
  const [title, setTitle] = createSignal("");
  const [assignee, setAssignee] = createSignal("");
  const [memberId, setMember] = createSignal("");
  const [stages, setStages] = createSignal<string[]>([]);
  const [link, setLink] = createSignal<BoardLink>();
  const labels = () => props.page.workflow?.stages.map(step => step.id) ?? stages().map(name => name.trim());
  const ready = () => !props.locked && valid(title(), 160) && valid(assignee(), 60) &&
    (!memberId() || boardUuid(memberId())) && (!labels().length || validStages(labels())) &&
    (!link() || !!localTaskTarget(link()!));
  return <form class="xb-form" onSubmit={event => {
    event.preventDefault();
    if (ready()) void props.send({ action: "create", task: crypto.randomUUID(), title: title().trim(), assignee: assignee().trim(),
      ...(memberId() ? { memberId: memberId() } : {}), ...(labels().length ? { stages: labels() } : {}), ...(link() ? { link: link() } : {}) });
  }}>
    <label>{tr("Task title")}<TextInput class="field" required maxLength={320} value={title()} onInput={e => setTitle(e.currentTarget.value)} /></label>
    <label>{tr("Assignee")}<TextInput class="field" required maxLength={120} value={assignee()} onInput={e => setAssignee(e.currentTarget.value)} /></label>
    <Show when={props.page.protected}><MemberField {...props} value={memberId()} change={setMember} /></Show>
    <Show when={props.page.workflow}>{workflow =>
      <BoardWorkflowPreview workflow={workflow()} />
    }</Show>
    <Show when={!props.page.workflow && stages().length}>
      <div class="xb-stages">
        <p>{tr("Give each stage a different name. Approval advances the task to the next stage.")}</p>
        <Index each={stages()}>{(name, index) =>
          <div class="xb-search">
            <span>{index + 1}</span>
            <TextInput class="field" aria-label={tr("Stage %1", index + 1)} required maxLength={120} value={name()}
              onInput={event => {
                const next = event.currentTarget.value;
                setStages(rows => rows.map((row, i) => index === i ? next : row));
              }} />
            <button type="button" class="btn ghost" aria-label={tr("Remove stage %1", index + 1)}
              onClick={() => setStages(rows => rows.filter((_, i) => index !== i))}><Icon name="trash" size={14} /></button>
          </div>
        }</Index>
      </div>
    </Show>
    <Show when={!props.page.workflow}>
      <button class="btn ghost" type="button" disabled={stages().length >= 12} onClick={() => setStages(rows => [...rows, ""])}>
        <Icon name="plus" size={13} />{tr("Add stage")}
      </button>
    </Show>
    <BoardTaskLink editable link={link()} choose={setLink} locked={props.locked} />
    <Show when={props.binding}><p>{tr("This computer hosts the board. Assigning a name does not notify anyone or start an agent.")}</p></Show>
    <button class="btn primary" type="submit" disabled={!ready()}>{tr("Create task")}</button>
  </form>;
}

function MemberField(props: Editor & { value: string; change(id: string): void }) {
  // The bound tab never obtains the board-wide access list.
  const [members] = createResource(
    () => !props.binding && boardRights(props.page).lead ? props.page.revision : false,
    revision => boardMembers(props.provider, revision, props.token).catch(() => undefined),
  );
  const choices = () => (members() ?? []).filter(member => member.role === "member");
  return <div class="xb-stages">
    <span>{tr("Member ID")}</span>
    <Show when={members() && (!props.value || choices().some(m => m.memberId === props.value))}
      fallback={<>
        <TextInput class="field" dir="ltr" maxLength={36} aria-label={tr("Member ID")} value={props.value}
          aria-invalid={!!props.value && !boardUuid(props.value)}
          onInput={event => props.change(event.currentTarget.value.trim().toLowerCase())} />
        <span class="xb-note">{tr("Leave blank for a lead to perform the work.")}</span>
      </>}>
      <Dropdown class="field" value={props.value} aria-label={tr("Member ID")} onChange={props.change}
        options={[{ value: "", label: tr("Lead") }, ...choices().map(m => ({ value: m.memberId, label: m.memberId }))]} />
    </Show>
  </div>;
}

function TaskActions(props: Editor & { row: BoardTask; latest?: BoardEvent }) {
  const { task, title, status, assignee, binding, stages, stage = 1, workflow, round, escalated } = props.row;
  const lastRound = !!workflow && round === workflow.maxRounds;
  const rights = () => boardRights(props.page, props.row);
  const [note, setNote] = createSignal("");
  const [assigning, choose] = createSignal(false);
  const [name, rename] = createSignal("");
  const [member, setMember] = createSignal(props.row.memberId ?? "");
  const sameMember = () => member() === (props.row.memberId ?? "");
  const needsMemberChange = () => escalated && props.page.protected && sameMember();
  return <div class="xb-form">
    <strong dir="auto">{title}</strong>
    <div class="xb-line"><span>{tr(statuses[status])}</span><bdi>{assignee}</bdi></div>
    <Show when={props.row.memberId}><code dir="ltr">{props.row.memberId}</code></Show>
    <Show when={workflow}>{flow => <b>{tr("Round %1 of %2", round!, flow().maxRounds)}</b>}</Show>
    <Show when={stages}>{steps =>
      <ol class="xb-track">
        <For each={steps()}>{(step, index) =>
          <li aria-current={index() + 1 === stage && status !== "accepted" ? "step" : undefined}>
            <Show when={status === "accepted" || index() + 1 < stage} fallback={<span>{index() + 1}</span>}>
              <Icon name="check" size={14} />
            </Show>
            <bdi>{step}</bdi>
          </li>
        }</For>
      </ol>
    }</Show>
    <Show when={props.latest?.note}>
      <div class="xb-report">
        <b>{props.latest!.escalated && props.latest!.action === "return" ? tr("Reassignment requested") : tr(events[props.latest!.action])}</b>
        <p dir="auto">{props.latest!.note}</p>
      </div>
    </Show>
    <Show when={binding}>{target =>
      <details class="xb-binding">
        <summary><Icon name="link" size={13} />{tr("Linked session")}</summary>
        <dl>
          <dt>{tr("Computer")}</dt><dd><code dir="ltr">{target().machine}</code></dd>
          <dt>{tr("Conversation")}</dt><dd><code dir="ltr">{target().conversation}</code></dd>
        </dl>
      </details>
    }</Show>
    <BoardTaskLink link={props.row.link} locked={props.locked} editable={rights().lead && status !== "accepted"}
      choose={link => void props.send(link ? { action: "link", task, link } : { action: "unlink", task })} />
    <Show when={status !== "accepted"}>
      <Show when={assigning()} fallback={<>
        <Show when={status === "todo" && rights().work}>
          <button type="button" class="btn primary" disabled={props.locked} onClick={() => void props.send({ action: "start", task })}>
            {props.row.attempt && props.latest?.action === "return" ? tr("Start next attempt") : tr("Start task")}
          </button>
        </Show>
        <Show when={status === "working" && rights().work || status === "review" && rights().review}>
          <Show when={status === "review" && workflow}>{flow =>
            <div classList={{ "xb-alert": lastRound }} class="xb-hint">{lastRound
              ? tr("Returning this report pauses the task until a lead reassigns it.")
              : tr("Rework starts at %1 in round %2.", flow().stages[stage - 1].onReturn, round! + 1)}</div>
          }</Show>
          <label>{status === "working" ? tr("Report") : tr("What needs to change?")}
            <TextArea rows={3} class="field" maxLength={1000} value={note()} onInput={e => setNote(e.currentTarget.value)} />
          </label>
          <button type="button" class="btn" classList={{ primary: status === "working" }} disabled={props.locked || !valid(note(), 500)}
            onClick={() => void props.send({ action: status === "working" ? "submit" : "return", task, note: note().trim() })}>
            {status === "working" ? tr("Submit report") : lastRound ? tr("Request reassignment") : tr("Return for rework")}
          </button>
        </Show>
        <Show when={status === "review" && rights().review}>
          <button type="button" class="btn primary" disabled={props.locked || !!note().trim()} onClick={() => void props.send({ action: "accept", task })}>
            {stages && stage < stages.length ? tr("Accept stage") : tr("Accept")}
          </button>
        </Show>
        <Show when={escalated}>
          <div class="xb-alert">{rights().lead ? tr("Reassign this task to restart at the first stage.")
            : tr("Waiting for a lead to reassign this task.")}</div>
        </Show>
        <Show when={!escalated && status === "review" && props.page.protected && !rights().review}>
          <p>{tr("Another lead must review this report.")}</p>
        </Show>
        <Show when={rights().lead}>
          <button type="button" class="btn ghost" disabled={props.locked} onClick={() => choose(true)}>{tr("Reassign")}</button>
        </Show>
      </>}>
        <label>{tr("Assignee")}<TextInput class="field" maxLength={120} value={name()} onInput={e => rename(e.currentTarget.value)} /></label>
        <Show when={props.page.protected}><MemberField {...props} value={member()} change={setMember} /></Show>
        <p>{escalated ? tr("Reassigning restarts the task at stage 1 in round 1.") : tr("Reassigning moves this task back to To do.")}</p>
        <Show when={needsMemberChange()}>
          <div class="xb-alert">{props.row.memberId ? tr("Choose another member or a lead.")
            : tr("Choose a member. You can add one in Board access on the full board.")}</div>
        </Show>
        <button type="button" class="btn primary" disabled={props.locked || !valid(name(), 60) || !!member() && !boardUuid(member()) ||
          needsMemberChange() || name().trim() === assignee && sameMember()}
          onClick={() => void props.send({ action: "reassign", task, assignee: name().trim(), ...(member() ? { memberId: member() } : {}) })}>{tr("Reassign")}</button>
        <button type="button" class="btn ghost" onClick={() => choose(false)}>{tr("Cancel")}</button>
      </Show>
    </Show>
  </div>;
}
