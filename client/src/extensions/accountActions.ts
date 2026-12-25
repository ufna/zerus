import { createMemo, onCleanup, type Accessor } from "solid-js";
import type { UsageProfile } from "../store/ui";
import type { Profile } from "../types";
import { tokenUsage } from "../ui/usage/tokens";

// Only built-ins can supply an action. The button belongs to Accounts and the
// action receives a navigation target, without account settings or credentials.
interface AccountAction {
  icon: string;
  label(): string;
  enabled(): boolean;
  open(profile: UsageProfile): void;
}
const actions: readonly AccountAction[] = [tokenUsage.accountAction];
type Member = Pick<Profile, "key" | "id" | "host" | "provider" | "label" | "machine">;

export function createAccountActions(current: Accessor<Member | undefined>) {
  return actions.map(action => {
    // The catalog key binds host and profile ID. Keep focus across snapshots
    // of that member, but retire callbacks when the selection or grant changes.
    const target = createMemo(() => {
      if (!action.enabled()) return;
      const m = current();
      return m?.id ? { key: m.key, provider: m.provider } : undefined;
    }, undefined, { equals: (a, b) => a?.key === b?.key && a?.provider === b?.provider });
    return createMemo(() => {
      const selected = target();
      if (!selected) return;
      let active = true;
      onCleanup(() => { active = false; });
      return {
        icon: action.icon, label: action.label,
        open() {
          if (!active || !action.enabled()) return;
          const m = current();
          if (!m?.id || m.key !== selected.key || m.provider !== selected.provider) return;
          const { id, provider, label, machine, host } = m;
          action.open({ id, provider, label, machine, host });
        },
      };
    });
  });
}
