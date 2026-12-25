// @vitest-environment happy-dom
import { createRoot, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { settingsReady } from "../store/settings";
import * as ui from "../store/ui";
import { createAccountActions } from "./accountActions";
import { setExtensionOption } from "./options";
import { setExtensionEnabled } from "./registry";

it("retires open actions on selection changes, revocation and unmount", async () => {
  await settingsReady;
  const open = vi.spyOn(ui, "showProfileUsage").mockImplementation(() => {});
  const member = (host: string, id = "work") => ({
    key: host + "\u001f" + id, host, id, label: "Work", provider: "codex", machine: "Desk",
  });
  const [profile, select] = createSignal<ReturnType<typeof member>>();
  const { action, dispose } = createRoot(dispose => ({ action: createAccountActions(profile)[0], dispose }));
  try {
    expect(action()).toBeUndefined();
    select(member("", ""));
    expect(action()).toBeUndefined();
    select(member(""));
    const local = action()!;
    select(member("other"));
    local.open();
    const remote = action()!;
    await setExtensionOption("tokenShortcut", false);
    remote.open();
    await setExtensionOption("tokenShortcut", true);
    remote.open();
    const visible = action()!;
    await setExtensionEnabled("analytics.tokens", false);
    visible.open();
    await setExtensionEnabled("analytics.tokens", true);
    visible.open();
    expect(open).not.toHaveBeenCalled();
    const current = action()!;
    select({ ...member("other"), label: "Renamed" });
    expect(action()).toBe(current);
    current.open();
    expect(open).toHaveBeenCalledExactlyOnceWith({
      id: "work", host: "other", label: "Renamed", machine: "Desk", provider: "codex",
    });
    dispose();
    current.open();
    expect(open).toHaveBeenCalledTimes(1);
  } finally {
    dispose();
    open.mockRestore();
    await setExtensionEnabled("analytics.tokens", true);
    await setExtensionOption("tokenShortcut", true);
  }
});
