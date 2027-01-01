import { Show } from "solid-js";
import type { ToolHistory } from "../../extensions/providerTools";
import { tr, uiLanguage } from "../../i18n";
import "./provider-tools.css";

export function ProviderToolReceipt(props: { history: ToolHistory; warningId?: string }) {
  const { record, failed, pending, reading, check } = props.history;
  const warning = () => props.warningId ? pending() : record()?.status === "running";
  const outcome = () => {
    switch (record()?.status) {
      case "running": return tr("Running");
      case "done": return tr("Done");
      case "refused": return tr("Refused");
      case "unknown": return tr("Result unknown");
    }
  };
  return <Show when={record() || warning() || failed()}>
    <div class="provider-tool-receipt">
      <Show when={record()}>{item => {
        const date = () => new Date(item().started * 1000);
        return <>
          <div class="provider-tool-receipt-row" role="status">
            <strong>{tr("Last tool action")}</strong>
            <bdi>{item().label}</bdi>
            <strong>{outcome()}</strong>
            <time dateTime={date().toISOString()}>{date().toLocaleString(uiLanguage())}</time>
          </div>
          <Show when={item().message}>{message => <bdi>{message()}</bdi>}</Show>
          <Show when={item().status === "unknown"}>
            <div role="alert">{tr("The earlier action may still have taken effect. Check its original result before trying again.")}</div>
          </Show>
          <details>
            <summary>{tr("Details")}</summary>
            <div>{tr("Tool action")} <code dir="ltr">{item().operation}</code></div>
            <div>{tr("Tool version")} <code dir="ltr">{item().kit}</code></div>
            <div>{tr("Review digest")} <code dir="ltr">{item().scope}</code></div>
          </details>
        </>;
      }}</Show>
      <Show when={warning()}>
        <div id={props.warningId} role="alert">
          {tr("The tool may keep running after you disable this provider and may be unable to deliver its result.")}
        </div>
      </Show>
      <Show when={failed()}>
        <div class="provider-tool-receipt-row" role="alert">
          {tr("Could not read the last tool result.")}
          <button type="button" class="btn small" disabled={reading()} onClick={() => void check()}>{tr("Check result")}</button>
        </div>
      </Show>
    </div>
  </Show>;
}
