import { For, Show, createMemo, type JSX } from "solid-js";
import { catalogPackageTitle } from "../../../extensions/extensionCatalog";
import type { ExtensionKit } from "../../../extensions/extensionKits";
import { packages } from "../../../extensions/packages";
import {
  comparePackage, packageReference, type PackageComparison, type ProfilePackage,
} from "../../../extensions/profilePackages";
import { tr } from "../../../i18n";
import { mismatchLabel } from "./PackageCompatibility";
import { Icon } from "../../lib/icons";
import "../../styles/profile-packages.css";

export function statusLabel(comparison: PackageComparison) {
  switch (comparison.status) {
    case "unavailable": return tr("Package list unavailable");
    case "incompatible": return tr("Newer API required");
    case "missing": return tr("Not installed");
    case "disabled": return tr("Exact match, disabled");
    case "ready": return tr("Exact match, enabled");
    case "older": return tr("Older version installed (%1)", comparison.installed!.manifest.version);
    case "newer": return tr("Newer version installed (%1)", comparison.installed!.manifest.version);
    case "different": return tr("Different fingerprint");
    case "permissions": return tr("Different permissions");
  }
}

export function permissionLabel(permission: string) {
  switch (permission) {
    case "overview.attention.read/1": return tr("Count sessions needing attention");
    case "overview.active.read/1": return tr("Count active sessions");
    case "overview.all.read/1": return tr("Count all sessions");
    case "overview.offline.read/1": return tr("Count sessions without current data");
    case "sessions.view.render/1": return tr("Show background sessions");
    case "session.progress.render/1": return tr("Show plan progress");
    case "session.subagents.render/1": return tr("Show subagent activity");
    case "activity.breakdown.render/1": return tr("Show Activity breakdown");
    case "activity.groups.render/1": return tr("Show Activity groups");
    default: return tr("Unknown permission");
  }
}

function Evidence(props: { source: string; item: ProfilePackage; expected?: readonly string[]; enabled?: boolean }) {
  return <div>
    <dt>
      {props.source} <span class="tabular">{props.item.version}</span>
      <Show when={props.enabled !== undefined}>
        <span class="chip">{props.enabled ? tr("Enabled") : tr("Disabled")}</span>
      </Show>
    </dt>
    <dd>
      <code class="pp-digest" dir="ltr">SHA-256 {props.item.digest}</code>
      <For each={props.item.permissions}>{(permission, index) =>
        <code dir="ltr" classList={{ "pp-different": !!props.expected && permission !== props.expected[index()] }}>
          {permission}
        </code>
      }</For>
    </dd>
  </div>;
}

export function ProfilePackages(props: {
  requirements: readonly ProfilePackage[];
  mode?: "kit" | "export";
  bundled?: ExtensionKit["items"];
  action?(reference: ProfilePackage): JSX.Element;
}) {
  // The host owns the listener. Reading that same snapshot keeps the review
  // live without fetching, acquiring permissions or reopening action dialogs.
  const comparisons = createMemo(() => {
    const snapshot = packages.snapshot();
    return props.requirements.map(ref => comparePackage(ref, snapshot));
  });
  const included = (state: PackageComparison["status"]) =>
    state === "ready" || (props.mode === "export" && state === "disabled");
  const ready = () => comparisons().filter(c => included(c.status)).length;
  const title = () => props.mode ? tr("Packages in the kit") : tr("Package requirements");
  function description() {
    if (props.mode === "export")
      return tr("One JSON file will contain this profile and the listed packages, including their rules. Activation stays on this device.");
    if (props.mode === "kit")
      return tr("All files match the profile. Check the source before installing. Saving the profile keeps only the requirements. Applying settings leaves packages unchanged.");
    return tr("Until matched locally, these requirements are unverified. Applying a profile grants no permissions and leaves packages unchanged.");
  }
  return <Show when={props.requirements.length}>
    <section class="profile-packages" aria-label={title()}>
      <h3>{title()}
        <span class="tabular" role="status">{props.mode === "export"
          ? tr("%1 of %2 matched", ready(), props.requirements.length)
          : tr("%1 of %2 ready", ready(), props.requirements.length)}</span>
      </h3>
      <p>{description()}</p>
      <ul class="pp-list">
        <For each={props.requirements}>{(reference, index) => {
          const comparison = () => comparisons()[index()];
          const state = () => comparison().status;
          const title = createMemo(() => catalogPackageTitle(
            props.bundled?.get(reference.id)?.item ?? comparison().installed, reference,
          ));
          const local = createMemo(() => {
            const item = comparison().installed;
            return item && packageReference(item);
          });
          // A version mismatch can also mask a change in permissions.
          const different = () => {
            const actual = local()?.permissions;
            return actual && (actual.length !== reference.permissions.length ||
              actual.some((permission, i) => permission !== reference.permissions[i]));
          };
          return <li class="pp-row" data-status={state()}>
            <div class="pp-head">
              <strong><bdi>{title() ?? reference.id}</bdi></strong>
              <span class="pp-version tabular" dir="ltr">{reference.version}</span>
              <span class="pp-state" classList={{ "pp-match": included(state()) }}>
                <Icon name={included(state()) ? "check" : "circle-alert"} size={14} />
                {statusLabel(comparison())}
              </span>
            </div>
            <Show when={title()}><bdi class="pp-id mono" dir="ltr">{reference.id}</bdi></Show>
            <dl class="pp-claims">
              <div><dt>{tr("Profile")}</dt><dd>{reference.permissions.map(permissionLabel).join(", ")}</dd></div>
              <Show when={different()}>
                <div>
                  <dt class="pp-different">{tr("Local package")}</dt>
                  <dd><For each={local()!.permissions}>{(permission, i) => <>
                    {i() > 0 ? ", " : ""}
                    <span classList={{ "pp-different": permission !== reference.permissions[i()] }}>{permissionLabel(permission)}</span>
                  </>}</For></dd>
                </div>
              </Show>
            </dl>
            <Show when={comparison().installed?.incompatible}>{reason =>
              <p class="ec-warning">{mismatchLabel(reason())}{" "}
                {reason().wasEnabled && tr("Paused here. It will run on a compatible client unless you disable it.")}
              </p>
            }</Show>
            <Show when={comparison().rollback}>
              <p class="pp-rollback"><Icon name="rotate-ccw" size={13} />{tr("An exact match is available for rollback.")}</p>
            </Show>
            <details class="pp-details">
              <summary>{tr("Permissions and fingerprints")}</summary>
              <dl>
                <Evidence source={tr("Profile")} item={reference} />
                <Show when={local()}>{item =>
                  <Evidence source={tr("Local package")} item={item()} expected={reference.permissions}
                    enabled={comparison().installed?.incompatible?.wasEnabled ? undefined : comparison().installed?.enabled} />
                }</Show>
              </dl>
            </details>
            {props.action?.(reference)}
          </li>;
        }}</For>
      </ul>
    </section>
  </Show>;
}
