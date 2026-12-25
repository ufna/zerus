import type { Component } from "solid-js";
import type { ExtensionFor } from "../../extensions/registry";
import { tr, trNoop } from "../../i18n";
import type { VoiceReport } from "../screens/settings/analytics-text";
import { VoiceCards } from "./AnalyticsCards";

// These reports project one aggregate. The host keeps the controller, range,
// active day, paging and export. Only table reports need a page of buckets.
export type DailyTab = "activity" | "reliability" | "voice";
type Projection = {
  kind: "table";
  highlightReliability: boolean;
  metrics: readonly (readonly [string, string])[];
} | {
  kind: "cards";
  component: Component<{ sources?: readonly VoiceReport[] }>;
};
type DailyReports = {
  [Tab in DailyTab]: Projection & {
    id: Tab;
    extension: ExtensionFor<"analytics.tab"> & `analytics.${Tab}`;
    label(): string;
    heading: string;
  }
};

export const dailyReports = {
  activity: {
    id: "activity", extension: "analytics.activity", label: () => tr("Activity"),
    heading: trNoop("Daily agent work"), kind: "table", highlightReliability: false,
    metrics: [
      ["turn_completed", trNoop("Completed turns")],
      ["work_ms", trNoop("Work")],
      ["approval_wait_ms", trNoop("Approval wait")],
      ["input_wait_ms", trNoop("Input wait")],
    ],
  },
  reliability: {
    id: "reliability", extension: "analytics.reliability", label: () => tr("Reliability"),
    heading: trNoop("Reliability"), kind: "table", highlightReliability: true,
    metrics: [
      ["turn_interrupted", trNoop("Interrupted turns")],
      ["delivery_failed", trNoop("Failed deliveries")],
      ["recovery_attempt", trNoop("Recovery attempts")],
      ["recovery_succeeded", trNoop("Recovered")],
    ],
  },
  voice: {
    id: "voice", extension: "analytics.voice", label: () => tr("Voice"),
    heading: trNoop("Voice processing"), kind: "cards", component: VoiceCards,
  },
} as const satisfies DailyReports;
