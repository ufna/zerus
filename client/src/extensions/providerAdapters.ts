import { trNoop } from "../i18n";
import { supportsVersion, validApiVersion, type ApiVersion } from "./apiVersions";
import inventory from "./provider-adapters.json";
import { providerPresentation, providerPresentations } from "./providerPresentation";

// The host's registry test checks the shipped inventory. This view must be
// discoverable even offline, without probing credentials, processes or peers.
export const capabilities = {
  catalog: {
    label: trNoop("Model catalog"),
    hint: trNoop("Lists models and reasoning levels for the account or computer."),
  },
  defaults: {
    label: trNoop("Account defaults"),
    hint: trNoop("Reads the preferred model and reasoning level from the account settings."),
  },
  launch: {
    label: trNoop("Launch options"),
    hint: trNoop("Converts model and reasoning preferences to native launch options."),
  },
  history: {
    label: trNoop("Message history"),
    hint: trNoop("Recognizes public messages in the agent’s saved transcripts."),
  },
  acp: {
    label: trNoop("ACP protocol"),
    hint: trNoop("Recognizes the installed command dialect and selects the matching ACP transport."),
  },
  binding: {
    label: trNoop("Session binding"),
    hint: trNoop("Matches a saved session to its native provider identity."),
  },
};

type Capability = keyof typeof capabilities;
type Versions = Readonly<Partial<Record<Capability, ApiVersion>>>;
type ProviderContract = { slot: `provider.${Capability}`; required: ApiVersion; available: ApiVersion };
const nativeVersions = inventory.available satisfies Record<Capability, ApiVersion>;
const ordered = Object.keys(capabilities) as Capability[];

// Keep the launcher's identity independent of individual capabilities. A
// newer requirement remains inspectable but never appears in the admitted
// list. The Rust inventory test rejects unsupported registrations in CI.
export function providerContracts(requires: Versions, available: Versions = nativeVersions) {
  const contracts: ProviderContract[] = [];
  const admitted: Capability[] = [];
  for (const key of ordered) {
    if (!Object.hasOwn(requires, key) || !Object.hasOwn(available, key)) continue;
    const floor = requires[key], host = available[key];
    if (!validApiVersion(floor) || !validApiVersion(host)) continue;
    contracts.push({ slot: `provider.${key}`, required: { ...floor }, available: { ...host } });
    if (supportsVersion(host, floor)) admitted.push(key);
  }
  return { capabilities: admitted, contracts };
}

const order = (id: string) => {
  const index = providerPresentations.findIndex(entry => entry.id === id);
  return index < 0 ? providerPresentations.length : index;
};
export const providerAdapters = inventory.adapters.map(entry => {
  const agent = entry.id.slice("provider.".length);
  const presentation = providerPresentation(agent);
  // Grok is an ACP dialect accessed through a Cursor account profile.
  const grok = agent === "grok";
  return {
    id: entry.id, agent, kind: presentation?.kind,
    label: presentation?.label ?? (grok ? "Grok Build" : agent),
    launcher: grok ? "grok" as const : presentation?.id,
    accountProvider: grok ? "cursor" as const : presentation?.id,
    ...providerContracts(entry.requires),
  };
}).sort((a, b) => order(a.agent) - order(b.agent));

export type ProviderAdapter = (typeof providerAdapters)[number];
