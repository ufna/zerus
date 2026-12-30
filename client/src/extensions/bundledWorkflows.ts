// This build setting is supplied only by the Vite qualification plugin.
// Developer servers and distribution builds use the complete application.
export const bundledWorkflows = import.meta.env.ZERUS_BUNDLED_WORKFLOWS !== "0";
