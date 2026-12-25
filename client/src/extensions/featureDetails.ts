import { tr } from "../i18n";
import type { ExtensionId } from "./registry";

type Details = { location: string; requirement: string };

// Describe where a feature applies even when it is off or its data is
// unavailable. Hosts own the actual eligibility checks and subscriptions.
export function featureDetails(id: ExtensionId): Details {
  switch (id) {
    case "analytics.tokens":
      return { location: tr("Analytics"), requirement: tr("Uses token details recorded by the selected computers.") };
    case "analytics.activity":
    case "analytics.reliability":
      return { location: tr("Analytics"), requirement: tr("Uses daily agent statistics for the selected computers and dates.") };
    case "analytics.voice":
      return { location: tr("Analytics"), requirement: tr("Speech statistics are collected separately from agent analytics.") };
    case "activity.reply-media":
      return { location: tr("Activity"), requirement: tr("The reply must link to a supported media file.") };
    case "activity.tool-media":
      return { location: tr("Activity"), requirement: tr("Web search and web fetch results are excluded.") };
    case "activity.task-links":
      return { location: tr("Activity"), requirement: tr("Links use tasks from the current project.") };
    case "workspace.model-servers":
      return { location: tr("Workspace"), requirement: tr("Add a server in Settings to see the page in the sidebar.") };
    case "overview.machines":
      return { location: tr("Overview"), requirement: tr("Live metrics require a connection to the computer.") };
    case "overview.account-limits":
      return { location: tr("Overview"), requirement: tr("Usage depends on the limits reported for each account.") };
    case "session.processes":
      return { location: tr("Sessions"), requirement: tr("Turn on the Processes tab in Settings under Processes.") };
    case "session.claude-loops":
      return { location: tr("Plan & agents"), requirement: tr("Open a live Claude session with scheduled jobs.") };
    case "session.goal":
      return { location: tr("Plan & agents"), requirement: tr("Appears when the session has a goal.") };
    case "session.plan":
      return { location: tr("Plan & agents"), requirement: tr("Appears when the agent reports steps for the current plan.") };
    case "session.usage-breakdown":
      return { location: tr("Details"), requirement: tr("Requires recorded request or context data for this session.") };
    case "composer.recording":
      return { location: tr("Composer"), requirement: tr("Voice recording needs microphone access, and video support varies by device.") };
    case "tasks.image-previews":
      return { location: tr("Task View"), requirement: tr("The task needs an image attachment that Zerus can preview.") };
    case "teams.observed-timing":
      return { location: tr("Teams"), requirement: tr("Open a team phase with Agent Teams (preview) enabled.") };
  }
}
