import { ErrorBoundary, For, Show, Suspense, lazy, type Component } from "solid-js";
import type { ObservedPane } from "../store/observed-timing";
import type { EstimatePaneView } from "../store/phase-estimates";
import { extensionEnabled, type ExtensionFor } from "./registry";

// A phase panel follows a read projection. The phase editor, actions and
// confirmation handlers stay with PhasePane, outside each panel's owner.
interface PhaseContext {
  team: string;
  phase: number;
  pane?: ObservedPane | null;
  estimates?: EstimatePaneView | null;
  readFailed: boolean;
}

type PanelId = ExtensionFor<"teams.phase">;
const panels: Record<PanelId, Component<PhaseContext>> = {
  "teams.observed-timing": lazy(() => import("../ui/teams/ObservedPanel").then(m => ({ default: m.ObservedPanel }))),
};
const panelIds = Object.keys(panels) as PanelId[];

export function TeamPhasePanels(props: PhaseContext) {
  return <For each={panelIds}>{id => {
    const Panel = panels[id];
    return <Show when={extensionEnabled(id)}>
      <ErrorBoundary fallback={() => { console.warn("Unavailable team phase panel", id); return null; }}>
        <Suspense><Panel {...props} /></Suspense>
      </ErrorBoundary>
    </Show>;
  }}</For>;
}
