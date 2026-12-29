import { tr } from "../i18n";
import { extensionEnabled, type ExtensionFor } from "./registry";
import { setSetting, settingsAvailable, text } from "../store/settings";
import { providerPresentations } from "./providerPresentation";
import { packageCards, type PackagePart } from "./inspectorSlots";
import type { LauncherId } from "./providerVisibility";

export type LayoutKind = "launchers" | "plan";

// The queue stays outside the ordered list. Main and Subagents are
// always available. Package positions are fixed host slots, never IDs
// supplied by a manifest.
const builtinCards = {
  // Keep the original position and switch in saved layouts and portable profiles.
  loops: { label: () => tr("Scheduled tasks"), icon: "clock", owner: "session.claude-loops" },
  main: { label: () => tr("Main agent"), icon: "bot", owner: null },
  goal: { label: () => tr("Goal"), icon: "circle-dot", owner: "session.goal" },
  plan: { label: () => tr("Tasks"), icon: "list-todo", owner: "session.plan" },
  agents: { label: () => tr("Subagents"), icon: "users", owner: null },
} as const satisfies Record<string, { label(): string; icon: string; owner: ExtensionFor<"session.inspector"> | null }>;
export const planCards = { ...builtinCards, ...packageCards };
export type PlanPart = keyof typeof planCards;
export const isPackagePart = (id: PlanPart): id is PackagePart => Object.hasOwn(packageCards, id);
export function planCardVisible(id: keyof typeof builtinCards) {
  const owner = planCards[id].owner;
  return owner === null || extensionEnabled(owner);
}

// The editor needs a starting list. An untouched New session picker keeps
// the native account ordering, even if it interleaves multiple providers.
export const defaultLaunchers: readonly LauncherId[] = Object.freeze([
  ...providerPresentations.map(entry => entry.id), "grok" as const,
]);
export const builtinPlan = Object.freeze(Object.keys(builtinCards) as (keyof typeof builtinCards)[]);
export const defaultPlan: readonly PlanPart[] = Object.freeze(Object.keys(planCards) as PlanPart[]);

const maxBytes = 512;
const bounded = (value: string) => value.length <= maxBytes && new TextEncoder().encode(value).length <= maxBytes;

// Only reorder the host's fixed, complete inventory. Visibility, package
// contributions and account identities cannot be expressed in this format.
function layout<Id extends string>(key: string, inventory: readonly Id[], previous: readonly (readonly Id[])[] = []) {
  function snapshot(input: unknown): readonly Id[] | undefined {
    if (!Array.isArray(input) || input.length !== inventory.length) return undefined;
    const ids = [...input];
    return inventory.every(id => ids.includes(id)) ? Object.freeze(ids) : undefined;
  }
  function decode(value: string) {
    try {
      const data = JSON.parse(value);
      if (data?.version !== 1 || Object.keys(data).length !== 2 || !Array.isArray(data.order)) return undefined;
      // Upgrade only a complete historical inventory. Missing current
      // positions get appended in host order without rewriting storage.
      for (const prior of previous) {
        if (data.order.length === prior.length && prior.every(id => data.order.includes(id))) {
          return snapshot([...data.order, ...inventory.filter(id => !prior.includes(id))]);
        }
      }
      return snapshot(data.order);
    } catch { /* An unsupported or damaged preference uses the original view. */ }
    return undefined;
  }
  // Keep one immutable result per layout, even when many rows read it.
  let last: string | undefined, current: readonly Id[] | undefined;
  function read() {
    if (!settingsAvailable()) return undefined;
    const value = text(key);
    if (value === last) return current;
    if (!value || !bounded(value)) return undefined;
    last = value;
    current = decode(value);
    return current;
  }
  async function save(ids: readonly Id[] | undefined): Promise<boolean> {
    if (!settingsAvailable()) return false;
    const order = snapshot(ids);
    if (ids !== undefined && !order) return false;
    const value = order ? JSON.stringify({ version: 1, order }) : "";
    if (!bounded(value)) return false;
    try { return await setSetting(key, value); }
    catch { return false; }
  }
  return { read, save };
}

const launchers = layout("client/launcherOrder", defaultLaunchers);
const plan = layout<PlanPart>("client/planOrder", defaultPlan, [
  builtinPlan,
  [...builtinPlan, "package-progress", "package-subagents"],
  [...builtinPlan, "package-progress", "package-subagents", "package-activity"],
]);
export const launcherOrder = launchers.read;
export const planOrder = (): readonly PlanPart[] => plan.read() ?? defaultPlan;
export const saveLauncherOrder = launchers.save;
export const savePlanOrder = plan.save;
