import { trNoop } from "../i18n";

// Review and search share these sources without importing the card renderer.
export const toolFailureLabel = trNoop("Tool failure rate");
export const toolFailureExplanation = trNoop("The rate counts failed tool calls among successful and failed calls in this window. It excludes starts and other events.");
export const toolFailureReplacement = trNoop("Applying this mode replaces the current groups with successful and failed tool calls.");
export const toolFailureCompatibility = trNoop("Clients without side panel API 1.3 cannot open the package list while a package or its rollback copy uses the tool failure rate.");
