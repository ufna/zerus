import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { withoutCode } from "../../../store/sentences";
import { tr, trNoop } from "../../../i18n";
import { agyPreview } from "../../../store/agyPreview";
import { catalog } from "../../../store/catalog";
import { Group, Row, SectionHead, Switch } from "./ui";
import { Icon } from "../../lib/icons";
import type { Status } from "../../sessions/types";

const INACTIVE_STATUSES = new Set<Status>(["ended", "paused", "offline"]);

function PreviewOffDialog(props: { onCancel: () => void; onConfirm: () => void }) {
  let dialog: HTMLDialogElement | undefined;
  const origin = document.activeElement instanceof HTMLElement ? document.activeElement : undefined;
  onMount(() => {
    dialog?.showModal();
    queueMicrotask(() => dialog?.querySelector<HTMLElement>("[data-cancel]")?.focus());
  });
  onCleanup(() => {
    if (dialog?.open) dialog.close();
    if (origin?.isConnected) origin.focus();
  });
  return (
    <dialog
      ref={dialog}
      class="dlg"
      aria-labelledby="agy-off-title"
      aria-describedby="agy-off-text"
      onCancel={(event) => {
        event.preventDefault();
        props.onCancel();
      }}
    >
      <div class="dlg-head">
        <Icon name="triangle-alert" size={18} class="warn" />
        <h2 id="agy-off-title">{tr("Turn Google Antigravity off?")}</h2>
      </div>
      <div class="dlg-body">
        <p id="agy-off-text">
          {tr("Live Antigravity sessions keep running, but new sessions and account controls are hidden until you turn the preview back on.")}
        </p>
      </div>
      <div class="dlg-foot">
        <span class="spacer" />
        <button type="button" class="btn solid-danger" onClick={props.onConfirm}>
          {tr("Turn off")}
        </button>
        <button type="button" class="btn primary" data-cancel autofocus onClick={props.onCancel}>
          {tr("Cancel")}
        </button>
      </div>
    </dialog>
  );
}

export function AntigravitySection() {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [uncertain, setUncertain] = createSignal("");
  const [confirming, setConfirming] = createSignal(false);

  const state = () => agyPreview.state();
  const hasLiveAgy = () =>
    Object.values(catalog.rows).some(
      (row) => row.agent === "agy" && !INACTIVE_STATUSES.has(row.status),
    );
  const disabled = () => busy() || state() === "unavailable" || state() === "unknown";

  const apply = async (on: boolean) => {
    setBusy(true);
    setError("");
    setUncertain("");
    try {
      const outcome = await agyPreview.set(on);
      if (outcome.outcome === "failed") setError(outcome.detail);
      else if (outcome.outcome === "uncertain") setUncertain(outcome.detail);
    } finally {
      setBusy(false);
    }
  };

  const change = (on: boolean) => {
    if (on === (state() === "on") || disabled()) return;
    if (!on && hasLiveAgy()) {
      setConfirming(true);
      return;
    }
    void apply(on);
  };

  return (
    <>
      <SectionHead title={trNoop("Antigravity")} />
      <Group>
        <Row
          label={trNoop("Google Antigravity (preview)")}
          for="set-agy-preview"
          disabled={disabled()}
          hint={trNoop("Applies to this computer. Nothing runs until an Antigravity session is started.")}
        >
          <Switch
            id="set-agy-preview"
            checked={state() === "on"}
            disabled={disabled()}
            label={trNoop("Google Antigravity (preview)")}
            onChange={change}
          />
        </Row>
        <Show when={state() === "unavailable"}>
          <p class="set-group-hint" role="note" data-agy-unavailable>
            {agyPreview.readError() ||
              tr("hgs is unavailable on this computer, so the preview cannot be changed.")}
          </p>
          <button
            type="button"
            class="btn small"
            disabled={busy()}
            onClick={() => void agyPreview.recheck()}
          >
            {tr("Read again")}
          </button>
        </Show>
        <Show when={state() === "unknown"}>
          <p class="set-group-hint" role="status" data-agy-unknown>
            {tr("The preview state is unknown.")}{" "}
            <button
              type="button"
              class="btn small"
              disabled={busy()}
              onClick={() => void agyPreview.recheck()}
            >
              {tr("Read again")}
            </button>
          </p>
        </Show>
        <Show when={error()}>
          <p class="set-group-hint" role="alert" data-agy-error>
            {withoutCode(error())}
          </p>
        </Show>
        <Show when={uncertain()}>
          <p class="set-group-hint" role="status" data-agy-uncertain>
            {tr("The change could not be confirmed. Nothing on screen changed.")}{" "}
            <button
              type="button"
              class="btn small"
              disabled={busy()}
              onClick={() => {
                setUncertain("");
                void agyPreview.recheck();
              }}
            >
              {tr("Read the state again")}
            </button>
          </p>
        </Show>
      </Group>
      <Show when={confirming()}>
        <PreviewOffDialog
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            void apply(false);
          }}
        />
      </Show>
    </>
  );
}
