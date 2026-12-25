// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import * as registry from "../../extensions/registry";
import { settingsReady } from "../../store/settings";
import * as api from "./api";
import AnalyticsScreen from "./AnalyticsScreen";

const { imported, terminate, postMessage } = vi.hoisted(() => ({
  imported: vi.fn(), terminate: vi.fn(), postMessage: vi.fn(),
}));
vi.mock("./TokenUsage", async original => {
  imported();
  return original();
});
vi.mock("./usage.worker?worker", () => ({
  default: class {
    terminate = terminate;
    postMessage = postMessage;
  },
}));

it("keeps a disabled report unloaded, ignores stale profile links and stops a pending read when disabled", async () => {
  await settingsReady;
  await registry.setExtensionEnabled("analytics.tokens", false);
  const [ready, setReady] = createSignal(false);
  vi.spyOn(registry, "extensionsReady").mockImplementation(ready);
  let resolve!: (value: string) => void;
  const pending = new Promise<string>(done => { resolve = done; });
  const read = vi.spyOn(api, "report").mockReturnValue(pending);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(AnalyticsScreen, {
    profile: { id: "p", provider: "codex", label: "Example", machine: "Remote", host: "peer" },
  }), root);
  const tabs = () => [...root.querySelectorAll<HTMLButtonElement>(".tu-nav .tu-segment button")];
  const selected = () => tabs().find(el => el.getAttribute("aria-pressed") === "true")?.textContent;
  try {
    expect(tabs()).toHaveLength(0);
    setReady(true);
    expect(tabs().map(el => el.textContent)).toEqual(["Activity", "Reliability", "Voice"]);
    expect(selected()).toBe("Activity");
    expect(root.querySelector(".tu-scope")?.textContent).not.toContain("peer");
    tabs()[1].click();
    await registry.setExtensionEnabled("analytics.tokens", true);
    expect(selected()).toBe("Reliability");
    expect(tabs()[0].textContent).toBe("Tokens");
    expect(imported).not.toHaveBeenCalled();
    tabs()[0].click();
    await vi.waitFor(() => expect(read).toHaveBeenCalledOnce());
    expect(read.mock.calls[0][0]).toBe("");
    await registry.setExtensionEnabled("analytics.tokens", false);
    expect(selected()).toBe("Activity");
    expect(terminate).toHaveBeenCalledOnce();
    resolve("late");
    await pending;
    expect(postMessage).not.toHaveBeenCalled();
    expect(root.querySelector(".tu-initial")).toBeNull();
  } finally {
    stop();
    root.remove();
    vi.restoreAllMocks();
    await registry.setExtensionEnabled("analytics.tokens", true);
  }
});
