import { Show, createEffect, on } from "solid-js";
import { maintenanceIntent } from "../../../store/maintenance";
import { desktopService } from "../../../store/desktopService";
import { tr } from "../../../i18n";
import { Actions, Status } from "./ui";

/** Read once per page visit, independent of transitions between setup,
 * loading and editing. A receipt lookup must never configure the service. */
export function observeMaintenanceReceipt() {
  createEffect(on(desktopService.enabled, enabled => {
    if (enabled) void maintenanceIntent.check().catch(() => {});
  }));
}

export function MaintenanceStatus(props: { apply?: boolean }) {
  return <>
    <Show when={maintenanceIntent.busy() && maintenanceIntent.pending()}>
      <Status kind="busy">{tr("Saving changes…")}</Status>
    </Show>
    <Show when={!maintenanceIntent.blocked() && maintenanceIntent.error()}>{(message) => <Status kind="error">{message()}</Status>}</Show>
    <Show when={maintenanceIntent.blocked() && !maintenanceIntent.busy()}>
      <Status kind="warn">{tr("Save not confirmed. Check the result before saving again.")}</Status>
      <Actions><button type="button" class="btn" disabled={maintenanceIntent.busy()}
        onClick={() => void maintenanceIntent.check().catch(() => {})}>{tr("Check result")}</button></Actions>
    </Show>
    <Show when={props.apply && !maintenanceIntent.blocked()}>
      <p class="set-group-hint">{tr("Apply current update preferences and connect shared recovery settings. They continue in the desktop service when this window is closed.")}</p>
      <Actions><button type="button" class="btn" disabled={maintenanceIntent.busy() || !desktopService.ready("fleet")}
        onClick={() => void maintenanceIntent.submit().catch(() => {})}>{tr("Apply background settings")}</button></Actions>
    </Show>
    <Show when={props.apply && !maintenanceIntent.error() && !maintenanceIntent.blocked() && maintenanceIntent.result()?.state === "applied"}>
      <Status kind="ok">{tr("Settings applied.")}</Status>
    </Show>
  </>;
}
