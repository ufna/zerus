// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { afterEach, expect, it, vi } from "vitest";
import * as i18n from "../i18n";
import { readExtensionKit } from "./extensionKits";
import { packages, type PackagePreview } from "./packages";
import { packageReference } from "./profilePackages";
import studio from "./examples/profiles/studio.json";
import studioKit from "./examples/profiles/studio-kit.json";
import messageMix from "./examples/message-mix-widget.json";
import outcomes from "./examples/tool-outcomes-widget.json";

// The shared examples ship in the canonical field order used by extension-contract.
function preview(text: string): PackagePreview {
  const manifest = JSON.parse(text);
  return { manifest, digest: createHash("sha256").update(JSON.stringify(manifest)).digest("hex") };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("discovers widget examples without a bundled listing or automatic native preview", async () => {
  const check = vi.spyOn(packages, "preview");
  const { widgetExamples, extensionCatalog } = await import("./extensionCatalog");
  for (const sample of [messageMix, outcomes]) {
    expect(widgetExamples).toContainEqual({ manifest: sample, widget: sample.contributes[0].widget });
    expect(extensionCatalog.some(entry => entry.id === sample.id)).toBe(false);
  }
  expect(check).not.toHaveBeenCalled();
});

it("lists the kit first and searches offline without a package subscription, preview or mutation", async () => {
  const use = vi.spyOn(packages, "use");
  const read = vi.spyOn(packages, "snapshot");
  const verify = vi.spyOn(packages, "preview");
  const change = vi.spyOn(packages, "change");
  const { extensionCatalog, catalogFields } = await import("./extensionCatalog");
  expect(extensionCatalog.map(e => e.id)).toEqual([
    "studio-kit", "studio.fleet-review", "studio.background", "studio.inspector", "studio.activity", "studio.groups",
    "kiln.batch-watch", "kiln.fleet-pulse", "kiln.shift-handoff",
  ]);
  expect(extensionCatalog[0].kind).toBe("kit");
  expect(extensionCatalog.slice(1).every(entry => entry.kind === "package")).toBe(true);
  for (const entry of extensionCatalog) expect(catalogFields(entry)).toContain(entry.id);
  for (const spy of [use, read, verify, change]) expect(spy).not.toHaveBeenCalled();
});

it("indexes both languages and the member contributions without mixing in unrelated packages", async () => {
  const { extensionCatalog, catalogFields } = await import("./extensionCatalog");
  const localized = (source: string) => "Перевод " + source;
  vi.spyOn(i18n, "tr").mockImplementation(localized);
  const kit = extensionCatalog[0];
  const kitFields = catalogFields(kit);
  for (const entry of extensionCatalog) {
    const fields = catalogFields(entry);
    expect(fields).toEqual(expect.arrayContaining([entry.title, entry.description]));
    if (entry.kind === "package" && entry.official) {
      expect(fields).not.toContain(localized(entry.title));
    } else {
      expect(fields).toEqual(expect.arrayContaining([localized(entry.title), localized(entry.description)]));
    }
    if (entry.kind === "kit") continue;
    const { manifest } = entry;
    expect(fields).toEqual(expect.arrayContaining([
      manifest.id, manifest.version, ...manifest.permissions, ...manifest.contributes.flatMap(c => [c.id, c.query]),
    ]));
    if (studio.packages.some(p => p.id === entry.id)) expect(kitFields).toEqual(expect.arrayContaining(fields));
    else expect(kitFields).not.toContain(entry.id);
  }
  expect(kitFields).toEqual(expect.arrayContaining(["subagents", "errors", "PostToolUseFailure"]));
  expect(kitFields).not.toContain("overview.offline/1");
});

it("pins the content of all shipped manifests and previews only the selected entry", async () => {
  const { extensionCatalog, verifyCatalogPackage } = await import("./extensionCatalog");
  const invoke = vi.fn(async (command: string, args: { text: string }) => {
    expect(command).toBe("extension_package_preview");
    return preview(args.text);
  });
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  for (const entry of extensionCatalog) {
    if (entry.kind !== "package") continue;
    invoke.mockClear();
    const text = JSON.stringify(entry.manifest);
    const item = preview(text);
    expect(entry.reference).toEqual(packageReference(item));
    expect(entry.id).toBe(item.manifest.id);
    expect(await verifyCatalogPackage(entry)).toEqual({ text, item });
    expect(invoke).toHaveBeenCalledOnce();
    expect(invoke.mock.calls[0][1]).toEqual({ text });
  }
});

it("checks the shipped kit against its profile and each standalone package in pin order", async () => {
  const { extensionCatalog } = await import("./extensionCatalog");
  const [kit, ...entries] = extensionCatalog;
  if (kit.kind !== "kit") throw new Error("Missing kit");
  expect(JSON.parse(kit.text)).toEqual(studioKit);
  vi.spyOn(packages, "preview").mockImplementation(async raw => preview(raw));
  const checked = await readExtensionKit(kit.text);
  expect(checked.profile).toEqual(studio);
  expect(kit.references).toEqual(checked.profile.packages);
  expect([...checked.items.keys()]).toEqual(kit.references.map(ref => ref.id));
  for (const ref of kit.references) {
    const member = entries.find(entry => entry.id === ref.id);
    expect(member).toMatchObject({ kind: "package", reference: ref, manifest: checked.items.get(ref.id)!.item.manifest });
  }
});

it("refuses substituted entries and any native identity, version, digest or permission drift", async () => {
  const { extensionCatalog, verifyCatalogPackage } = await import("./extensionCatalog");
  const entry = extensionCatalog.find(e => e.id === "studio.inspector");
  if (entry?.kind !== "package") throw new Error("Missing package");
  const { manifest, reference } = entry;
  const validate = vi.spyOn(packages, "preview");
  await expect(verifyCatalogPackage({ ...entry, id: "another.id" })).rejects.toThrow();
  expect(validate).not.toHaveBeenCalled();
  for (const patch of [
    { digest: "a".repeat(64) }, { manifest: { ...manifest, id: "another.id" } },
    { manifest: { ...manifest, version: "0.2.0" } },
    { manifest: { ...manifest, permissions: [...manifest.permissions].reverse() } },
  ]) {
    validate.mockResolvedValueOnce({ manifest, digest: reference.digest, ...patch });
    await expect(verifyCatalogPackage(entry)).rejects.toThrow();
  }
  validate.mockRejectedValueOnce("incompatible");
  await expect(verifyCatalogPackage(entry)).rejects.toBe("incompatible");
});
