/// <reference types="vitest/config" />
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, type Plugin } from "vite";
import solid from "vite-plugin-solid";

// Only the qualification build substitutes the shell's workflow entry points.
// Resolve them before loading any store, CSS or lazy screen in either product.
function withoutWorkflows(): Plugin {
  const src = fileURLToPath(new URL("./src", import.meta.url));
  const contributions = new Set([
    "extensions/taskWorkspace", "extensions/agentTeams", "extensions/workspaceStreams",
    "extensions/agentTeamAccess", "store/taskAssignment", "ui/sessions/ActivityTasks",
    "ui/sessions/SessionTaskImpact", "ui/screens/ExtensionBoardLink", "ui/screens/TeamHandoff",
    "ui/screens/settings/Teams", "ui/components/TaskMessageInputsDialog",
  ].map(path => resolve(src, path)));
  return {
    name: "zerus-without-workflows",
    apply: "build",
    enforce: "pre",
    config: () => ({ define: { "import.meta.env.ZERUS_BUNDLED_WORKFLOWS": JSON.stringify("0") } }),
    resolveId(source, importer) {
      if (!importer || !source.startsWith(".")) return;
      const path = resolve(dirname(importer), source);
      if (path === resolve(src, "workflowBridge")) return "\0zerus:no-workflow-bridge";
      if (contributions.has(path)) return resolve(src, "extensions/noWorkflows.ts");
    },
    load(id) {
      if (id === "\0zerus:no-workflow-bridge") return "export {}";
    },
    generateBundle() {
      this.emitFile({ type: "asset", fileName: ".zerus-unbundled", source: "qualification\n" });
    },
  };
}

// A cross-origin isolated page gets precise timers (performance.now), which
// the frame-pacing measurement needs; tauri.conf.json sets the same headers on
// the app's own protocol for release builds.
const ISOLATION = { "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp" };

// The Tauri CLI starts this dev server (tauri.conf.json devUrl) and loads the
// built `dist` in release builds. A fixed port lets `tauri dev` find it.
export default defineConfig({
  base: "./",
  // Vitest has no HMR client. Its Windows runner cannot load Solid's
  // virtual /@solid-refresh module as a drive-qualified file URL.
  plugins: [
    solid({ hot: process.env.VITEST !== "true" }),
    process.env.ZERUS_BUNDLED_WORKFLOWS === "0" && withoutWorkflows(),
  ],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: { ignored: ["**/src-tauri/**", "**/core/**", "**/core-stub/**"] },
    headers: ISOLATION,
  },
  preview: { headers: ISOLATION },
  build: {
    // WebKitGTK 2.4x and WKWebView on macOS 14 are the oldest engines.
    target: "safari16",
    outDir: "dist",
    emptyOutDir: true,
    rolldownOptions: {
      output: {
        // Solid must initialize before the stores that create signals at import time.
        strictExecutionOrder: true,
        // Split shared startup code without pulling lazy screens into the entry.
        // Rolldown measures the limit before minification.
        codeSplitting: {
          groups: [{ name: "shared", tags: ["$initial"], minShareCount: 2, maxSize: 800_000 }],
        },
      },
    },
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
