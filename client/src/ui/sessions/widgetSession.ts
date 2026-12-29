import { createContext, createMemo, createRenderEffect, createSignal, onCleanup, untrack, useContext, type Accessor } from "solid-js";
import { packages, usePackages } from "../../extensions/packages";
import { widgetSelection, widgetSources } from "../../extensions/widgets";
import { selected } from "../../store/ui";
import { createActivityWindow } from "./ActivityWindow";

type Source = ReturnType<typeof widgetSources>[number];
type Binding = Source & { index: Accessor<number>; advance(): void };

export function createWidgetSession() {
  usePackages();
  const selection = createMemo(() => widgetSelection(selected()));
  const [panel, setPanel] = createSignal(false);
  const sources = createMemo(widgetSources);
  const window = createActivityWindow(() => panel() || (!!selection() && !!sources().length));
  let previous: string | undefined;
  let disposed = false;
  onCleanup(() => { disposed = true; });

  // One bounded set of local view choices for this selection. A catalog
  // revision always replaces command bindings, even for an identical digest.
  const bindings = createMemo<Binding[]>((old) => {
    const key = selection();
    const peers = key === previous ? old : [];
    previous = key;
    if (!key) return [];
    return sources().map(source => {
      const prior = peers.find(item => item.id === source.id && item.command === source.command && item.digest === source.digest);
      const [index, setIndex] = createSignal(prior ? untrack(prior.index) : 0);
      return { ...source, index, advance: () => setIndex(i => (i + 1) % source.widget.views.length) };
    });
  }, []);

  const items = createMemo(() => bindings().map(binding => {
    const views = binding.widget.views;
    const view = () => views[binding.index()];
    const command = createMemo<{ next: string; action(): boolean } | undefined>(() => {
      const sample = window.histogram();
      if (views.length < 2 || !sample || packages.saving()) return;
      const next = views[(binding.index() + 1) % views.length];
      // A detached button or a menu left open across a redraw cannot
      // address a replacement. Identity also fences a complete view cycle.
      const action = () => {
        if (disposed || !bindings().includes(binding) || command()?.action !== action) return false;
        binding.advance();
        return true;
      };
      return { next: next.name, action };
    });
    return { id: binding.id, title: binding.widget.title, placements: binding.widget.placements, view, command };
  }));
  const [reveal, requestReveal] = createSignal<{ item: ReturnType<typeof items>[number]; tab: boolean }>();
  return { window, setPanel, items, reveal, requestReveal };
}

export const WidgetContext = createContext<ReturnType<typeof createWidgetSession>>();
export function usePanelWindow(enabled: Accessor<boolean>) {
  const session = useContext(WidgetContext);
  if (!session) return createActivityWindow(enabled);
  createRenderEffect(() => session.setPanel(enabled()));
  onCleanup(() => session.setPanel(false));
  return session.window;
}
