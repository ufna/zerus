import { tr, trNoop } from "../i18n";

export function permissionSource(permission: string) {
  switch (permission) {
    case "overview.attention.read/1": return trNoop("Count sessions needing attention");
    case "overview.active.read/1": return trNoop("Count active sessions");
    case "overview.all.read/1": return trNoop("Count all sessions");
    case "overview.offline.read/1": return trNoop("Count sessions without current data");
    case "sessions.view.render/1": return trNoop("Show background sessions");
    case "session.progress.render/1": return trNoop("Show plan progress");
    case "session.subagents.render/1": return trNoop("Show subagent activity");
    case "activity.breakdown.render/1": return trNoop("Show Activity breakdown");
    case "activity.groups.render/1": return trNoop("Show Activity groups");
    case "activity.counts.render/1": return trNoop("Show counts and percentages from the selected session’s loaded Activity");
    case "teams.progress.render/1": return trNoop("Show progress for the selected team phase");
    case "board.tasks.render/1": return trNoop("Show a local task board");
    case "board.assigned.render/1": return trNoop("Show board tasks linked to this conversation");
    default: return trNoop("Unknown permission");
  }
}

export function permissionLabel(permission: string) {
  return tr(permissionSource(permission));
}
