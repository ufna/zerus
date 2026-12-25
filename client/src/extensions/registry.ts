import { trNoop } from "../i18n";
import { flag, setSetting, settingsAvailable, settingsLoaded } from "../store/settings";

// Only trusted, built-in client contributions. Keep the metadata inert so
// Settings and search never import a report, parser or worker to list it.
export const extensions = {
  "analytics.tokens": {
    slot: "analytics.tab",
    label: trNoop("Token usage"),
    hint: trNoop("Show the Tokens tab in Analytics. Turning it off keeps collection and history unchanged."),
  },
  "analytics.activity": {
    slot: "analytics.tab",
    label: trNoop("Activity"),
    hint: trNoop("Show daily work, completed turns and wait times in Analytics."),
  },
  "analytics.reliability": {
    slot: "analytics.tab",
    label: trNoop("Reliability"),
    hint: trNoop("Show interrupted turns, delivery failures and recovery attempts in Analytics."),
  },
  "analytics.voice": {
    slot: "analytics.tab",
    label: trNoop("Voice"),
    hint: trNoop("Show voice processing statistics in Analytics. Recording and transcription stay available."),
  },
  "activity.reply-media": {
    slot: "activity.reply",
    label: trNoop("Media previews in replies"),
    hint: trNoop("Preview images and videos linked in agent replies. Attachments and tool results stay available."),
  },
  "workspace.model-servers": {
    slot: "workspace.page",
    label: trNoop("Model servers"),
    hint: trNoop("Show the Model servers page and settings. Hiding them leaves running servers and pending operations alone."),
  },
  "overview.machines": {
    slot: "overview.block",
    label: trNoop("Machines in Overview"),
    hint: trNoop("Show machine cards and request live metrics while Overview is visible."),
  },
  "overview.account-limits": {
    slot: "overview.block",
    label: trNoop("Account limits in Overview"),
    hint: trNoop("Show account usage and warnings in Overview. The Accounts page stays available."),
  },
  "activity.tool-media": {
    slot: "activity.history",
    label: trNoop("Media previews in tool results"),
    hint: trNoop("Show images mentioned in completed tool results. Tool output and reply previews stay available."),
  },
  "session.processes": {
    slot: "session.tab",
    label: trNoop("Processes tab"),
    hint: trNoop("Show process details and links when Processes is enabled. Hiding them does not stop commands or change process settings."),
  },
  "session.claude-loops": {
    slot: "session.inspector",
    label: trNoop("Claude loops in the side panel"),
    hint: trNoop("Show scheduled Claude jobs in Plan & agents. Hiding them leaves the jobs running."),
  },
  "session.goal": {
    slot: "session.inspector",
    label: trNoop("Session goal"),
    hint: trNoop("Show the goal in Plan & agents and its shortcut in Activity. The agent keeps working toward the goal."),
  },
  "session.plan": {
    slot: "session.inspector",
    label: trNoop("Agent task plan"),
    hint: trNoop("Show the steps reported by the agent in Plan & agents. The Tasks board stays available."),
  },
  "session.usage-breakdown": {
    slot: "session.inspector",
    label: trNoop("Request usage and context"),
    hint: trNoop("Show usage by request type and context source in Details. Collection and history stay unchanged."),
  },
  "composer.recording": {
    slot: "composer.launcher",
    label: trNoop("Voice and video recording buttons"),
    hint: trNoop("Show shortcuts to start recording in the message composer. You can still finish a recording, review it or send it."),
  },
  "activity.task-links": {
    slot: "activity.tasks",
    label: trNoop("Task links in Activity"),
    hint: trNoop("Show current assignments and links in task messages. The Tasks board and task actions stay available."),
  },
  "tasks.image-previews": {
    slot: "tasks.attachment",
    label: trNoop("Image previews in Task View"),
    hint: trNoop("Load thumbnails automatically when viewing a task. You can always open an attachment yourself."),
  },
  "teams.observed-timing": {
    slot: "teams.phase",
    label: trNoop("Observed timing in Teams"),
    hint: trNoop("Show recorded observations and estimates for a team phase. Hiding the panel leaves team actions and approvals available."),
  },
} as const;

export type ExtensionId = keyof typeof extensions;
type Slot = (typeof extensions)[ExtensionId]["slot"];
export type ExtensionFor<S extends Slot> = {
  [K in ExtensionId]: (typeof extensions)[K]["slot"] extends S ? K : never
}[ExtensionId];
export const extensionIds = Object.keys(extensions) as readonly ExtensionId[];

// Wait for the device's preferences before mounting default-on features.
// In particular, a disabled report must not briefly start a worker at boot.
export const extensionsReady = () => settingsLoaded();
export const extensionEnabled = (id: ExtensionId) => settingsAvailable() && flag(`extensions/${id}`);
export const setExtensionEnabled = (id: ExtensionId, enabled: boolean) =>
  settingsAvailable() ? setSetting(`extensions/${id}`, enabled) : Promise.resolve(false);
