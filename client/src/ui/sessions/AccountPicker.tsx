import { For, Show, createMemo } from "solid-js";
import { tr } from "../../i18n";
import { providerPresentation } from "../../extensions/providerPresentation";
import { now } from "../../store/ui";
import { UsageMeters } from "../components/UsageMeter";
import { AgentGlyph, Icon } from "../lib/icons";
import { composing } from "../lib/keys";
import { launchWindows, type AccountRow } from "./newsession-ui";
import "../styles/newsession.css";

export type AccountPickerRow = Pick<AccountRow, "key" | "provider" | "shell" | "usage" | "name" | "summary" | "tone" | "tooltip" | "accessible">
  & { disabled?: boolean; mark?: string };

export function AccountGlyph(props: { provider: string; size: number; shell?: boolean }) {
  const kind = () => {
    const entry = providerPresentation(props.provider);
    return !props.shell && entry?.id === props.provider ? entry?.kind : undefined;
  };
  return <span class="ns-acc-logo" style={{ color: kind() ? `var(--z-agent-${kind()})` : undefined }} aria-hidden="true">
    <Show when={kind()} fallback={<Icon name="terminal" size={props.size} />}>
      {(agent) => <AgentGlyph agent={agent()} size={props.size} />}
    </Show>
  </span>;
}

function AccountLine(props: { row: AccountPickerRow; selected: boolean }) {
  const minute = createMemo(() => Math.floor(now() / 60) * 60);
  const windows = createMemo(() => launchWindows(props.row.usage, minute()));
  return (
    <>
      <AccountGlyph provider={props.row.provider} shell={props.row.shell} size={26} />
      <span class="ns-acc-text">
        <b class="ell">{props.row.name}</b>
        <Show when={windows().length} fallback={
          <span class="ns-usage ell" classList={{ [`tone-${props.row.tone}`]: !!props.row.tone, selected: props.selected }}>{props.row.summary}</span>
        }>
          <span class="ns-meters"><UsageMeters windows={windows()} compact /></span>
        </Show>
      </span>
      <Show when={props.row.mark}>{(mark) => <span class="ns-acc-mark">{mark()}</span>}</Show>
    </>
  );
}

export function AccountPicker(props: {
  id: string;
  labelledBy?: string;
  rows: readonly AccountPickerRow[];
  selected: number;
  enabled: boolean;
  grid?: boolean;
  onChoose(index: number): void;
  onSubmit(): void;
}) {
  let list!: HTMLUListElement;
  const keys = createMemo(() => props.rows.map((row) => row.key), [], {
    equals: (a, b) => a.length === b.length && a.every((key, index) => key === b[index]),
  });
  const positions = createMemo(() => new Map(keys().map((key, index) => [key, index])));
  const choose = (index: number) => {
    const row = props.rows[index];
    if (props.enabled && row && !row.disabled) props.onChoose(index);
  };
  // Arrows choose and focus alone leaves the selection alone. Enter goes to the form.
  const keyDown = (event: KeyboardEvent) => {
    if (!props.enabled) return;
    const choices = props.rows.flatMap((row, index) => row.disabled ? [] : [index]);
    if (!choices.length) return;
    const at = choices.indexOf(props.selected);
    const last = choices.length - 1;
    let next: number;
    const columns = props.grid && getComputedStyle(list).gridTemplateColumns?.split(" ").length === 2 ? 2 : 1;
    if (event.key === "ArrowDown") next = at < 0 ? 0 : Math.min(last, at + columns);
    else if (event.key === "ArrowUp") next = at < 0 ? 0 : Math.max(0, at - columns);
    else if (props.grid && event.key === "ArrowRight") next = Math.min(last, at + 1);
    else if (props.grid && event.key === "ArrowLeft") next = Math.max(0, at - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = last;
    else if (event.key === "PageDown") next = at < 0 ? 0 : Math.min(last, at + 4);
    else if (event.key === "PageUp") next = at < 0 ? 0 : Math.max(0, at - 4);
    else if (event.key === "Enter") { event.preventDefault(); if (!composing(event)) props.onSubmit(); return; }
    else return;
    event.preventDefault();
    choose(choices[next]);
    // LaunchAccounts already reveals a grid selection inside its own scrollport.
    // Scrolling its ancestors here would also move the surrounding launch form.
    if (!props.grid) queueMicrotask(() => list.querySelector(".on")?.scrollIntoView({ block: "nearest" }));
  };

  return (
    <ul class="ns-accounts" id={props.id} ref={list} role="listbox" aria-labelledby={props.labelledBy}
      aria-label={props.labelledBy ? undefined : tr("Account and agent")} tabindex={props.enabled ? 0 : -1}
      aria-disabled={!props.enabled} aria-activedescendant={props.selected >= 0 ? `${props.id}-${props.selected}` : undefined} onKeyDown={keyDown}>
      <For each={keys()}>{(key) => {
        const index = () => positions().get(key) ?? -1;
        // Keep the last value while a removed row is disposed.
        const row = createMemo<AccountPickerRow>((last) => props.rows[index()] ?? last, props.rows[index()]);
        const selected = () => index() >= 0 && index() === props.selected;
        return (
          <li id={`${props.id}-${index()}`} role="option" aria-selected={selected()} classList={{ on: selected() }}
            title={row().tooltip || undefined} aria-label={row().mark ? `${row().accessible}\n${row().mark}` : row().accessible}
            aria-disabled={row().disabled || undefined} onClick={() => choose(index())}>
            <AccountLine row={row()} selected={selected()} />
            <Show when={props.grid && selected()}><Icon name="check" size={14} class="ns-picked" /></Show>
          </li>
        );
      }}</For>
    </ul>
  );
}
