import type { Account } from "../../types";

/** Profile IDs, including native defaults, are local to one computer. Only
 * the shared Accounts identity can establish that a login is the same. */
export function moveProfiles(groups: readonly Account[], source: string, account: string, agent: string, destination: string) {
  const choices = groups.flatMap(group => {
    const same = group.key.startsWith("account:") && group.members.some(m =>
      m.host === source && m.provider === agent && m.id === account && m.state !== "signed-out");
    return group.members.filter(m => m.host === destination && m.provider === agent).map(profile => ({
      profile, same, distinct: group.members.filter(m => m.host === destination && m.provider === agent).length > 1,
      disabled: !profile.online || !profile.installed || !profile.auth_revision || profile.state === "signed-out",
    }));
  });
  return choices.sort((a, b) => Number(a.disabled) - Number(b.disabled) || Number(b.same) - Number(a.same)
    || Number(b.profile.is_default) - Number(a.profile.is_default) || a.profile.label.localeCompare(b.profile.label));
}
