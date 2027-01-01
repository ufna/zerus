import { bundledWorkflows } from "../../../extensions/bundledWorkflows";
import { createSignal, type JSX } from "solid-js";
import { inTauri } from "../../../bridge";
import { platform } from "../../../store/shortcuts";
import { openPriority, setPage } from "../../../store/ui";
import { AppearanceSection } from "./Appearance";
import { providerAdapters } from "../../../extensions/providerAdapters";
import { extensionCatalog, widgetExamples } from "../../../extensions/extensionCatalog";
import { ExtensionsSection } from "./Extensions";
import { extensionOptions, optionIds } from "../../../extensions/options";
import { extensionIds, extensions, extensionsReady, featureContract } from "../../../extensions/registry";
import { packages } from "../../../extensions/packages";
import { workspaceSettings, workspaceWidths } from "../../../extensions/workspacePages";
import { SessionsSection } from "./Sessions";
import { ClaudeGatewaySection } from "./ClaudeGateway";
import { KeyboardSection } from "./Keyboard";
import { VoiceSection, refreshVoice } from "./Voice";
import { PrioritySection, RecoverySection, refreshRecovery } from "./Recovery";
import { FilesSection } from "./Files";
import { ApprovalsSection } from "./Approvals";
import { AgentsSection } from "./Agents";
import { WorktreesSection, refreshWorktrees } from "./Worktrees";
import { MobileSection } from "./Mobile";
import { messengers } from "../../../extensions/messaging";
import { ProcessesSection } from "./Processes";
import { ServiceSection } from "./Service";
import { AboutSection, refreshAbout } from "./About";
import { UpdatesSection } from "./Updates";
import { refreshUpdates } from "../../../store/updates";
import { trNoop } from "../../../i18n";

export type SectionId =
  | "appearance" | "keyboard" | "voice" | "extensions" | "sessions" | "worktrees" | "processes" | "mobile"
  | "agents" | "teams" | "modelservers" | "claude-gateway" | "approvals" | "recovery" | "priority"
  | "files" | "service" | "updates" | "about" | (typeof messengers)[number]["settings"]["id"];

export interface Section {
  id: SectionId;
  group: string;
  label: string;
  icon: string;
  component: (props: { reveal?: { anchor?: string } }) => JSX.Element;
  visible?: () => boolean;
  /** Initial reads belong to the component. Only re-read on an explicit reopen. */
  refresh?: () => void;
  topics: readonly Topic[];
}

interface Topic { label: string; anchor?: string; aliases?: string; secondary?: boolean; visible?: () => boolean }
const topic = (label: string, anchor?: string, aliases?: string): Topic => ({ label, anchor, aliases });

const ui = trNoop("Interface");
const workspace = trNoop("Workspace");
const agents = trNoop("Agents and models");
const automation = trNoop("Automation");
const system = trNoop("System");

// Stable route IDs are independent of labels and order. The search vocabulary
// is static so looking for a control never has to open its page or read values.
export const SECTIONS: readonly Section[] = [
  { group: ui, id: "appearance", label: trNoop("Appearance"), icon: "palette", component: AppearanceSection, topics: [
    topic(trNoop("Interface language"), "interface", trNoop("English Russian")),
    topic(trNoop("Keep Zerus above other windows"), "interface", trNoop("Always on top")),
    topic(trNoop("Theme"), "theme", trNoop("Dark light system colors")),
    topic(trNoop("Theme and skins"), "theme"),
    topic(trNoop("Import skin…"), "theme", trNoop("Skins folder")),
    topic(trNoop("Content scale"), "layout", trNoop("Zoom text size terminal")),
    topic(trNoop("Activity width"), "layout", trNoop("Full-width Activity")),
    topic(trNoop("Overview width"), "layout", trNoop("Full-width Overview")),
    topic(trNoop("Analytics width"), "layout", trNoop("Full-width Analytics")),
    ...workspaceWidths.map(item => ({ ...topic(item.label, "layout", item.full), visible: item.visible })),
    topic(trNoop("Detailed output"), "activity", trNoop("Activity display")),
    topic(trNoop("Usage limit indicator"), "activity", trNoop("Quota reset countdown")),
    topic(trNoop("Reduce motion"), "motion", trNoop("Animations")),
    topic(trNoop("Animate working sessions"), "motion"),
  ] },
  { group: ui, id: "keyboard", label: trNoop("Keyboard"), icon: "keyboard", component: KeyboardSection, topics: [
    topic(trNoop("Keyboard shortcuts"), undefined, trNoop("Hotkeys commands reset")),
  ] },
  { group: ui, id: "voice", label: trNoop("Voice input"), icon: "mic", component: VoiceSection, refresh: refreshVoice, topics: [
    topic(trNoop("Sending recordings"), "voice-send", trNoop("Preview before sending")),
    topic(trNoop("Recognition providers"), "speech", trNoop("Speech transcription")),
    topic(trNoop("Microphone on this device"), "microphone"),
  ] },
  { group: ui, id: "extensions", label: trNoop("Extensions"), icon: "layers", component: ExtensionsSection,
    topics: [topic(trNoop("Local packages"), "extension-packages"),
      { ...topic(trNoop("Team handoffs"), "extension-handoffs", trNoop("Task history")), visible: () => bundledWorkflows && packages.supported() },
      { ...topic(trNoop("Planner history"), "extension-handoffs", trNoop("Export history…")), visible: () => bundledWorkflows && packages.supported() },
      { ...topic(trNoop("Executable metrics"), "extension-wasm", "WebAssembly Wasm"), visible: () => platform !== "windows" && packages.supported() },
      topic(trNoop("Package tools"), "extension-package-tools", trNoop("Import JSON…")),
      { ...topic(trNoop("Import…"), "catalog-import", trNoop("Open catalog file…")), visible: () => packages.supported() },
      { ...topic(trNoop("Developer tools"), "catalog-versions", trNoop("Compare extensions")), visible: () => packages.supported() },
      topic(trNoop("Extension profiles"), "extension-profiles", trNoop("Import profile or kit")),
      topic(trNoop("Package updates"), "extension-updates", trNoop("Postponed and skipped updates")),
      topic(trNoop("Troubleshoot extensions"), "extension-diagnostics", trNoop("Pause in this window")),
      topic(trNoop("Publishers"), "extension-publishers", trNoop("Publisher registry")),
      topic(trNoop("Sources"), "extension-sources", trNoop("Local test repository")),
      topic(trNoop("Extension catalog"), "extension-catalog"),
      { ...topic(trNoop("For developers"), "catalog-versions", trNoop("API versions")), visible: () => packages.supported() },
      { ...topic(trNoop("Features and versions"), "catalog-versions"), visible: () => packages.supported() },
      topic(trNoop("Activity breakdown"), "extension-packages", trNoop("Activity example")),
      topic(trNoop("Activity groups"), "extension-packages", trNoop("Groups example")),
      topic(trNoop("Session widgets"), "extension-packages",
        widgetExamples.flatMap(({ manifest, widget }) => [manifest.id, widget.title]).join(" ")),
      topic(trNoop("Saved Activity snapshot"), "extension-packages"),
      topic(trNoop("Providers"), "provider-adapters"),
      topic(trNoop("Provider adapters"), "provider-adapters", trNoop("Plugins and integrations")),
      { ...topic(trNoop("Local providers"), "local-providers", "Python .py"), visible: () => inTauri() },
      { ...topic(trNoop("Add provider…"), "local-providers"), visible: () => inTauri() },
      { ...topic(trNoop("Connect local console…"), "local-providers"), visible: () => inTauri() && platform === "linux" },
      topic(trNoop("Agent order in New session"), "launcher-order", trNoop("Customize order")),
      topic(trNoop("Card order in Plan & agents"), "plan-order", trNoop("Customize order")),
      ...providerAdapters.map(p => ({ ...topic(p.label, p.id, [p.id, ...p.capabilities].join(" ")), secondary: true })),
      ...extensionCatalog.map(entry => ({ ...topic(entry.title, "catalog-" + entry.id, entry.id), secondary: true })),
      ...extensionIds.map(id => topic(extensions[id].label, id, id + " " + featureContract(id).slot)),
      ...optionIds.map(id => topic(extensionOptions[id].label, id))],
  },
  { group: workspace, id: "sessions", label: trNoop("Sessions"), icon: "rows-3", component: SessionsSection, topics: [
    topic(trNoop("Expand the collapsed session list on hover"), "session-list"),
    topic(trNoop("Hide projects without active sessions"), "session-list"),
    topic(trNoop("Show account labels on session cards"), "account-marks"),
    topic(trNoop("Account marks"), "account-marks", trNoop("Emoji when set")),
    topic(trNoop("Child sessions and subagents"), "children"),
    topic(trNoop("Start new child sessions as compact rows"), "children"),
    topic(trNoop("Show completed subagents"), "children"),
    topic(trNoop("Questions and notifications"), "questions"),
    topic(trNoop("Send child questions to the parent session"), "questions"),
    topic(trNoop("Notify about optional questions"), "questions", trNoop("Notifications")),
  ] },
  { group: workspace, id: "worktrees", label: trNoop("Worktrees"), icon: "folder-git-2", component: WorktreesSection, refresh: refreshWorktrees, topics: [
    topic(trNoop("Enable automatic worktree cleanup"), undefined, trNoop("Git working folders")),
    topic(trNoop("Minimum inactivity for periodic cleanup")),
  ] },
  { group: workspace, id: "processes", label: trNoop("Processes"), icon: "activity", component: ProcessesSection, topics: [
    topic(trNoop("Enable Processes tab")), topic(trNoop("Refresh intervals"), "timings", trNoop("Background process count")),
  ] },
  { group: workspace, id: "mobile", label: trNoop("Mobile connection"), icon: "smartphone", component: MobileSection, topics: [
    topic(trNoop("Workspace"), undefined, trNoop("Relay computer invitation code")),
    topic(trNoop("Phones"), "phones", trNoop("Pair a phone")),
    topic(trNoop("Phone notifications"), "phone-notifications"),
  ] },
  { group: agents, id: "agents", label: trNoop("Agents"), icon: "sparkles", component: AgentsSection, topics: [
    topic("Qwen Code"), topic("Google Antigravity", undefined, "agy"), topic("Hermes Agent"),
  ] },
  ...workspaceSettings.map(settings => ({ group: agents, ...settings })),
  { group: agents, id: "claude-gateway", label: trNoop("Claude Code backend"), icon: "plug", component: ClaudeGatewaySection, topics: [
    topic(trNoop("Enable OmniRoute test sessions")), topic(trNoop("Exact Codex model ID")), topic(trNoop("Loopback port")),
  ] },
  { group: automation, id: "approvals", label: trNoop("Automatic approvals"), icon: "shield-check", component: ApprovalsSection, topics: [
    topic(trNoop("Automatically approve tool requests (dangerous)"), undefined, trNoop("Permissions")),
    topic(trNoop("Categories"), "approval-categories"),
    ...(platform === "windows" || !inTauri() ? [] : [topic(trNoop("Child sessions"), "child-sessions", trNoop("Startup trust"))]),
    topic(trNoop("Approval journal"), "approval-journal"),
  ] },
  { group: automation, id: "recovery", label: trNoop("Automatic recovery"), icon: "rotate-ccw", component: RecoverySection, refresh: refreshRecovery, topics: [
    topic(trNoop("Recover automatically after temporary failures"), undefined, trNoop("Retry delays")),
    topic(trNoop("Temporary rate limit")), topic(trNoop("Session usage limit")), topic(trNoop("Connection / timeout")),
  ] },
  { group: automation, id: "priority", label: trNoop("Account priority"), icon: "list-ordered", component: PrioritySection, refresh: refreshRecovery, topics: [
    topic(trNoop("Launch order and switching at usage limits"), "account-order", trNoop("Use account priority")), topic(trNoop("Agent change")), topic(trNoop("Switch on limit")),
  ] },
  ...messengers.map(m => m.settings),
  { group: system, id: "files", label: trNoop("Storage"), icon: "hard-drive", component: FilesSection, topics: [
    topic(trNoop("Analytics"), "analytics", trNoop("Purge local history…")),
    topic(trNoop("Daily aggregate retention"), "analytics"),
    topic(trNoop("Token usage"), "token-usage", trNoop("Tokens detail budget retention")),
    topic(trNoop("Collect token usage by profile and session"), "token-usage"),
    topic(trNoop("Detail retention"), "token-usage"),
    topic(trNoop("Detail budget"), "token-usage"),
    topic(trNoop("Downloaded files"), "downloads", trNoop("Cache size cleanup")),
    topic(trNoop("Automatic media downloads"), "downloads"),
    topic(trNoop("Keep copies"), "downloads"), topic(trNoop("Maximum size"), "downloads"),
  ] },
  { group: system, id: "service", label: trNoop("Background service"), icon: "power", component: ServiceSection, topics: [
    topic(trNoop("Migration report…"), "migration"),
    ...(platform === "windows" ? [
      topic(trNoop("Windows integration"), "windows-integration", trNoop("Windows notifications")),
      topic(trNoop("Repair folder ownership…"), "windows-integration"),
      topic(trNoop("Connect at startup…"), "windows-integration"),
      topic(trNoop("Start Zerus at login"), undefined, trNoop("Startup")),
    ] : []),
  ] },
  { group: system, id: "updates", label: trNoop("Updates"), icon: "download", component: UpdatesSection, refresh: refreshUpdates, topics: [
    topic(trNoop("Latest release")), topic(trNoop("Check for updates automatically"), "update-checks"),
    topic(trNoop("Release channel"), "update-checks", "Dev Nightly Stable"),
  ] },
  { group: system, id: "about", label: trNoop("About"), icon: "info", component: AboutSection, refresh: refreshAbout, topics: [
    topic(trNoop("Version"), undefined, "hgs CLI"), topic(trNoop("Open Zerus repository on GitHub")),
  ] },
];

export const available = () => SECTIONS.filter(s => !s.visible || s.visible());

export function resolveSection(requested: string | null): SectionId {
  if (requested === "analytics") return "files";
  if (requested === "antigravity") return "agents";
  const destination = SECTIONS.find(s => s.id === requested);
  if (destination?.visible && extensionsReady() && !destination.visible()) return "extensions";
  return destination?.id ?? "appearance";
}

const params = new URLSearchParams(typeof location === "undefined" ? "" : location.search);
export const [section, setSection] = createSignal<SectionId>(resolveSection(params.get("section") === "priority" ? null : params.get("section")), { equals: false });

export let settingsDestination = 0;
let requestedReview: string | undefined;
export function takeRequestedReview() {
  const anchor = requestedReview;
  requestedReview = undefined;
  return anchor;
}
export function openSettings(id: SectionId = section(), anchor?: string) {
  requestedReview = id === "extensions" ? anchor : undefined;
  if (id === "priority") { openPriority({ from: "settings" }); return; }
  settingsDestination++;
  setSection(resolveSection(id));
  setPage("settings");
}
