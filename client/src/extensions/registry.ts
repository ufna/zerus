import { bundledWorkflows } from "./bundledWorkflows";
import { trNoop } from "../i18n";
import { flag, setSetting, settingsAvailable, settingsLoaded } from "../store/settings";
import { supportsVersion, type ApiVersion } from "./apiVersions";
import { extensionsPaused } from "./diagnostics";

// Each compiled host interface has its own version line. In particular,
// session.inspector here is independent of the public data package API.
const slotVersions = {
  "messaging.adapter": { major: 1, minor: 0 },
  "analytics.tab": { major: 1, minor: 0 },
  "activity.reply": { major: 1, minor: 0 },
  "workspace.page": { major: 1, minor: 0 },
  "overview.block": { major: 1, minor: 0 },
  "activity.history": { major: 1, minor: 0 },
  "session.tab": { major: 1, minor: 0 },
  "session.inspector": { major: 1, minor: 0 },
  "composer.launcher": { major: 1, minor: 0 },
  "activity.tasks": { major: 1, minor: 0 },
  "tasks.attachment": { major: 1, minor: 0 },
  "teams.phase": { major: 1, minor: 0 },
} as const satisfies Record<string, ApiVersion>;
type Slot = keyof typeof slotVersions;
type Registration = {
  slot: Slot; required: ApiVersion;
  activation?: "native" | "required"; inspector?: string;
  label: string; hint: string; group?: string; icon?: string;
};

export const TASKS_ID = "workspace.tasks";
export const AGENT_TEAMS_ID = "workspace.agent-teams";

// Only trusted, built-in client contributions. Keep the metadata inert so
// Settings and search never import a report, parser or worker to list it.
export const extensions = {
  "messaging.telegram": {
    slot: "messaging.adapter",
    required: { major: 1, minor: 0 },
    label: trNoop("Telegram"),
    hint: trNoop("Connect sessions to Telegram groups. Turning this off pauses delivery and keeps the bot and linked groups on this device."),
  },
  "analytics.tokens": {
    slot: "analytics.tab",
    required: { major: 1, minor: 0 },
    label: trNoop("Token usage"),
    hint: trNoop("Show the Tokens tab in Analytics. Turning it off keeps collection and history unchanged."),
  },
  "analytics.activity": {
    slot: "analytics.tab",
    required: { major: 1, minor: 0 },
    label: trNoop("Activity"),
    hint: trNoop("Show daily work, completed turns and wait times in Analytics."),
  },
  "analytics.reliability": {
    slot: "analytics.tab",
    required: { major: 1, minor: 0 },
    label: trNoop("Reliability"),
    hint: trNoop("Show interrupted turns, delivery failures and recovery attempts in Analytics."),
  },
  "analytics.voice": {
    slot: "analytics.tab",
    required: { major: 1, minor: 0 },
    label: trNoop("Voice"),
    hint: trNoop("Show voice processing statistics in Analytics. Recording and transcription stay available."),
  },
  "activity.reply-media": {
    slot: "activity.reply",
    required: { major: 1, minor: 0 },
    label: trNoop("Media previews in replies"),
    hint: trNoop("Preview images and videos linked in agent replies. Attachments and tool results stay available."),
  },
  "workspace.model-servers": {
    slot: "workspace.page",
    required: { major: 1, minor: 0 },
    label: trNoop("Model servers"),
    hint: trNoop("Show the Model servers page and settings. Hiding them leaves running servers and pending operations alone."),
  },
  "overview.machines": {
    slot: "overview.block",
    required: { major: 1, minor: 0 },
    label: trNoop("Machines in Overview"),
    hint: trNoop("Show machine cards and request live metrics while Overview is visible."),
  },
  "overview.account-limits": {
    slot: "overview.block",
    required: { major: 1, minor: 0 },
    label: trNoop("Account limits in Overview"),
    hint: trNoop("Show account usage and warnings in Overview. The Accounts page stays available."),
  },
  "activity.tool-media": {
    slot: "activity.history",
    required: { major: 1, minor: 0 },
    label: trNoop("Media previews in tool results"),
    hint: trNoop("Show images mentioned in completed tool results. Tool output and reply previews stay available."),
  },
  "session.processes": {
    slot: "session.tab",
    required: { major: 1, minor: 0 },
    label: trNoop("Processes tab"),
    hint: trNoop("Show process details and links when Processes is enabled. Hiding them does not stop commands or change process settings."),
  },
  "session.claude-loops": {
    slot: "session.inspector",
    required: { major: 1, minor: 0 },
    label: trNoop("Scheduled tasks in the side panel"),
    hint: trNoop("Show Claude loops and recorded ChatGPT tasks in Plan & agents. Hiding them leaves the jobs running."),
  },
  "session.goal": {
    slot: "session.inspector",
    required: { major: 1, minor: 0 },
    label: trNoop("Session goal"),
    hint: trNoop("Show the goal in Plan & agents and its shortcut in Activity. The agent keeps working toward the goal."),
  },
  "session.plan": {
    slot: "session.inspector",
    required: { major: 1, minor: 0 },
    label: trNoop("Agent task plan"),
    hint: bundledWorkflows ? trNoop("Show the steps reported by the agent in Plan & agents. The Tasks board stays available.")
      : trNoop("Show the steps reported by the agent in Plan & agents."),
  },
  "session.usage-breakdown": {
    slot: "session.inspector",
    required: { major: 1, minor: 0 },
    label: trNoop("Request usage and context"),
    hint: trNoop("Show usage by request type and context source in Details. Collection and history stay unchanged."),
  },
  "composer.recording": {
    slot: "composer.launcher",
    required: { major: 1, minor: 0 },
    label: trNoop("Voice and video recording buttons"),
    hint: trNoop("Show shortcuts to start recording in the message composer. You can still finish a recording, review it or send it."),
  },
  "activity.task-links": {
    slot: "activity.tasks",
    required: { major: 1, minor: 0 },
    label: trNoop("Task links in Activity"),
    hint: trNoop("Show current assignments and links in task messages. The Tasks board and task actions stay available."),
  },
  [TASKS_ID]: {
    slot: "session.tab",
    inspector: "tasks",
    group: trNoop("Tasks and Teams"), icon: "list-todo",
    activation: "required",
    required: { major: 1, minor: 0 },
    label: trNoop("Tasks"),
    hint: trNoop("Organize project work, assign tasks to sessions and review results in the side panel."),
  },
  "tasks.image-previews": {
    slot: "tasks.attachment",
    required: { major: 1, minor: 0 },
    label: trNoop("Image previews in Task View"),
    hint: trNoop("Load thumbnails automatically when viewing a task. You can always open an attachment yourself."),
  },
  [AGENT_TEAMS_ID]: {
    slot: "workspace.page",
    activation: "native",
    group: trNoop("Tasks and Teams"),
    required: { major: 1, minor: 0 },
    label: trNoop("Agent Teams"),
    hint: trNoop("Plan work, assign tasks and review results with a team of agents on this computer."),
  },
  "teams.observed-timing": {
    slot: "teams.phase",
    required: { major: 1, minor: 0 },
    label: trNoop("Observed timing in Teams"),
    hint: trNoop("Show recorded observations and estimates for a team phase. Hiding the panel leaves team actions and approvals available."),
  },
} as const satisfies Record<string, Registration>;

export type ExtensionId = keyof typeof extensions;
export type ExtensionFor<S extends Slot> = {
  [K in ExtensionId]: (typeof extensions)[K]["slot"] extends S ? K : never
}[ExtensionId];
const workflowIds = new Set<ExtensionId>([
  TASKS_ID, AGENT_TEAMS_ID, "activity.task-links", "tasks.image-previews", "teams.observed-timing",
]);
const registeredIds = Object.keys(extensions) as ExtensionId[];
export const extensionIds: readonly ExtensionId[] = registeredIds
  .filter(id => bundledWorkflows || !workflowIds.has(id));

export function featureContract(id: ExtensionId): { slot: string; required: ApiVersion; available: ApiVersion } {
  const { slot, required } = extensions[id];
  return { slot: `builtin.${slot}`, required: { ...required }, available: { ...slotVersions[slot] } };
}

export function acceptsRegistration({ slot, required }: { slot: string; required: ApiVersion }): boolean {
  return Object.hasOwn(slotVersions, slot) && supportsVersion(slotVersions[slot as Slot], required);
}

// Admission runs once for the fixed built-in list. A mismatched registration
// stays visible for inspection but cannot activate or change its preference.
const admitted = new Set(extensionIds.filter(id => acceptsRegistration(extensions[id])));
export const featureSupported = (id: ExtensionId) => admitted.has(id);

// Keep persisted side-panel routes discoverable without loading any screens.
export const inspectorRoutes = extensionIds.flatMap(id => {
  const item = extensions[id];
  return "inspector" in item && featureSupported(id) ? [item.inspector] : [];
});

// Native and required services own their state. Presentation profiles, the generic
// preference writer and a window's diagnostics pause cannot operate it.
export type NativeExtensionId = {
  [K in ExtensionId]: (typeof extensions)[K] extends { activation: "native" } ? K : never
}[ExtensionId];
export const isRequiredExtension = (id: ExtensionId) => (extensions[id] as Registration).activation === "required";
export type PreferenceExtensionId = {
  [K in ExtensionId]: (typeof extensions)[K] extends { activation: string } ? never : K
}[ExtensionId];
export const isPreferenceExtension = (id: ExtensionId): id is PreferenceExtensionId =>
  (extensions[id] as Registration).activation === undefined;
export const preferenceIds = extensionIds.filter(isPreferenceExtension);

// Shared presentation profiles must never start a connection on another device.
export type ProfileExtensionId = Exclude<PreferenceExtensionId, ExtensionFor<"messaging.adapter">>;
// The portable format is stable across builds. Only available switches
// participate in a review or a settings change on this computer.
export const portableProfileIds = registeredIds.filter((id): id is ProfileExtensionId =>
  isPreferenceExtension(id) && extensions[id].slot !== "messaging.adapter");
export const profileExtensionIds = portableProfileIds.filter(id => extensionIds.includes(id));

// Wait for the device's preferences before mounting default-on features.
// In particular, a disabled report must not briefly start a worker at boot.
export const extensionsReady = () => settingsLoaded();
export const extensionConfigured = (id: ExtensionId) => featureSupported(id)
  && (isRequiredExtension(id) || isPreferenceExtension(id) && settingsAvailable() && flag(`extensions/${id}`));
export const extensionEnabled = (id: ExtensionId) => extensionConfigured(id) && (isRequiredExtension(id) || !extensionsPaused());
export const setExtensionEnabled = (id: ExtensionId, enabled: boolean) =>
  featureSupported(id) && isPreferenceExtension(id) && settingsAvailable() ? setSetting(`extensions/${id}`, enabled) : Promise.resolve(false);
