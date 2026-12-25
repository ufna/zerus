// Adapted from WhiteWh's TeamCatalogEditor: header, tabs, item rail and nested
// schema fields. Only the phase-one team-plan catalog fields are offered.
import { For, Index, Show, batch, createUniqueId, createMemo, createSignal, onMount, type JSX } from "solid-js";
import { tr, trc, trNoop } from "../../i18n";
import { catalogEditor, type CatalogEditorStore, type CatalogRemoval, type CatalogList, type FieldSpec, type Item } from "../../store/catalogEditor";
import { Icon } from "../lib/icons";
import { providerName } from "../../extensions/providerPresentation";
import { MEMBER_AGENTS } from "./member-edit";
import { TeamSelect } from "./TeamSelect";
import { TeamConfirmation } from "./TeamConfirmDialog";
import { TextInput, TextArea } from "../lib/TextField";
import "../styles/team-catalog.css";
const TABS = [{ id: "roles", label: trNoop("Roles") }, { id: "pipelines", label: trNoop("Pipelines") }, { id: "templates", label: trNoop("Templates") }] as const;
// Labels from the core's closed phase-one schema. Never translate catalog data.
const LABELS: Record<string, string> = Object.fromEntries([
  trNoop("ID"), trNoop("Name"), trNoop("Prompt"), trNoop("Agent"), trNoop("Account"), trNoop("Account choice"), trNoop("Account ID"), trNoop("Model"), trNoop("Effort"), trNoop("Pipeline"), trNoop("Context"), trNoop("Implementer"), trNoop("Stages"), trNoop("Kind"), trNoop("Role"), trNoop("Maximum rounds"), trNoop("Final acceptance"), trNoop("Description"), trNoop("Lead"), trNoop("Lead rules"), trNoop("Roster"), trNoop("Count"), trNoop("Optional"), trNoop("Default pipeline"), trNoop("Settings"), trNoop("Delegations"), trNoop("Accept results"), trNoop("Answer members"), trNoop("Confirm folder and Zerus hook trust"), trNoop("Resume exited members"), trNoop("Merge accepted work"), trNoop("Limits"), trNoop("Maximum members"), trNoop("Maximum phase tasks"), trNoop("Maximum open tasks"), trNoop("Maximum open questions"), trNoop("Timers"), trNoop("Report timeout (seconds)"), trNoop("Start timeout (seconds)"), trNoop("Inbox interval (seconds)"), trNoop("Lead reminder (minutes)"), trNoop("Person reminder (minutes)"), trNoop("Lead stall (minutes)"), trNoop("Answer escalation (minutes)"), trNoop("Resumes per hour"), trNoop("Queue"), trNoop("Routing"), trNoop("Plan approval"), trNoop("Phase acceptance"), trNoop("Integration"), trNoop("Allow landing"),
].map((label) => [label, label]));
const CHOICES: Record<string, string> = {
  ...Object.fromEntries(MEMBER_AGENTS.map(id => [id, providerName(id)])),
  freest: trNoop("Freest account"), named: trNoop("Named account"), keep: trNoop("Keep context"), fresh: trNoop("Fresh context"), review: trNoop("Review"), test: trNoop("Test"), land: trNoop("Land (legacy)"), land_v1: trNoop("Qualified landing"), lead: trNoop("Lead"), person: trNoop("Person"), pipeline: trNoop("Pipeline"), direct: trNoop("Direct"), auto: trNoop("Automatic"), branch: trNoop("Branch"), none: trNoop("None") };
const NOTICES: Record<string, string> = { "The catalog changed. Revert to read it again before saving.": trNoop("The catalog changed. Revert to read it again before saving."), "Catalog saved.": trNoop("Catalog saved."), "The save result is not known.": trNoop("The save result is not known."), "The catalog exceeds the editor size limit.": trNoop("The catalog exceeds the editor size limit.") };
const label = (spec: FieldSpec) => LABELS[spec.label] ? tr(LABELS[spec.label]) : spec.name;
const blank = (specs: FieldSpec[]): Item => Object.fromEntries(specs.map((spec) => [spec.name, spec.name === "account" && spec.type === "group" ? { mode: "freest" } : spec.type === "group" ? blank(spec.fields ?? []) : spec.default ?? ""]));
const str = (value: unknown) => typeof value === "string" ? value : "";

function referenceOption(row: Item) {
  const name = str(row.name), id = str(row.id);
  return { value: id, label: !name ? id : name.toLowerCase() === id ? name : `${name} (${id})` };
}

function choiceLabel(field: string, key: string) {
  if (field === "kind" && key === "review") return trc("team stage", "Review");
  if (field === "kind" && key === "test") return trc("team stage", "Test");
  if (field === "plan_approval" && key === "review") return tr("Only with my consent");
  return CHOICES[key] ? tr(CHOICES[key]) : key;
}

const confirmCopy = {
  restore: [trNoop("Restore default"), trNoop("Restore the built-in version in this draft?"), trNoop("Restore")],
  delete: [trNoop("Clean up catalog"), trNoop("Linked items are included automatically. Changes apply to new teams after you save the catalog."), trNoop("Remove from draft")],
  revert: [trNoop("Revert catalog"), trNoop("Discard unsaved changes in all three sections and reload the saved catalog?"), trNoop("Revert")],
  discard: [trNoop("Discard draft"), trNoop("The save may have succeeded. Discard this draft and read the saved catalog?"), trNoop("Discard draft")],
  import: [trNoop("Import catalog"), trNoop("Replace this draft with the import result? Review it before saving."), trNoop("Import")],
};

export function TeamCatalogEditor(props: { editor?: CatalogEditorStore; onBack?: () => void }): JSX.Element {
  const editor = props.editor ?? catalogEditor;
  const dirty = createMemo(editor.dirty);
  const [tab, setTab] = createSignal<CatalogList>("roles");
  const [selection, setSelection] = createSignal("");
  const [filter, setFilter] = createSignal("");
  // Native reads and local edits replace the objects. Keep the row, the
  // editing surface and its undo history tied to the catalog identity.
  const items = createMemo(() => new Map(editor.items(tab()).map((item) => [str(item.id), item])));
  const matches = (item: Item, query: string) => `${item.name} ${item.id}`.toLowerCase().includes(query.trim().toLowerCase());
  const filtered = createMemo(() => [...items()].filter(([id, row]) => id === selection() || matches(row, filter())).map(([id]) => id));
  const chosen = createMemo(() => items().has(selection()) ? selection() : filtered()[0]);
  const specs = createMemo(() => (editor.snapshot()?.schema_fields[tab()] ?? []).filter((spec) => spec.name !== "id"));
  const own = () => editor.working()[tab()]?.some((row) => row.id === chosen());
  const builtIn = () => editor.snapshot()?.builtin[tab()]?.some((row) => row.id === chosen());
  let form!: HTMLFieldSetElement, list!: HTMLDivElement;
  onMount(() => { void editor.load(); });
  const switchTab = (next: CatalogList) => {
    if (tab() === next) return;
    batch(() => { setTab(next); setSelection(""); setFilter(""); });
    if (list) list.scrollTop = list.scrollLeft = 0;
  };
  const tabKey = (event: KeyboardEvent & { currentTarget: HTMLElement }) => {
    const index = TABS.findIndex(entry => entry.id === tab());
    const next = event.key === "ArrowRight" ? (index + 1) % TABS.length
      : event.key === "ArrowLeft" ? (index + TABS.length - 1) % TABS.length
      : event.key === "Home" ? 0 : event.key === "End" ? TABS.length - 1 : -1;
    if (next < 0 || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    switchTab(TABS[next].id);
    event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next].focus({ preventScroll: true });
  };
  const search = (query: string) => {
    const current = items().get(chosen());
    batch(() => {
      if (!current || !matches(current, query)) setSelection("");
      setFilter(query);
    });
    list.scrollTop = list.scrollLeft = 0;
  };
  const add = () => {
    let i = 1;
    while (items().has(`new-${i}`)) i++;
    const id = `new-${i}`;
    batch(() => {
      editor.setItem(tab(), id, { ...blank(specs()), id, name: tr("New item") });
      if (items().has(id)) { setFilter(""); setSelection(id); }
    });
    if (chosen() === id) {
      list.scrollTop = list.scrollHeight; list.scrollLeft = list.scrollWidth;
      form.querySelector<HTMLInputElement>('[data-field="name"] input')?.select();
    }
  };
  return <section class="cat-editor" aria-label={tr("Team catalog")}>
    <header class="cat-head">
      <Show when={props.onBack}><button class="btn ghost small" onClick={props.onBack}><Icon name="chevron-left" size={14} />{tr("Back")}</button></Show>
      <h1>{tr("Team catalog")}</h1>
      <div class="cat-actions">
        <button class="btn ghost small" disabled={editor.locked() || !TABS.some(tab => editor.working()[tab.id]?.length)} onClick={() => editor.cleanUp()}><Icon name="trash" size={14} />{tr("Clean up…")}</button>
        <button class="btn ghost small" disabled={editor.locked() || !editor.snapshot()} onClick={() => void editor.importFile()}>{tr("Import…")}</button>
        <button class="btn ghost small" disabled={editor.busy() || !editor.snapshot()} onClick={() => void editor.exportFile()}>{tr("Export…")}</button>
        <button class="btn small" disabled={editor.locked()} onClick={() => void editor.revert()}>{tr("Revert")}</button>
        <button class="btn primary small" disabled={editor.locked() || !dirty()} onClick={() => void editor.save()}>{tr("Save catalog")}</button>
      </div>
    </header>
    <Show when={editor.pending() && !editor.busy()}><div class="cat-confirm" role="alert">
      <p>{tr("The save result is not known. Check its receipt before making another change.")}</p>
      <button class="btn small" onClick={() => void editor.check()}>{tr("Check result")}</button>
      <button class="btn ghost small" onClick={editor.discardUncertain}>{tr("Discard draft and read saved catalog")}</button>
    </div></Show>
    <Show when={editor.confirmation()}>{(intent) => <TeamConfirmation name="catalog-change"
      title={tr(confirmCopy[intent().kind][0])} text={[intent().removal ? "" : intent().id, tr(confirmCopy[intent().kind][1])].filter(Boolean).join(" — ")}
      action={tr(confirmCopy[intent().kind][2])} disabled={intent().removal?.affected().size === 0} onCancel={editor.cancel} onConfirm={editor.confirm}>
      <Show when={intent().removal}>{plan => <CatalogRemovalList plan={plan()} />}</Show>
    </TeamConfirmation>}</Show>
    <div class="cat-tabs">
      <nav role="tablist" aria-label={tr("Catalog sections")} onKeyDown={tabKey}>
        <For each={TABS}>{(entry) => <button class="cat-tab" role="tab" tabindex={tab() === entry.id ? 0 : -1}
          aria-selected={tab() === entry.id} onClick={() => switchTab(entry.id)}>{tr(entry.label)}</button>}</For>
      </nav>
      <span class="cat-state" classList={{ "cat-unsaved": dirty() }} aria-live="polite">
        {dirty() ? tr("Unsaved changes") : editor.notice() === "Catalog saved." ? tr("Catalog saved.") : tr("Changes apply to new teams.")}
      </span>
    </div>
    <Show when={editor.snapshot()} fallback={<div class="cat-empty">
      {editor.busy() ? tr("Reading the catalog…") : tr("The catalog is not read yet.")}
      <button class="btn small" disabled={editor.busy()} onClick={() => void editor.load()}>{tr("Retry")}</button>
    </div>}>
      <div class="cat-body">
        <aside class="cat-list">
          <div class="cat-tools">
            <div class="cat-search"><Icon name="search" size={14} />
              <TextInput class="field" aria-label={tr("Search catalog")} placeholder={tr("Search catalog")} value={filter()} onInput={(e) => search(e.currentTarget.value)} />
            </div>
            <button class="btn small cat-add" title={tr("Add")} aria-label={tr("Add")} disabled={editor.locked()} onClick={add}><Icon name="plus" size={16} /></button>
          </div>
          <div class="cat-results" ref={list}>
            <For each={filtered()} fallback={<p class="cat-empty">{filter() ? tr("No matches") : tr("Nothing here yet.")}</p>}>{(id) => {
              const name = () => str(items().get(id)?.name) || id;
              return <button class="cat-row" aria-pressed={chosen() === id} title={name()} onClick={() => setSelection(id)}>
                <span>{name()}</span><small>{id}</small>
              </button>;
            }}</For>
          </div>
        </aside>
        <fieldset ref={form} class="cat-form" disabled={editor.locked()}>
          <Show when={chosen() && `${tab()}/${chosen()}`} keyed>{(_identity) => {
            const id = chosen(), kind = tab();
            const item = () => items().get(id)!;
            onMount(() => { form.scrollTop = 0; });
            return <div class="cat-item" data-kind={kind}>
              <div class="cat-item-head">
                <div class="cat-identity"><b title={str(item().name)}>{str(item().name) || id}</b><code title={id}>{id}</code></div>
                <Show when={kind === "templates"}><button class="btn ghost small" disabled={dirty()} onClick={() => void editor.exportTemplate(id)}>{tr("Export template…")}</button></Show>
                <button class="btn ghost small" disabled={!own()} onClick={() => editor.remove(kind, id)}>
                  <Icon name={builtIn() ? "rotate-ccw" : "trash"} size={14} />{builtIn() ? tr("Restore default") : tr("Delete")}
                </button>
              </div>
              <For each={specs()}>{(spec) => <Field editor={editor} spec={spec} value={item()[spec.name]} onChange={(value) => {
                if (kind !== tab() || chosen() !== id) return;
                batch(() => {
                  setSelection(id);
                  editor.setItem(kind, id, { ...item(), [spec.name]: value });
                });
              }} />}</For>
            </div>;
          }}</Show>
        </fieldset>
      </div>
    </Show>
    <Show when={editor.notice() && editor.notice() !== "Catalog saved."}>
      <p class="cat-notice" role="status">{NOTICES[editor.notice()] ? tr(NOTICES[editor.notice()]) : editor.notice()}</p>
    </Show>
  </section>;
}

function Field(props: { editor: CatalogEditorStore; spec: FieldSpec; value: unknown; onChange(value: unknown): void; disabled?: boolean }): JSX.Element {
  const { spec, editor } = props, id = `catalog-${createUniqueId()}`;
  const value = () => props.value ?? spec.default;
  const object = () => (props.value && typeof props.value === "object" ? props.value : {}) as Item;
  const fields = spec.fields ?? [];
  if (spec.type === "group") {
    const account = spec.name === "account";
    const content = <For each={fields}>{(field) => <Field editor={editor} spec={field} value={object()[field.name]}
      disabled={account && field.name === "account" && object().mode !== "named"}
      onChange={(next) => {
        const changed = { ...object(), [field.name]: next };
        if (account && changed.mode === "freest") delete changed.account;
        props.onChange(changed);
      }} />}</For>;
    if (account) return content;
    return <section class="cat-group" aria-labelledby={id}><h3 id={id}>{label(spec)}</h3>{content}</section>;
  }
  if (spec.type === "list") {
    const rows = () => (Array.isArray(value()) ? value() : []) as Item[];
    const move = (at: number, to: number) => {
      const next = [...rows()];
      [next[at], next[to]] = [next[to], next[at]];
      props.onChange(next);
    };
    return <section class="cat-rows" aria-labelledby={id}>
      <div class="cat-item-head"><h3 id={id}>{label(spec)}</h3>
        <button class="btn small" onClick={() => props.onChange([...rows(), blank(fields)])}><Icon name="plus" size={14} />{tr("Add")}</button>
      </div>
      <Index each={rows()}>{(row, at) => <div class="cat-rowedit" role="group" aria-label={`${label(spec)} ${at + 1}`}>
        <span class="cat-index">{at + 1}</span>
        <div class="cat-parts"><For each={fields}>{(field) => <Field editor={editor} spec={field} value={row()[field.name]}
          onChange={(next) => props.onChange(rows().map((r, i) => i === at ? { ...r, [field.name]: next } : r))} />}</For></div>
        <div class="cat-actions">
          <button class="icon-btn cat-up" aria-label={tr("Move up")} title={tr("Move up")} disabled={at === 0} onClick={() => move(at, at - 1)}><Icon name="chevron-down" size={15} /></button>
          <button class="icon-btn" aria-label={tr("Move down")} title={tr("Move down")} disabled={at === rows().length - 1} onClick={() => move(at, at + 1)}><Icon name="chevron-down" size={15} /></button>
          <button class="icon-btn" aria-label={tr("Remove")} title={tr("Remove")} onClick={() => props.onChange(rows().filter((_, i) => i !== at))}><Icon name="trash" size={15} /></button>
        </div>
      </div>}</Index>
    </section>;
  }
  const reference = ["role", "implementer"].includes(spec.name) ? "roles" : ["pipeline", "default_pipeline"].includes(spec.name) ? "pipelines" : undefined;
  if (spec.type === "choice" || reference) {
    const options = createMemo(() => {
      const choices = reference ? [
        { value: "", label: spec.name === "pipeline" ? tr("Template default") : reference === "roles" ? tr("Choose a role") : tr("Choose a pipeline") },
        ...editor.items(reference).map(referenceOption),
      ] : (spec.options ?? []).map((key) => ({ value: key, label: choiceLabel(spec.name, key) }));
      const current = str(value());
      // An imported ID may be unresolved while its target is being edited.
      if (current && !choices.some((o) => o.value === current)) choices.push({ value: current, label: current });
      return choices;
    });
    return <TeamSelect fieldClass={`cat-choice-${spec.name}`} label={label(spec)} options={options()} value={str(value())} disabled={editor.locked()} onChange={props.onChange} />;
  }
  if (spec.type === "bool") return <label class="check">
    <input type="checkbox" checked={value() === true} onChange={(e) => props.onChange(e.currentTarget.checked)} />{label(spec)}
  </label>;
  const area = spec.type === "multiline" || spec.name === "description";
  return <div class="cat-field" data-field={spec.name} classList={{ wide: area || spec.name === "name" }}>
    <label for={id}>{label(spec)}</label>
    {area ? <TextArea class="field" id={id} valueRevision={editor.refusal()} maxLength={20000} rows={spec.name === "description" ? 2 : 4} value={str(value())} onInput={(e) => props.onChange(e.currentTarget.value)} />
      : spec.type === "number" ? <TextInput class="field" id={id} valueRevision={editor.refusal()} type="number" min="0" max="4294967295"
        value={Number(value() ?? 0)} onInput={e => { if (e.currentTarget.value) props.onChange(Number(e.currentTarget.value)); }}
        onChange={e => { if (!e.currentTarget.value) props.onChange(0); }} />
      : <TextInput class="field" id={id} valueRevision={editor.refusal()} maxLength={20000} disabled={props.disabled} value={str(value())}
        placeholder={props.disabled ? tr("Automatic") : ["model", "effort"].includes(spec.name) ? tr("Agent default") : ""}
        onInput={(e) => props.onChange(e.currentTarget.value)} />}
  </div>;
}

function CatalogRemovalList(props: { plan: CatalogRemoval }) {
  const plan = props.plan;
  const affected = createMemo(plan.affected);
  return <div class="team-cleanup">
    <div class="cleanup-tools"><b aria-live="polite">{tr("Selected (%1)", affected().size)}</b>
      <button class="btn ghost small" onClick={() => plan.select(new Set(plan.entries.map(item => item.key)))}>{tr("Select all")}</button>
      <button class="btn ghost small" onClick={() => plan.select(new Set())}>{tr("Clear selection")}</button>
    </div>
    <For each={TABS}>{tab => {
      const entries = plan.entries.filter(item => item.kind === tab.id);
      return <Show when={entries.length}><h3>{tr(tab.label)}</h3>
        <For each={entries}>{item => <label class="check cleanup-choice">
          <input type="checkbox" checked={affected().has(item.key)} disabled={!!affected().get(item.key)}
            onChange={event => {
              const next = new Set(plan.selected());
              if (event.currentTarget.checked) next.add(item.key); else next.delete(item.key);
              plan.select(next);
            }} />
          <span><b>{item.name}</b> <span class="dim">{item.id}</span>
            <Show when={affected().get(item.key)}>{id => <small>{tr("Uses %1", id())}</small>}</Show>
            <Show when={item.restore}><small>{tr("Restore default")}</small></Show>
          </span>
        </label>}</For>
      </Show>;
    }}</For>
  </div>;
}
