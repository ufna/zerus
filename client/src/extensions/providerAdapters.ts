import { trNoop } from "../i18n";
import inventory from "./provider-adapters.json";
import { providerPresentation, providerPresentations } from "./providerPresentation";

// The host's registry test checks the shipped inventory. This view must be
// discoverable even offline, without probing credentials, processes or peers.
export const capabilities = {
  catalog: {
    label: trNoop("Model catalog"),
    hint: trNoop("Lists models and reasoning levels for the selected account."),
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

const order = (id: string) => {
  const index = providerPresentations.findIndex(entry => entry.id === id);
  return index < 0 ? providerPresentations.length : index;
};
export const providerAdapters = inventory.map(entry => {
  const agent = entry.id.slice("provider.".length);
  const presentation = providerPresentation(agent);
  // Grok is an ACP dialect accessed through a Cursor account profile.
  const grok = agent === "grok";
  return {
    id: entry.id, agent, kind: presentation?.kind,
    label: presentation?.label ?? (grok ? "Grok Build" : agent),
    launcher: grok ? "grok" as const : presentation?.id,
    accountProvider: grok ? "cursor" as const : presentation?.id,
    capabilities: entry.capabilities as (keyof typeof capabilities)[],
  };
}).sort((a, b) => order(a.agent) - order(b.agent));

export type ProviderAdapter = (typeof providerAdapters)[number];
