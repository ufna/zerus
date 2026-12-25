import { Index, Show, createMemo, createSignal, onCleanup } from "solid-js";
import { tr } from "../../i18n";
import { useDashboardFeed } from "../../store/dashboard";
import { plainComputers } from "../../store/catalog";
import { useNow } from "../../store/latest";
import { machineCards, requestMachine } from "../../store/machines";
import { fleetCards, type MachineCardModel, type OverviewStats } from "../../store/overview";
import { setPage } from "../../store/ui";
import { MachineTile } from "../components/MachineTile";
import { Icon } from "../lib/icons";
import { steadyTitle } from "../lib/steady-title";
import { MachineBadge } from "../sessions/SessionCard";
import { Pager } from "../usage/Pager";
import { viewSlot } from "../view-memory";
import { machineKey } from "./machines-ui";
import { level, loadTip, machineFigures, sampleNote, sampleTime, sampleTip, sessionsLabel, type Figure } from "./overview-ui";
import { OverviewDialog } from "./OverviewDialog";
import type { OverviewContext } from "./overview-blocks";

function MachineMeter(p: { figure: Figure & { label: string }; stamp: string; stale: boolean }) {
  const title = steadyTitle(() => [p.figure.detail, p.figure.tip,
    p.figure.percent === undefined ? "" : loadTip(p.figure.percent, !p.stale), p.stamp].filter(Boolean).join("\n"));
  return <span class="ov-metric" data-level={level(p.figure.percent, !p.stale)}
    title={title.title()} onPointerEnter={title.enter} onPointerLeave={title.leave}>
    {p.figure.label}<b class="tabular ell">{p.figure.value}</b>
    <Show when={p.figure.percent != null}>
      <span class="ov-track"><i style={{ transform: `scaleX(${Math.max(0, Math.min(1, p.figure.percent! / 100))})` }} /></span>
    </Show>
  </span>;
}

function MachineCard(p: { m: MachineCardModel; stats: OverviewStats; now: number; open(): void }) {
  const counts = () => p.stats.per[p.m.computer] ?? { sessions: 0, attention: 0 };
  const figures = createMemo(() => machineFigures(p.m.meta));
  const connection = () => p.m.connection;
  const note = () => sampleNote(p.m.meta, connection(), p.now);
  const stamp = () => sampleTime(p.m.meta);
  const stale = () => connection().fresh && !!note();
  const tip = steadyTitle(() => [p.m.name, connection().text, sessionsLabel(counts().sessions, counts().attention),
    stamp(), note() ? sampleTip(connection()) : ""].filter(Boolean).join("\n"));
  return <button class="ov-mcard" classList={{ "ov-stale": stale() }}
    title={tip.title()} onPointerEnter={tip.enter} onPointerLeave={tip.leave} onClick={p.open}>
    <span class="ov-mtop">
      <MachineTile os={p.m.platform} state={connection().tile} size={26} />
      <MachineBadge alias={p.m.name} computer={p.m.computer} />
      <Show when={stale()} fallback={<span class="ov-local ell">{p.m.local ? tr("This machine") : ""}</span>}>
        <span class="ov-late"><Icon name="clock" size={14} /><span class="ell">{p.m.meta?.metrics.sampled_at ? tr("Stale") : tr("No sample yet")}</span></span>
      </Show>
      <span class="grow" />
      <span class="ell" classList={{ "ov-warn": !connection().fresh }}>{connection().fresh ? sessionsLabel(counts().sessions, 0) : connection().text}</span>
      <Icon name="chevron-right" size={13} />
    </span>
    <Show when={connection().fresh} fallback={
      <span class="ov-offline"><span class="ell">{note()}</span><span class="ell">{sessionsLabel(counts().sessions, 0)}</span></span>
    }>
      <span class="ov-meters">
        <Index each={figures()}>{f =>
          <MachineMeter figure={f()} stamp={stamp()} stale={stale()} />
        }</Index>
      </span>
    </Show>
  </button>;
}

function MachineDetails(p: { m: MachineCardModel; stats: OverviewStats; now: number; openSessions(machine: string): void; close(): void }) {
  return <OverviewDialog title={p.m.name} close={p.close}>
    <div class="dlg-body">
      <div class="ov-mtop"><MachineTile os={p.m.platform} state={p.m.connection.tile} size={26} />
        <MachineBadge alias={p.m.name} computer={p.m.computer} />{p.m.connection.text}
        <span class="grow" /><span class="ell" classList={{ "ov-warn": !!sampleNote(p.m.meta, p.m.connection, p.now) }}>{sampleTime(p.m.meta)}</span>
      </div>
      <Show when={p.m.connection.fresh}><Index each={machineFigures(p.m.meta)}>{f =>
        <div class="ov-fact"><b>{f().label}</b><span>{f().value}</span><span class="muted">{f().detail || f().tip}</span></div>
      }</Index></Show>
    </div>
    <div class="dlg-foot">
      <button class="btn" onClick={() => { requestMachine(machineKey(p.m.computer)); setPage("machines"); }}>{tr("Machine settings")}</button>
      <button class="btn primary" title={p.m.connection.fresh ? tr("View sessions on %1", p.m.name) : tr("View last known sessions on %1", p.m.name)}
        onClick={() => p.openSessions(p.m.filter)}>{sessionsLabel(p.stats.per[p.m.computer]?.sessions ?? 0, p.stats.per[p.m.computer]?.attention ?? 0)}</button>
    </div>
  </OverviewDialog>;
}

const useMachinesView = viewSlot(() => ({ collapsed: false, offset: 0 }));

export function overviewMachineCards(context: OverviewContext) {
  useDashboardFeed();
  const machineNow = useNow(2000);
  const cards = createMemo(() => fleetCards(plainComputers(), machineCards));
  const online = () => cards().filter(m => m.connection.fresh).length;
  const saved = useMachinesView();
  const [collapsed, collapse] = createSignal(saved.collapsed);
  const [offset, setOffset] = createSignal(saved.offset);
  onCleanup(() => { saved.collapsed = collapsed(); saved.offset = start(); });
  const [detail, inspect] = createSignal<string>();
  const machine = () => cards().find(m => m.computer === detail());
  const size = 3;
  const start = () => Math.min(offset(), Math.max(0, Math.ceil(cards().length / size) - 1) * size);
  const visible = createMemo(() => cards().slice(start(), start() + size));
  return {
    toolbar: (
      <div class="ov-machines">
        <Show when={cards().length}>
          <button aria-controls="ov-shelf" aria-expanded={!collapsed()} onClick={() => collapse(!collapsed())}>
            {tr("Machines")} <Icon name={collapsed() ? "chevron-right" : "chevron-down"} size={14} />
          </button>
        </Show>
        <button class="su-link" classList={{ "ov-warn": online() < cards().length }} onClick={() => setPage("machines")}
          title={tr("Machines online")}>{tr("%1 / %2 online", online(), cards().length)} <Icon name="chevron-right" size={14} /></button>
        <Show when={cards().length > size && !collapsed()}>
          <Pager count={cards().length} at={start()} size={size} move={setOffset} />
        </Show>
      </div>
    ),
    body: <>
      <div class="ov-shelf" id="ov-shelf" inert={collapsed() || !visible().length}>
        <div><div class="ov-mgrid" data-count={Math.min(cards().length, size)}>
          <Index each={visible()}>{m =>
            <Show when={"machine:" + m().computer} keyed>
              <MachineCard m={m()} now={machineNow()} stats={context.stats()} open={() => inspect(m().computer)} />
            </Show>
          }</Index>
        </div></div>
      </div>
      <Show when={machine()}>{m => <MachineDetails m={m()} stats={context.stats()} now={machineNow()}
        openSessions={context.openMachineSessions} close={() => inspect(undefined)} />}</Show>
    </>,
  };
}
