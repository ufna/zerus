// @vitest-environment happy-dom
import { createComponent, createRoot } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import * as bridge from "../bridge";
import { ProviderPage } from "../ui/providers/ProviderScreen";
import { providerRegistry } from "./localProviders";
import { localProviders, providerWorkspace } from "./providerWorkspace";

const ipc = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", async original => ({ ...await original<object>(), invoke: ipc.invoke }));

it("classifies active installations before revealing any provider and never polls for session groups", async () => {
  const first = { id: "org.focus", name: "Focus queue", enabled: true, digest: "a".repeat(64), generation: "1".repeat(32) };
  const other = { ...first, id: "org.other", digest: "b".repeat(64), generation: "2".repeat(32) };
  const startup = ["provider_views", { request: { op: "list" } }];
  const inventory = ["local_provider", { request: { op: "list" } }];
  const page = ["provider_views", { request: { op: "view", provider: first.id, surface: "page", selection: null } }];
  let release!: () => void;
  const desktop = vi.spyOn(bridge, "inTauri").mockReturnValue(true);
  ipc.invoke.mockResolvedValueOnce({ providers: [first.id, other.id] })
    .mockReturnValueOnce(new Promise(resolve => {
      release = () => resolve({ available: true, providers: [first, other] });
    })).mockResolvedValueOnce({ token: "1".repeat(32), view: { title: "Focus", revision: 1, rows: [], actions: [] } });
  const stop = createRoot(dispose => { providerWorkspace.mount(); return dispose; });
  const root = document.body.appendChild(document.createElement("section"));
  const unmount = render(() => createComponent(ProviderPage, {}), root);
  try {
    await vi.waitFor(() => expect(ipc.invoke.mock.calls).toEqual([startup, inventory]));
    expect(localProviders()).toEqual([]);
    // Opening the manager while discovery is pending shares the same read.
    const reading = providerRegistry.refresh();
    release();
    await reading;
    await vi.waitFor(() => expect(root.querySelector("h3")?.textContent).toBe("Focus"));
    expect(root.querySelector("header")?.textContent).toContain("cannot read your conversations");
    const choices = [...root.querySelectorAll(".provider-picker button")];
    expect(choices.map(button => button.querySelector("bdi")?.textContent)).toEqual([first.name, other.name]);
    expect(choices.map(button => button.querySelector("small")?.textContent)).toEqual([first.id, other.id]);
    expect(ipc.invoke.mock.calls).toEqual([startup, inventory, page]);
  } finally {
    unmount();
    root.remove();
    stop();
    desktop.mockRestore();
  }
});
