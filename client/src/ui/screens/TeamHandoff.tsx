import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { checkHandoff, exportPlannerHistory, handoffHistory, type Handoff, type PlannerExport } from "../../extensions/teamHandoff";
import { tr } from "../../i18n";
import { headerOf } from "../../store/organization";
import { openTasks } from "../../store/taskNavigation";
import { Icon } from "../lib/icons";
import "../styles/team-handoff.css";

const projectName = (id: string) => headerOf(id)?.name || id;
const describe = {
  queued: () => tr("Project task queued for the team."),
  created: () => tr("Task created but not queued. Open it in Tasks to see what happened."),
  refused: () => tr("The team declined the request. No task was created."),
  unknown: () => tr("Delivery unconfirmed. Checking reads the original result without sending again."),
};

function HandoffResult(props: { item: Handoff }) {
  const [item, setItem] = createSignal(props.item);
  const [checking, setChecking] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const { source, requestId } = props.item;
  let disposed = false;
  onCleanup(() => { disposed = true; });
  async function check() {
    if (disposed || checking() || item().status !== "unknown") return;
    setChecking(true);
    setFailed(false);
    try { setItem(await checkHandoff(item())); }
    catch { setFailed(true); }
    finally { setChecking(false); }
  }
  return <div class="th-result">
    <strong role="status" data-outcome={item().status}>{describe[item().status]()}</strong>
    <div>{tr("Project")}　<bdi>{projectName(source.project)}</bdi></div>
    <Show when={item().status === "unknown"}>
      <button type="button" class="btn small" disabled={checking()} onClick={check}>
        {checking() ? tr("Checking…") : tr("Check result")}
      </button>
      <Show when={failed()}><p role="alert">{tr("Could not check the original request.")}</p></Show>
    </Show>
    <Show when={item().status === "queued" || item().status === "created"}>
      <button type="button" class="btn small" onClick={() => openTasks(source.project, undefined, requestId)}>
        {tr("Open in Tasks")}<Icon name="arrow-up-right" size={13} />
      </button>
    </Show>
    <details>
      <summary>{tr("Request details")}</summary>
      <p>{tr("Board task")}　<bdi>{source.task}</bdi> / {tr("Attempt %1", source.attempt)}</p>
      <p>{tr("Team")}　<code>{source.team}</code></p>
      <p>{tr("Request ID")}　<code>{requestId}</code></p>
    </details>
  </div>;
}

function HistoryExport() {
  const [busy, setBusy] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const [saved, setSaved] = createSignal<PlannerExport | null>(null);
  let disposed = false;
  onCleanup(() => { disposed = true; });
  async function save() {
    if (busy() || disposed) return;
    setBusy(true);
    setSaved(null);
    setFailed(false);
    try { setSaved(await exportPlannerHistory()); }
    catch { setFailed(true); }
    finally { setBusy(false); }
  }
  return <section class="th-export" aria-busy={busy()}>
    <header>
      <h3>{tr("Planner history")}</h3>
      <button type="button" class="btn small" disabled={busy()} onClick={save}>
        <Icon name="download" size={14} />{busy() ? tr("Exporting…") : tr("Export history…")}
      </button>
    </header>
    <p>{tr("Save planner events and team handoffs to a new JSON Lines file. The export can include private task details from removed extensions.")}</p>
    <Show when={failed()}><p role="alert">{tr("Could not export planner history. Check the destination and try again.")}</p></Show>
    <Show when={saved()}>{summary =>
      <div role="status" class="th-saved">
        <strong>{tr("History saved.")}</strong>
        <span>{tr("Boards")} {summary().boards}</span>
        <span>{tr("Events")} {summary().events}</span>
        <span>{tr("Team handoffs")} {summary().handoffs}</span>
      </div>
    }</Show>
  </section>;
}

// The history lives in Settings and reads only one page on demand. Removing
// the package (or losing its board credentials) must not hide an unknown.
export function TeamHandoffs() {
  const [cursor, setCursor] = createSignal<number>();
  const [page, { refetch }] = createResource(() => ({ before: cursor() }), async ({ before }) => {
    try { return await handoffHistory(before); }
    catch { return undefined; }
  });
  return <section class="th-history">
    <HistoryExport />
    <header>
      <h3>{tr("Team handoffs")}</h3>
      <button type="button" class="btn small" disabled={page.loading}
        onClick={() => cursor() ? setCursor(undefined) : void refetch()}>{cursor() ? tr("Latest") : tr("Refresh")}</button>
    </header>
    <p>{tr("Tasks sent from boards on this computer stay in this history after an extension is removed.")}</p>
    <Show when={!page.loading} fallback={<p role="status">{tr("Loading…")}</p>}>
      <Show when={page()} fallback={<p role="alert">{tr("Could not read team handoffs.")}</p>}>{result => <>
        <For each={result().items} fallback={<p>{tr("No team handoffs yet.")}</p>}>{item =>
          <article>
            <small>{item.source.id} / {tr("Attempt %1", item.source.attempt)}</small>
            <h4 dir="auto">{item.title}</h4>
            <HandoffResult item={item} />
          </article>
        }</For>
        <Show when={result().next}>{next =>
          <button type="button" class="btn small" onClick={() => setCursor(next())}>{tr("Older")}</button>
        }</Show>
      </>}</Show>
    </Show>
  </section>;
}
