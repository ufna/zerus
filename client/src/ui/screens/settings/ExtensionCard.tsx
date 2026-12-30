import { createSignal, createUniqueId, Show, type JSX } from "solid-js";
import { tr } from "../../../i18n";
import { Icon } from "../../lib/icons";
import "../../styles/extension-card.css";

type Kind = "provider" | "feature" | "package" | "local-provider";
const classes = {
  provider: "adapter-row", feature: "extension-setting", package: "pkg-installed", "local-provider": "local-provider",
};

// Keep disclosure separate from the primary control. Looking at a card
// must never toggle a launcher, change a preference or grant a package.
export function ExtensionCard(props: {
  kind: Kind;
  id: string;
  title: string;
  icon?: JSX.Element;
  version?: string;
  location?: string;
  status: string;
  tone: "active" | "muted" | "neutral";
  summary: JSX.Element;
  control?: JSX.Element;
  expanded?: boolean;
  onExpand?(open: boolean): void;
  footer?: JSX.Element;
  children: JSX.Element;
}) {
  const [disclosed, setDisclosed] = createSignal(false);
  const open = () => props.expanded ?? disclosed();
  const toggle = () => (props.onExpand ?? setDisclosed)(!open());
  const panel = createUniqueId();
  const title = panel + "-title";
  const summary = panel + "-summary";
  const installed = props.kind === "package";
  const local = props.kind === "local-provider";
  const kindLabel = () => props.kind === "provider" ? tr("Provider adapter")
    : local ? tr("Local provider") : installed ? tr("Local package") : tr("Built-in feature");

  // Installed IDs may coincide with built-ins. Only trusted registrations
  // participate in settings anchors, and the panel ID is always generated.
  return <article class={"extension-card " + classes[props.kind]} data-kind={props.kind} data-expanded={open()}
    data-setting={installed || local ? undefined : props.id} data-package-id={installed ? props.id : undefined}
    data-provider-id={local ? props.id : undefined}
    tabindex={installed ? -1 : undefined} aria-label={installed ? props.id : props.title}>
    <div class="extension-card-head">
      <button type="button" class="extension-disclosure" classList={{ "adapter-toggle": props.kind === "provider" }}
        aria-expanded={open()} aria-controls={panel} aria-labelledby={title} aria-describedby={summary}
        title={tr("Details")} onClick={toggle}>
        <span class="extension-icon" aria-hidden="true">{props.icon ?? <Icon name="box" size={18} />}</span>
        <span class="extension-caption">
          <span class="extension-title" id={title}>
            <strong><bdi>{props.title}</bdi></strong>
            <Show when={props.version}><span class="chip tabular" dir="ltr">{props.version}</span></Show>
          </span>
          <span class="extension-summary" id={summary}>{props.summary}</span>
        </span>
        <span class="extension-arrow" aria-hidden="true"><Icon name="chevron-down" size={17} /></span>
      </button>
      <div class="extension-control" role="group" aria-labelledby={title}>
        <span class="extension-status" data-tone={props.tone}>{props.status}</span>
        {props.control}
      </div>
    </div>
    <div class="extension-panel" id={panel} hidden={!open()}>
      <Show when={open() || installed}>
        <div class="extension-identity">
          <span>{kindLabel()}</span>
          <Show when={props.location}><span class="extension-location">{props.location}</span></Show>
          <Show when={!local && props.title !== props.id}><code dir="ltr">{props.id}</code></Show>
        </div>
        {props.children}
      </Show>
    </div>
    {props.footer}
  </article>;
}
