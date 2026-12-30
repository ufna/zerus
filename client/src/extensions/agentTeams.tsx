import { lazy, onCleanup, onMount, Show, type JSX } from "solid-js";
import { tr, trNoop } from "../i18n";
import { onCommand } from "../store/shortcuts";
import { teams } from "../store/teams";
import { LazyBoundary } from "../ui/lazy-boundary";
import { lazyView } from "../ui/lazy-view";
import type { Session } from "../ui/sessions/types";
import { navigationTeamFor, watchTeamNavigation } from "../ui/teams/lead-navigation";
import { rowIdentity } from "../ui/teams/session-binding";
import { AGENT_TEAMS_ID } from "./registry";
import { agentTeamsAvailable as available } from "./agentTeamAccess";

// This module presents the native service's state. Opening a workspace,
// including its settings, never turns on the preview or creates a team.
const waitingTip = () => {
  const count = teams.waitingCount();
  return count > 0 ? tr("Waiting for you — %1", count) : tr("Waiting for you");
};

const TeamSettings = lazy(() => import("../ui/screens/settings/Teams").then(m => ({ default: m.TeamsSection })));
const NewTeam = lazy(() => import("../ui/teams/NewTeam").then(m => ({ default: m.NewTeamDialog })));
const TeamTab = lazyView(() => import("../ui/teams/TeamTab"), m => m.TeamTab, available);

// A team opened explicitly retains its pinned lead binding even beyond the
// automatic lookup's page bound. Do not select by name or by a stale session.
function leadTab(row: Session | undefined): { id: "team"; label: string; show: boolean; badge?: () => JSX.Element } {
  const tab = { id: "team" as const, label: tr("Team"), show: false };
  if (!row || !available()) return tab;
  const pinned = navigationTeamFor(row);
  const identity = rowIdentity(row);
  const found = pinned ? { state: "lead", team: pinned } : teams.teamOfSession(identity);
  const summary = found.team ? teams.listed().find(team => team.id === found.team) : undefined;
  const board = teams.team();
  const count = (board && board.bar.id === found.team && board.revision >= (summary?.revision ?? 0)
    ? board.bar.counts.lead_notices : summary?.lead_notices) ?? 0;
  return {
    ...tab, show: !!pinned || (!!identity.machine && found.state !== "none"),
    badge: () => count > 0 && <span class="tk-tabbadge" data-team-tab-notices title={tr("Unread updates from the lead")}>
      {Math.min(count, 200)}{count > 200 ? "+" : ""}
    </span>,
  };
}

export const agentTeams = {
  id: AGENT_TEAMS_ID,
  // Existing routes keep their own "off" and "unavailable" notices if the
  // service disappears while open. Only navigation entries require discovery.
  pages: [
    { id: "teams", screen: lazy(() => import("../ui/teams/TeamRowMenu").then(m => ({ default: m.TeamsListPage }))) },
    { id: "team", screen: lazy(() => import("../ui/teams/TeamPage").then(m => ({ default: m.TeamPage }))) },
    { id: "team-catalog", screen: lazy(() => import("../ui/teams/CatalogPage").then(m => ({ default: m.CatalogPage }))) },
    { id: "waiting", screen: lazy(() => import("../ui/screens/Waiting").then(m => ({ default: m.WaitingScreen }))) },
  ],
  rail: [
    { id: "teams", icon: "users", label: trNoop("Teams"), tip: trNoop("Teams"), visible: available },
    { id: "waiting", icon: "message-square", label: trNoop("Waiting"), tip: waitingTip, visible: available, badge: () => teams.waitingCount() },
  ],
  settings: {
    id: "teams", label: trNoop("Agent Teams"), icon: "users",
    component: () => <LazyBoundary><TeamSettings /></LazyBoundary>,
    topics: [{ label: trNoop("Agent Teams (preview)") }],
  },
  widths: [{
    page: "teams", label: trNoop("Team list width"), slider: trNoop("Default team list width"),
    full: trNoop("Full-width team list"), reset: trNoop("Reset to 1440 px"), visible: available,
  }],
  tabs: [{ id: "team", entry: leadTab, screen: TeamTab }],
  dialog: () => <Show when={available() && teams.newTeamOpen()}><LazyBoundary floating><NewTeam /></LazyBoundary></Show>,
  settingsOpened() { void teams.recheck(); },
  mount() {
    watchTeamNavigation();
    onMount(() => {
      void teams.probe();
      const visibility = () => { void teams.hidden(document.hidden).catch(() => {}); };
      document.addEventListener("visibilitychange", visibility);
      visibility();
      onCleanup(() => document.removeEventListener("visibilitychange", visibility));
      onCleanup(onCommand("team.new", () => { if (available()) void teams.openNewTeam(); }));
    });
  },
} as const;

export const teamWorkspaces = [agentTeams];
