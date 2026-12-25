import type { Account } from "../types";
import { providerPresentations } from "./providerPresentation";
import { launcherOf, launcherVisible, type LauncherId } from "./providerVisibility";

// A dialog keeps one snapshot. A settings change elsewhere cannot change
// the account behind an open form or its already admitted submission.
export function hiddenLaunchers(): ReadonlySet<LauncherId> {
  const hidden = new Set<LauncherId>();
  for (const { id } of providerPresentations) if (!launcherVisible(id)) hidden.add(id);
  if (!launcherVisible("grok")) hidden.add("grok");
  return hidden;
}

// The native host already decided eligibility. Keep grouping and order,
// including unfamiliar providers from a newer computer.
export function visibleGroups(groups: Account[], hidden: ReadonlySet<LauncherId>): Account[] {
  if (!hidden.size) return groups;
  let changed = false;
  const filtered: Account[] = [];
  for (const group of groups) {
    const members = group.members.filter(profile => {
      const id = launcherOf(profile.provider, profile.id);
      return !id || !hidden.has(id);
    });
    if (members.length === group.members.length) filtered.push(group);
    else {
      changed = true;
      if (members.length) filtered.push({ ...group, members });
    }
  }
  return changed ? filtered : groups;
}
