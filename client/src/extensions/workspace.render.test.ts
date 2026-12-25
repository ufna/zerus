// @vitest-environment happy-dom
import { createComponent, createRoot, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import * as visibility from "../store/visibility";
import { ModelServersScreen } from "../ui/screens/ModelServers";
import { Rail } from "../ui/components/Rail";
import { modelServers } from "../store/modelServers";
import { page, setPage } from "../store/ui";
import { settingsReady } from "../store/settings";
import { setExtensionEnabled } from "./registry";
import { workspacePages } from "./workspace";

it("keeps discovery out of the rail, hides disabled routes and rechecks on activation", async () => {
  await settingsReady;
  const [available, setAvailable] = createSignal(false);
  const read = vi.spyOn(modelServers, "refreshList").mockResolvedValue();
  vi.spyOn(modelServers, "available").mockImplementation(available);
  vi.spyOn(modelServers, "listed").mockReturnValue(true);
  const root = document.body.appendChild(document.createElement("div"));
  const button = () => root.querySelector<HTMLButtonElement>('[aria-label="Model servers"]');
  const rail = render(() => createComponent(Rail, {}), root);
  expect(read).not.toHaveBeenCalled();
  await setExtensionEnabled("workspace.model-servers", false);
  const stop = createRoot(dispose => {
    for (const contribution of workspacePages) contribution.mount();
    return dispose;
  });
  try {
    setPage("modelservers");
    expect(page()).toBe("sessions");
    expect(read).not.toHaveBeenCalled();
    await setExtensionEnabled("workspace.model-servers", true);
    expect(read).toHaveBeenCalledOnce();
    expect(button()).toBeNull();
    setAvailable(true);
    button()!.click();
    expect(page()).toBe("modelservers");
    setAvailable(false);
    expect(page()).toBe("sessions");
    setAvailable(true);
    button()!.click();
    await setExtensionEnabled("workspace.model-servers", false);
    expect(button()).toBeNull();
    expect(page()).toBe("sessions");
    await setExtensionEnabled("workspace.model-servers", true);
    expect(read).toHaveBeenCalledTimes(2);
    expect(button()).toBeTruthy();
    expect(page()).toBe("sessions");
  } finally {
    stop();
    rail();
    root.remove();
    setPage("sessions");
    vi.restoreAllMocks();
    await setExtensionEnabled("workspace.model-servers", true);
  }
});

it("releases the status subscription while the page is hidden and when it closes", () => {
  const [hidden, hide] = createSignal(true);
  vi.spyOn(visibility, "pageHidden").mockImplementation(hidden);
  const release = vi.fn();
  const acquire = vi.spyOn(modelServers, "watchStatus").mockReturnValue(release);
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ModelServersScreen, {}), root);
  try {
    expect(acquire).not.toHaveBeenCalled();
    hide(false);
    expect(acquire).toHaveBeenCalledOnce();
    hide(true);
    expect(release).toHaveBeenCalledOnce();
    hide(false);
    expect(acquire).toHaveBeenCalledTimes(2);
  } finally {
    stop();
    root.remove();
    vi.restoreAllMocks();
  }
  expect(release).toHaveBeenCalledTimes(2);
});
