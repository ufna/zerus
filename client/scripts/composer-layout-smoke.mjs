#!/usr/bin/env node
// Exercise the real CSS chunks in a private WebKitGTK window.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";

process.chdir(fileURLToPath(new URL("../", import.meta.url)));
const entry = "scripts/composer-layout-smoke.html";
const outDir = await mkdtemp(join(tmpdir(), "zerus-composer-"));
const config = {
  build: { outDir, rolldownOptions: { input: entry } },
  preview: { host: "127.0.0.1", port: 0, strictPort: false },
  logLevel: "error",
};
let server;
try {
  await build(config);
  server = await preview(config);
  const child = spawn("python3", ["scripts/menu-smoke.py", "--title", "Zerus composer layout",
    "--url", new URL(entry, server.resolvedUrls.local[0]).href], { stdio: "inherit" });
  const [code] = await once(child, "exit");
  process.exitCode = code ?? 1;
} finally {
  await server?.close();
  await rm(outDir, { recursive: true, force: true });
}
