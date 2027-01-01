import { relative } from "node:path";
import { build } from "vite";
import { expect, it } from "vitest";

it("bundles the production provider surface without application stores or bundled workflows", async () => {
  // Library mode preserves the real component entry. Inspect all emitted
  // chunks, including lazy imports, without writing the desktop's dist.
  const result = await build({
    logLevel: "error",
    build: {
      write: false, emptyOutDir: false,
      lib: { entry: "src/ui/providers/ProviderSurface.tsx", formats: ["es"] },
    },
  });
  const chunks = [result].flat().flatMap(output => {
    if (!("output" in output)) throw new Error("Unexpected watch build");
    return output.output.filter(file => file.type === "chunk");
  });
  expect(chunks.some(chunk => chunk.isEntry && chunk.exports.includes("ProviderSurface"))).toBe(true);
  const modules = new Set<string>();
  for (const chunk of chunks) {
    for (const link of [...chunk.imports, ...chunk.dynamicImports])
      expect(chunks.some(other => other.fileName === link), link).toBe(true);
    for (const id of Object.keys(chunk.modules)) {
      if (id.startsWith("\0")) continue;
      const path = relative(process.cwd(), id).replaceAll("\\", "/");
      if (path.startsWith("node_modules/solid-js/") || path.startsWith("node_modules/@tauri-apps/api/")) continue;
      modules.add(path);
    }
  }
  expect(modules).toEqual(new Set([
    "src/ui/providers/ProviderSurface.tsx", "src/ui/providers/ProviderView.tsx",
    "src/ui/providers/ProviderGraph.tsx", "src/ui/providers/ProviderDocument.tsx",
    "src/ui/providers/provider-document.css",
    "src/ui/providers/provider.ts", "src/ui/providers/view.ts",
    "src/ui/lib/TextField.tsx", "src/ui/lib/text-edit.ts", "src/ui/styles/provider-views.css",
  ]));
}, 30_000);
