import { viewSlot } from "../view-memory";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { tr } from "../../i18n";
import { inTauri } from "../../bridge";
import { extensionEnabled, extensionsReady } from "../../extensions/registry";
import { machineName } from "./AnalyticsCards";
import { dailyReports } from "./dailyReports";
import { tokenUsage } from "./tokens";
import type { UsageProfile } from "../../store/ui";
import { LazyBoundary } from "../lazy-boundary";
import { CenteredPage } from "../components/CenteredPage";
import { MachineLabel } from "../components/MachineLabel";
import { AnchoredPanel } from "../components/RangePanel";
import { AnalyticsSection } from "../screens/settings/Analytics";
import { Icon } from "../lib/icons";
import "./usage.css";

const dailyTabs = Object.values(dailyReports);
type ReportTab = typeof tokenUsage.tab | (typeof dailyTabs)[number];
type Tab = ReportTab["id"];
const useAnalyticsView = viewSlot<{ tab: Tab; scope: string }>(() => ({ tab: tokenUsage.tab.id, scope: "" }));

export default function AnalyticsScreen(props: { profile?: UsageProfile }) {
  // Wait for this device's choices before mounting either reader.
  return <Show when={extensionsReady()}><AnalyticsTabs profile={props.profile} /></Show>;
}

function AnalyticsTabs(props: { profile?: UsageProfile }) {
  const saved = useAnalyticsView();
  // A stale Accounts link stays a one-off visit. If Tokens was disabled in
  // flight, neither the profile host nor a saved fleet selection applies.
  const direct = !!props.profile;
  const initial = tokenUsage.enabled() ? props.profile : undefined;
  const available = createMemo<readonly ReportTab[]>(() => {
    const daily = dailyTabs.filter(t => extensionEnabled(t.extension));
    return tokenUsage.enabled() ? [tokenUsage.tab, ...daily] : daily;
  });
  const hasReports = createMemo(() => available().length > 0);
  const [requested, setTab] = createSignal<Tab>(direct ? available()[0]?.id ?? "activity" : saved.tab);
  // A temporary fallback keeps the saved selection. Prefer another projection
  // of the daily summary before starting the separate token worker.
  const tab = createMemo(() => available().find(t => t.id === requested())
    ?? available().find(t => t.id !== tokenUsage.tab.id) ?? available()[0]);
  const daily = () => {
    const current = tab();
    return current?.id === tokenUsage.tab.id ? undefined : current;
  };
  // Only Tokens supplies an implicit profile host. A fallback reader must
  // use the local computer unless the person explicitly picked a scope.
  const [chosenScope, setScope] = createSignal(direct ? undefined : saved.scope);
  const scope = createMemo(() => chosenScope() ?? (tokenUsage.enabled() ? initial?.host ?? "" : ""));
  // Check a restored SSH selection against the current configuration before loading it.
  const [ready, setReady] = createSignal(direct || !scope() || !inTauri());
  let sourceSeq = 0;
  const remember = () => {
    if (!direct && ready()) { saved.tab = requested(); saved.scope = scope(); }
  };
  onCleanup(() => {
    ++sourceSeq;
    remember();
  });
  const [profile, setProfile] = createSignal(initial);
  type Sources = { peers: string[]; peer_limit: boolean };
  const [sources, setSources] = createSignal<Sources>({
    peers: [],
    peer_limit: false,
  });
  const [anchor, setAnchor] = createSignal<HTMLButtonElement>();
  let page!: HTMLElement;
  const choices = () => ["", "*", ...sources().peers];
  const label = (s: string) =>
    s === "*" ? (
      sources().peer_limit ? (
        tr("First 256 configured computers")
      ) : (
        tr("All configured computers")
      )
    ) : (
      <MachineLabel alias={machineName(s)} />
    );
  const close = () => setAnchor(undefined);
  const sync = () => {
    if (!hasReports() || !inTauri()) return;
    const seq = ++sourceSeq;
    void invoke<Sources>("analytics_view").catch(() => undefined).then(next => {
      if (seq !== sourceSeq) return;
      if (next) setSources(next);
      if (!ready() && !choices().includes(scope())) setScope("");
      setReady(true);
    });
  };
  createEffect(on(hasReports, visible => {
    if (visible) sync();
    else {
      ++sourceSeq;
      close();
      remember();
      // Do not reopen an old SSH route after all readers have been off.
      setSources({ peers: [], peer_limit: false });
      if (chosenScope() && inTauri()) setReady(false);
    }
  }));
  const settings = (id: "extensions" | "files") =>
    void import("../screens/settings/sections").then(m => m.openSettings(id));
  return (
    <CenteredPage
      page="analytics"
      scroller={(el) => {
        page = el;
      }}
    >
      <div class="tu-line tu-nav">
        <h2>{tr("Analytics")}</h2>
        <Show when={hasReports()}>
          <div class="tu-segment">
            <For each={available()}>
              {(t) => (
                <button aria-pressed={tab()?.id === t.id} onClick={() => setTab(t.id)}>
                  {t.label()}
                </button>
              )}
            </For>
          </div>
          <button
            class="btn tu-scope"
            aria-haspopup="dialog"
            aria-expanded={!!anchor()}
            aria-label={tr("Selected computers")}
            onClick={(e) => {
              sync();
              setAnchor(e.currentTarget);
            }}
          >
            {label(scope())}
            <Icon name="chevron-down" size={13} />
          </button>
        </Show>
      </div>
      <Show when={anchor()}>
        {(a) => (
          <AnchoredPanel anchor={a()} title={tr("Selected computers")} close={close}>
            <div class="tu-sources">
              <For each={choices()}>
                {(s) => (
                  <button
                    class="btn"
                    aria-pressed={scope() === s}
                    onClick={() => {
                      if (s !== scope() || !tokenUsage.enabled()) setProfile(undefined);
                      setScope(s);
                      close();
                    }}
                  >
                    {label(s)}
                    <Show when={scope() === s}>
                      <Icon name="check" size={14} />
                    </Show>
                  </button>
                )}
              </For>
            </div>
          </AnchoredPanel>
        )}
      </Show>
      <Show when={!hasReports()}>
        <div class="an-card an-blank an-disabled">
          <span>{tr("All analytics reports are off. Choose reports in Extensions or manage collection and history in Storage.")}</span>
          <div class="tu-inline">
            <button type="button" class="btn primary" onClick={() => settings("extensions")}>{tr("Extensions")}</button>
            <button type="button" class="btn" onClick={() => settings("files")}>{tr("Storage")}</button>
          </div>
        </div>
      </Show>
      <Show when={ready()}>
        <Show when={daily()}>
          {report => <AnalyticsSection tab={report().id} selection={scope()} profileVisit={direct} />}
        </Show>
        <Show when={tab()?.id === tokenUsage.tab.id}>
          <LazyBoundary>
            <Show keyed when={scope() || "@local"}>
              {(_scope) => (
                <tokenUsage.tab.component
                  profile={profile()}
                  scope={scope()}
                  profileVisit={direct}
                  hosts={scope() === "*" ? ["", ...sources().peers] : [scope()]}
                  page={() => page}
                />
              )}
            </Show>
          </LazyBoundary>
        </Show>
      </Show>
    </CenteredPage>
  );
}
