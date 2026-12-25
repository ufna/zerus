import { viewSlot } from "../view-memory";
import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { tr } from "../../i18n";
import { inTauri } from "../../bridge";
import { extensionsReady } from "../../extensions/registry";
import { machineName } from "./AnalyticsCards";
import { tokenUsage } from "./tokens";
import type { UsageProfile } from "../../store/ui";
import { LazyBoundary } from "../lazy-boundary";
import { CenteredPage } from "../components/CenteredPage";
import { MachineLabel } from "../components/MachineLabel";
import { AnchoredPanel } from "../components/RangePanel";
import { AnalyticsSection } from "../screens/settings/Analytics";
import { Icon } from "../lib/icons";
import "./usage.css";

const dailyTabs = [
  { id: "activity", label: () => tr("Activity") },
  { id: "reliability", label: () => tr("Reliability") },
  { id: "voice", label: () => tr("Voice") },
] as const;
const tabs = [tokenUsage.tab, ...dailyTabs] as const;
type Tab = (typeof tabs)[number]["id"];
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
  const [requested, setTab] = createSignal<Tab>(direct ? (initial ? tokenUsage.tab.id : dailyTabs[0].id) : saved.tab);
  // A temporary fallback must not overwrite the person's last selected tab.
  const tab = () => requested() === tokenUsage.tab.id && !tokenUsage.enabled() ? dailyTabs[0].id : requested();
  // Only Tokens supplies an implicit profile host. A fallback reader must
  // use the local computer unless the person explicitly picked a scope.
  const [chosenScope, setScope] = createSignal(direct ? undefined : saved.scope);
  const scope = () => chosenScope() ?? (tokenUsage.enabled() ? initial?.host ?? "" : "");
  // Check a restored SSH selection against the current configuration before loading it.
  const [ready, setReady] = createSignal(direct || !scope() || !inTauri());
  onCleanup(() => {
    if (!direct && ready()) { saved.tab = requested(); saved.scope = scope(); }
  });
  const [profile, setProfile] = createSignal(initial);
  const [sources, setSources] = createSignal<{ peers: string[]; peer_limit: boolean }>({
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
    if (!inTauri()) return;
    void invoke<{ peers: string[]; peer_limit: boolean }>("analytics_view").then(setSources, () => {}).then(() => {
      if (!ready() && !choices().includes(scope())) setScope("");
      setReady(true);
    });
  };
  onMount(sync);
  return (
    <CenteredPage
      page="analytics"
      scroller={(el) => {
        page = el;
      }}
    >
      <div class="tu-line tu-nav">
        <h2>{tr("Analytics")}</h2>
        <div class="tu-segment">
          <For each={tokenUsage.enabled() ? tabs : dailyTabs}>
            {(t) => (
              <button aria-pressed={tab() === t.id} onClick={() => setTab(t.id)}>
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
      <Show when={ready()}>
        <Show when={tab() === tokenUsage.tab.id} fallback={<AnalyticsSection tab={tab()} selection={scope()} profileVisit={direct} />}>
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
