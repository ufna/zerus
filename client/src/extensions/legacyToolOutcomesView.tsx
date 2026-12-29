import { createMemo, Show } from "solid-js";
import { tr, uiLanguage } from "../i18n";
import { legacyFailureRate, TOOL_FAILURE_RATE_MINOR, type LegacyOutcomes } from "./legacyToolOutcomes";
import { toolFailureExplanation, toolFailureLabel } from "./legacyToolOutcomesLabels";

export function LegacyToolOutcomes(props: { value: LegacyOutcomes<number>; ungrouped?: number }) {
  const value = createMemo(() => props.value);
  const percent = createMemo(() => new Intl.NumberFormat(uiLanguage(), {
    style: "percent", minimumFractionDigits: 1, maximumFractionDigits: 1,
  }));
  const rate = () => {
    const fraction = legacyFailureRate(value());
    return fraction === undefined ? tr("No data") : percent().format(fraction);
  };
  return <>
    <dl class="ipkg-counts ipkg-outcomes tabular">
      <div><dt>{tr(toolFailureLabel)}</dt><dd>{rate()}</dd></div>
      <div><dt>{tr("Successful tool calls")}</dt><dd>{value().successful}</dd></div>
      <div><dt>{tr("Failed tool calls")}</dt><dd>{value().failed}</dd></div>
    </dl>
    <Show when={props.ungrouped !== undefined}>
      <div class="ipkg-window">{tr("Other eligible events excluded from the rate: %1", props.ungrouped!)}</div>
    </Show>
  </>;
}

export function LegacyToolOutcomeRules() {
  return <>
    <p>{tr(toolFailureExplanation)}</p>
    <p>{tr("Tool failure rate requires Inspector API 1.%1 or later.", TOOL_FAILURE_RATE_MINOR)}</p>
  </>;
}
