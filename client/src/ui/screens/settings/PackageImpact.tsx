import { For, Match, Show, Switch, createMemo, createSignal } from "solid-js";
import { sessionFileExternal } from "../../../bridge";
import type { CatalogPackage } from "../../../extensions/extensionCatalog";
import { matchesExample, reviewListing, type PackageOrigin, type packageImpact } from "../../../extensions/packageImpact";
import type { PackagePreview } from "../../../extensions/packages";
import { packageFeature, packageSlotName, widgetLocations } from "./PackageCompatibility";
import { tr } from "../../../i18n";
import { Icon } from "../../lib/icons";
import "../../styles/package-impact.css";

type Impact = ReturnType<typeof packageImpact>;
const supportUrl = "https://github.com/ufna/zerus/issues";

const origins: Record<PackageOrigin, () => string> = {
  bundled: () => tr("Included with Zerus"),
  kit: () => tr("Extension kit"),
  release: () => tr("GitHub example catalog"),
  example: () => tr("Example catalog"),
  catalog: () => tr("Unsigned catalog"),
  signed: () => tr("Signed catalog"),
  https: () => tr("HTTPS repository"),
  test: () => tr("Local test repository"),
  import: () => tr("Local JSON"),
  installed: () => tr("Installed on this computer"),
  rollback: () => tr("Local rollback copy"),
};

// Listing fields are text. A publisher cannot add links or trigger an opener.
export function ListingDetails(props: { metadata: NonNullable<CatalogPackage["official"]> }) {
  return <>
    <div><dt>{tr("Publisher")}</dt><dd><bdi dir="ltr">{props.metadata.namespace}</bdi></dd></div>
    <div><dt>{tr("License")}</dt><dd><bdi dir="ltr">{props.metadata.license}</bdi></dd></div>
    <div><dt>{tr("Support")}</dt><dd><bdi dir="ltr">{props.metadata.support}</bdi></dd></div>
    <div><dt>{tr("Data use")}</dt><dd><bdi>{props.metadata.dataUse}</bdi></dd></div>
  </>;
}

export function PackageSource(props: { item: PackagePreview; origin: PackageOrigin; publisherKey?: string }) {
  const example = createMemo(() => matchesExample(props.item, props.origin));
  const listing = createMemo(() => reviewListing(props.item, props.origin, props.publisherKey)?.official);
  const [failed, setFailed] = createSignal(false);
  async function support() {
    setFailed(false);
    try { await sessionFileExternal(supportUrl); }
    catch { setFailed(true); }
  }
  return <section class="pkg-origin">
    <dl>
      <div><dt>{tr("Source")}</dt><dd>{origins[props.origin]()}</dd></div>
      <Switch fallback={
        <div><dt>{tr("Author and license")}</dt><dd>{tr("Unverified")}</dd></div>
      }>
        <Match when={listing()}>{metadata => <ListingDetails metadata={metadata()} />}</Match>
        <Match when={example()}>
          <div><dt>{tr("Example copyright")}</dt><dd>{tr("Zerus contributors")}</dd></div>
          <div><dt>{tr("License")}</dt><dd>MIT</dd></div>
        </Match>
      </Switch>
    </dl>
    <Switch fallback={
      <p>{props.origin === "https" ? tr("Contact your repository operator for support.") :
        tr("Ask the sender for license terms and a support contact.")}</p>
    }>
      <Match when={listing()}>
        <Show when={props.origin !== "bundled"}><p>{tr("Matches the version in the Zerus catalog.")}</p></Show>
      </Match>
      <Match when={example()}>
        <a class="pkg-support" href={supportUrl} draggable={false}
          onAuxClick={event => event.preventDefault()} onDragStart={event => event.preventDefault()}
          onClick={event => { event.preventDefault(); void support(); }}>
          {tr("Example support on GitHub")}<Icon name="external-link" size={13} />
        </a>
        <Show when={failed()}><span role="alert">{tr("Could not open GitHub.")}</span></Show>
      </Match>
    </Switch>
  </section>;
}

export function PackagePreviewPanel(props: { item: PackagePreview }) {
  return <section class="pkg-placement">
    <For each={props.item.manifest.contributes}>{part =>
      <div>
        <span>{part.slot === "session.widget/1" ? widgetLocations(part.widget) :
          part.slot === "overview.metric/1" ? tr("Overview") :
          part.slot === "sessions.view/1" ? tr("Sessions") : packageSlotName(part.slot)}</span>
        <strong>{part.slot === "session.widget/1" ? <bdi>{part.widget.title}</bdi> : packageFeature(part.slot, part.query)}</strong>
      </div>
    }</For>
  </section>;
}

const states = {
  enabled: () => tr("Enabled"), disabled: () => tr("Disabled"), paused: () => tr("Newer API required"),
  backup: () => tr("Rollback copy only"), missing: () => tr("Missing"), different: () => tr("Different package contents"),
};

export function ImpactDetails(props: { impact: Impact }) {
  return <Show when={props.impact.incomplete || props.impact.profiles.length || props.impact.shared.length}>
    <section class="pkg-impact">
      <Show when={props.impact.profiles.length}>
        <strong>{tr("Saved profiles that use this package")}</strong>
        <ul><For each={props.impact.profiles}>{profile =>
          <li>
            <span><bdi>{profile.name}</bdi> <bdi dir="ltr">{profile.version}</bdi></span>
            <span>{states[profile.before]()}<Show when={profile.before !== profile.after}>
              {" → "}<strong>{states[profile.after]()}</strong>
            </Show></span>
          </li>
        }</For></ul>
        <p>{tr("Saved profiles keep their original requirements.")}</p>
      </Show>
      <Show when={props.impact.incomplete}>
        <p class="ec-warning">{tr("Some profile requirements could not be checked.")}</p>
      </Show>
      <Show when={props.impact.shared.length}>
        <strong>{tr("Also supplied by enabled packages")}</strong>
        <ul><For each={props.impact.shared}>{row =>
          <li>
            <span>{packageFeature(row.part.slot, row.part.query)}</span>
            <bdi dir="ltr">{row.ids.join(", ")}</bdi>
          </li>
        }</For></ul>
        <p>{tr("Shared counters and views appear once. Side panel cards share their position.")}</p>
        <Show when={props.impact.shared.some(({ part }) => part.query === "activity.groups/1")}>
          <p>{tr("Choose a source in Activity groups to switch counting rules.")}</p>
        </Show>
      </Show>
    </section>
  </Show>;
}
