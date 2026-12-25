// @vitest-environment happy-dom
import { createHash } from "node:crypto";
import { afterEach, expect, it, vi } from "vitest";
import groups from "./examples/activity-groups.json";
import background from "./examples/background.json";
import { MAX_CATALOG_BYTES, readCatalogFile, withdrawalMatches, withdrawalState } from "./catalogFile";
import type { PackageManifest, PackagePreview, PackageSnapshot } from "./packages";
import { packageReference } from "./profilePackages";

function preview(id: string, version: string, sample = groups as PackageManifest): PackagePreview {
  const manifest = { ...sample, id, version };
  return { manifest, digest: createHash("sha256").update(JSON.stringify(manifest)).digest("hex") };
}
function pin({ manifest, digest }: PackagePreview) {
  return { id: manifest.id, version: manifest.version, digest };
}
const item = preview("orbit.events", "2.0.0");
const mixed = preview("orbit.work", "0.1.0", background as PackageManifest);
const previous = preview("orbit.events", "1.0.0");
const withdrawn = [pin(previous), pin(preview("orbit.events", "0.9.0"))];
const catalog = {
  schema: 1, kind: "zerus-extension-catalog", namespace: "orbit", packages: [item, mixed], withdrawn,
};
const publicKey = "ab12".repeat(16);
const signed = JSON.stringify({ schema: 1, kind: "zerus-signed-catalog", catalog, signature: "c".repeat(128) }, null, 2);

function setup() {
  const invoke = vi.fn().mockResolvedValue(catalog);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  return invoke;
}
afterEach(() => vi.unstubAllGlobals());

it("forwards the original file once, keeps native digests and returns manifest-only writer input", async () => {
  const invoke = setup();
  const raw = JSON.stringify(catalog, null, 2);
  expect(invoke).not.toHaveBeenCalled();
  const result = await readCatalogFile(raw);
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual(["extension_catalog_preview", { text: raw }]);
  expect(result).toEqual({
    namespace: "orbit", withdrawn,
    packages: [item, mixed].map(pkg => ({
      text: JSON.stringify(pkg.manifest), item: pkg, reference: packageReference(pkg),
    })),
  });
  for (const entry of result.packages) {
    expect(createHash("sha256").update(entry.text).digest("hex")).toBe(entry.reference.digest);
  }
  const withdrawalsOnly = { ...catalog, packages: [] };
  invoke.mockResolvedValueOnce(withdrawalsOnly);
  expect((await readCatalogFile(JSON.stringify(withdrawalsOnly))).packages).toEqual([]);
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("uses the supplied key only for native verification, sharing the exact input for rechecks without changing pins", async () => {
  const invoke = setup();
  const verified = await readCatalogFile(signed, publicKey);
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual([
    "extension_signed_catalog_preview", { text: signed, publicKey },
  ]);
  expect(verified.publisherKey).toBe(publicKey);
  const proof = verified.packages[0].proof;
  expect(proof).toStrictEqual({ text: signed, publicKey });
  expect(verified.packages[1].proof).toBe(proof);
  expect(Object.isFrozen(proof)).toBe(true);
  expect(verified.withdrawn).toEqual(withdrawn.map(ref => ({ ...ref, publisherKey: publicKey })));
  const plain = await readCatalogFile(JSON.stringify(catalog));
  expect(plain).not.toHaveProperty("publisherKey");
  expect(plain.withdrawn[0]).not.toHaveProperty("publisherKey");
  for (const [i, listing] of plain.packages.entries()) {
    expect(listing).not.toHaveProperty("proof");
    expect(verified.packages[i]).toStrictEqual({ ...listing, proof });
  }
});

it("rejects malformed or empty supplied keys and excessive signed files before IPC, never falling back to plain mode", async () => {
  const invoke = setup();
  for (const key of ["", " ", publicKey + " ", publicKey.slice(1), publicKey.toUpperCase(), "z".repeat(64), null, 1]) {
    await expect(readCatalogFile(signed, key as string)).rejects.toThrow("Invalid extension catalog");
  }
  await expect(readCatalogFile("é".repeat(MAX_CATALOG_BYTES / 2 + 1), publicKey)).rejects.toThrow();
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockRejectedValueOnce(new Error("untrusted response text"));
  await expect(readCatalogFile(signed, publicKey)).rejects.toThrow("Invalid extension catalog");
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke.mock.calls[0][0]).toBe("extension_signed_catalog_preview");
  await readCatalogFile(signed.padEnd(MAX_CATALOG_BYTES), publicKey);
  expect(invoke.mock.calls[1][0]).toBe("extension_signed_catalog_preview");
});

it("never trusts publisher fields or proofs supplied by the catalog projection itself", async () => {
  const invoke = setup();
  for (const raw of [
    { ...catalog, publisherKey: publicKey },
    { ...catalog, packages: [{ ...item, proof: { text: signed, publicKey } }] },
    { ...catalog, withdrawn: [{ ...withdrawn[0], publisherKey: publicKey }] },
    { ...catalog, packages: [{ ...item, manifest: { ...item.manifest, publisherKey: publicKey } }] },
  ]) {
    invoke.mockResolvedValueOnce(raw).mockResolvedValueOnce(raw);
    await expect(readCatalogFile(JSON.stringify(raw))).rejects.toThrow("Invalid extension catalog");
    await expect(readCatalogFile(signed, publicKey)).rejects.toThrow("Invalid extension catalog");
  }
});

it("bounds UTF-8 before IPC, lets native reject duplicate spellings and hides untrusted errors", async () => {
  const invoke = setup();
  expect(MAX_CATALOG_BYTES).toBe(256 << 10);
  const exact = JSON.stringify(catalog).padEnd(MAX_CATALOG_BYTES);
  for (const input of [exact + " ", "é".repeat(MAX_CATALOG_BYTES / 2) + "a"]) {
    await expect(readCatalogFile(input)).rejects.toThrow();
  }
  expect(invoke).not.toHaveBeenCalled();
  await readCatalogFile(exact);
  const duplicate = '{"namespace":"secret","\\u006eamespace":"orbit"}';
  invoke.mockRejectedValueOnce(new Error("secret"));
  await expect(readCatalogFile(duplicate)).rejects.toThrow("Invalid extension catalog");
  expect(invoke.mock.calls[1][1]).toEqual({ text: duplicate });
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("accepts the bounds including multiple withdrawals of one ID, and rejects larger responses", async () => {
  const invoke = setup();
  const namespace = "a".repeat(40);
  const packages = Array.from({ length: 17 }, (_, i) => preview(namespace + ".pkg" + i, "2.0.0"));
  const old = Array.from({ length: 33 }, (_, i) => pin(preview(namespace + ".pkg0", "1.0." + i)));
  const atLimit = { ...catalog, namespace, packages: packages.slice(0, 16), withdrawn: old.slice(0, 32) };
  invoke.mockResolvedValueOnce(atLimit);
  const file = await readCatalogFile("{}");
  expect(file.packages).toHaveLength(16);
  expect(file.withdrawn).toEqual(atLimit.withdrawn);
  for (const over of [{ ...atLimit, packages }, { ...atLimit, withdrawn: old }]) {
    invoke.mockResolvedValueOnce(over);
    await expect(readCatalogFile("{}")).rejects.toThrow();
  }
});

it("rejects foreign, reserved or ambiguous identities before offering a listing", async () => {
  const invoke = setup();
  const bad = async (data: unknown) => {
    invoke.mockResolvedValueOnce(data);
    await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
  };
  for (const data of [
    null, [], {}, { ...catalog, schema: 2 }, { ...catalog, kind: "zerus.extension-kit" },
    { ...catalog, url: "https://example.invalid" }, { ...catalog, withdrawn: null },
    { ...catalog, packages: "invalid" }, { ...catalog, packages: [], withdrawn: [] },
    { ...catalog, packages: [item, previous] }, { ...catalog, withdrawn: [pin(item)] },
    { ...catalog, withdrawn: [{ ...pin(item), digest: previous.digest }] },
    { ...catalog, withdrawn: [withdrawn[0], { ...withdrawn[0], digest: withdrawn[1].digest }] },
    { ...catalog, withdrawn: [{ ...withdrawn[0], digest: item.digest }] },
    { ...catalog, packages: [item, { ...mixed, digest: item.digest }] },
    { ...catalog, withdrawn: [withdrawn[0], { ...withdrawn[1], digest: previous.digest }] },
  ]) await bad(data);
  for (const namespace of ["", "studio", "zerus", "bad.name", "A", "1a", "a-", "a".repeat(41)]) {
    await bad({ ...catalog, namespace, packages: [preview(namespace + ".pkg", "0.1.0")], withdrawn: [] });
  }
  for (const fields of [
    ...["orb.events", "orbital.events", "orbit.", "orbit.A", "orbit..id", "orbit.a-", "orbit", null].map(id => ({ id })),
    ...["1.2", "1.02.3", "1.2.3-beta", "4294967296.0.0", "1.2.3 ", null].map(version => ({ version })),
  ]) {
    await bad({ ...catalog, packages: [{ ...item, manifest: { ...item.manifest, ...fields } }] });
    await bad({ ...catalog, withdrawn: [{ ...withdrawn[0], ...fields }] });
  }
  for (const digest of ["A".repeat(64), "z".repeat(64), "b".repeat(63), "a".repeat(65), 1]) {
    await bad({ ...catalog, packages: [{ ...item, digest }] });
    await bad({ ...catalog, withdrawn: [{ ...withdrawn[0], digest }] });
  }
});

it("does not forward free text, scripts or unexpected capabilities to the package writer", async () => {
  const invoke = setup();
  const manifest = item.manifest;
  const contribution = manifest.contributes[0];
  for (const data of [
    { ...catalog, withdrawn: [{ ...withdrawn[0], note: "custom" }] },
    { ...catalog, packages: [{ ...item, enabled: true }] },
    ...[
      { url: "https://example.invalid" }, { description: "custom" }, { script: "custom" },
      { requires: { ...manifest.requires, command: "custom" } }, { permissions: ["sessions.view.render/1"] },
      { requires: { extensions: 1, features: [...manifest.requires.features, "custom/1"] } },
      ...[
        { script: "custom" }, { id: "Free text" }, { query: "unknown/1" }, { scope: "all" },
        { rules: { ...groups.contributes[0].rules, url: "file:custom" } },
      ].map(patch => ({ contributes: [{ ...contribution, ...patch }] })),
    ].map(fields => ({ ...catalog, packages: [{ ...item, manifest: { ...manifest, ...fields } }] })),
  ]) {
    invoke.mockResolvedValueOnce(data);
    await expect(readCatalogFile("{}")).rejects.toThrow("Invalid extension catalog");
  }
});

it("matches only exact installed or rollback pins regardless of enabled state, without IPC", () => {
  const invoke = setup();
  const snapshot: PackageSnapshot = {
    revision: 1, packages: [{ ...item, previous, enabled: false, source: "local" }],
  };
  expect(withdrawalState(pin(item), undefined)).toBe("unknown");
  expect(withdrawalState(pin(item), { revision: 0, packages: [] })).toBe("absent");
  expect(withdrawalState(pin(item), snapshot)).toBe("current");
  expect(withdrawalState(pin(previous), snapshot)).toBe("previous");
  expect(withdrawalState(withdrawn[1], snapshot)).toBe("absent");
  for (const ref of [pin(item), pin(previous)]) {
    for (const changed of [{ id: "orbit.other" }, { version: "2.0.1" }, { digest: mixed.digest }]) {
      expect(withdrawalState({ ...ref, ...changed }, snapshot)).toBe("absent");
    }
  }
  expect(invoke).not.toHaveBeenCalled();
});

it("requires the same publisher binding on withdrawals for both installed and rollback copies", async () => {
  setup();
  const verified = await readCatalogFile(signed, publicKey);
  const ref = verified.withdrawn[0];
  const unbound = { ...item, previous, enabled: true, source: "local" as const };
  const pinned = { ...unbound, publisherKey: publicKey };
  const current = { ...pinned, ...previous, previous: null };
  const snapshot = { revision: 1, packages: [pinned] };
  const live = { revision: 2, packages: [current] };
  expect(withdrawalMatches(ref, current)).toBe(true);
  expect(withdrawalMatches(ref, previous, pinned.publisherKey)).toBe(true);
  expect(withdrawalState(ref, live)).toBe("current");
  expect(withdrawalState(ref, snapshot)).toBe("previous");
  for (const other of [pin(previous), { ...ref, publisherKey: "0".repeat(64) }]) {
    expect(withdrawalMatches(other, current)).toBe(false);
    expect(withdrawalMatches(other, previous, pinned.publisherKey)).toBe(false);
    expect(withdrawalState(other, live)).toBe("absent");
    expect(withdrawalState(other, snapshot)).toBe("absent");
  }
  expect(withdrawalState(ref, { revision: 3, packages: [unbound] })).toBe("absent");
  expect(withdrawalState(pin(previous), { revision: 3, packages: [unbound] })).toBe("previous");
});
