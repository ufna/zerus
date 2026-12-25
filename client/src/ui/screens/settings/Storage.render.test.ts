// @vitest-environment happy-dom
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { FilesSection } from "./Files";
import { setExtensionEnabled } from "../../../extensions/registry";
import { settingsReady } from "../../../store/settings";
import type { Status } from "../../usage/report";

let dispose: () => void;
afterEach(async () => {
  dispose();
  await Promise.resolve();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

const status: Status = {
  epoch: "a",
  daily: true,
  enabled: true,
  days: 14,
  retention: 90,
  mib: 64,
  entries: 31,
  bytes: 6400,
  now: 1,
};

function mount(previousTab = false) {
  type Query = { from: string; through: string; selection: string };
  let query: Query;
  let changed: (event: { payload: { refresh: boolean } }) => void;
  let local: { epoch: string; reads: number; enabled: boolean; retention_days: number } | null = null;
  const refresh = vi.fn((args: Query) => {
    query = previousTab ? { ...args, selection: "*" } : args;
    return { ...query, busy: true };
  });
  const policy = vi.fn(async (_request: { action: string }) => status);
  vi.stubGlobal("__TAURI_EVENT_PLUGIN_INTERNALS__", { unregisterListener: () => {} });
  vi.stubGlobal("__TAURI_INTERNALS__", {
    transformCallback(callback: typeof changed) {
      changed = callback;
      return 1;
    },
    async invoke(name: string, args: Query & { request: { action: string } }) {
      if (name === "plugin:event|listen") return 1;
      if (name === "files_usage") return { folder: "/example", limit: 0, bytes: 0, files: 0, error: null };
      if (name === "token_usage") return JSON.stringify(await policy(args.request));
      if (name === "analytics_refresh") return refresh(args);
      if (name === "analytics_view") return { ...query, busy: false, local, can_change_local: !!local };
    },
  });
  const root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => createComponent(FilesSection, {}), root);
  const number = (group: string) => root.querySelector<HTMLInputElement>(`[data-setting=${group}] input[type=number]`)!;
  const summary = (epoch: string, days = 90) => {
    previousTab = false;
    local = { epoch, reads: (local?.reads ?? 0) + 1, enabled: true, retention_days: days };
    changed({ payload: { refresh: false } });
  };
  return {
    summary,
    refresh,
    policy,
    detail: () => number("token-usage"),
    daily: number("analytics"),
    card: root.querySelector<HTMLElement>("[data-setting=token-usage]")!,
  };
}

it("keeps local collection and token history controls active with every report hidden", async () => {
  await settingsReady;
  const ids = ["analytics.tokens", "analytics.activity", "analytics.reliability", "analytics.voice"] as const;
  for (const id of ids) await setExtensionEnabled(id, false);
  const { daily, detail, policy, refresh, summary } = mount();
  try {
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());
    summary("a");
    await vi.waitFor(() => expect(daily.value).toBe("90"));
    expect(daily.disabled).toBe(false);
    expect(detail().disabled).toBe(false);
    expect(detail().value).toBe("14");
    expect(policy).toHaveBeenCalledOnce();
  } finally {
    for (const id of ids) await setExtensionEnabled(id, true);
  }
});

it("keeps the original form, focus and unsaved input when the matching daily summary arrives", async () => {
  const { card, detail, daily, policy, refresh, summary } = mount();
  const field = detail();
  expect(field.disabled).toBe(true);
  expect(field.value).toBe("");
  await vi.waitFor(() => {
    expect(refresh).toHaveBeenCalledOnce();
    expect(field.disabled).toBe(false);
  });
  field.focus();
  field.value = "7";
  field.dispatchEvent(new Event("input", { bubbles: true }));
  summary("a");
  await vi.waitFor(() => expect(daily.value).toBe("90"));
  expect(card.isConnected).toBe(true);
  expect(detail()).toBe(field);
  expect(document.activeElement).toBe(field);
  expect(field.value).toBe("7");
  expect(policy).toHaveBeenCalledOnce();
});

it.each(["a", "b"])(
  "reconciles an in-flight detail read with summary %s without showing stale values",
  async (epoch) => {
    const { detail, daily, policy, refresh, summary } = mount();
    const field = detail();
    let resolve!: (s: Status) => void;
    policy.mockImplementationOnce(
      () =>
        new Promise<Status>((done) => {
          resolve = done;
        }),
    );
    policy.mockImplementationOnce(async () => {
      expect(field.value).toBe("");
      expect(field.disabled).toBe(true);
      return { ...status, epoch, days: 7 };
    });
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());
    summary(epoch);
    await vi.waitFor(() => expect(daily.value).toBe("90"));
    resolve(status);
    await vi.waitFor(() => expect(field.disabled).toBe(false));
    expect(detail()).toBe(field);
    expect(field.value).toBe(epoch === "a" ? "14" : "7");
    expect(policy.mock.calls.map(([r]) => r.action)).toEqual(epoch === "a" ? ["status"] : ["status", "status"]);
  },
);

it("keeps the form in place with collection off and allows reviewing a clear of retained data", async () => {
  const { card, detail, policy } = mount();
  const field = detail();
  policy.mockResolvedValueOnce({ ...status, daily: false });
  await vi.waitFor(() => expect(card.querySelector(".set-group-head [role=status]")).toBeTruthy());
  expect(detail()).toBe(field);
  expect(field.disabled).toBe(true);
  expect(card.querySelector<HTMLButtonElement>(".set-actions .primary")!.disabled).toBe(true);
  expect(card.querySelector<HTMLButtonElement>(".set-actions .danger")!.disabled).toBe(false);
  expect(policy).toHaveBeenCalledOnce();
});

it("waits for the previous Analytics query to finish before enabling local controls", async () => {
  const { daily, policy, refresh, summary } = mount(true);
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());
  summary("previous", 60);
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(2));
  expect(daily.disabled).toBe(true);
  expect(daily.value).toBe("");
  summary("a");
  await vi.waitFor(() => expect(daily.value).toBe("90"));
  expect(daily.disabled).toBe(false);
  expect(policy).toHaveBeenCalledOnce();
});

it("keeps the last values on failure and never repeats a confirmed clear during recovery", async () => {
  const { card, detail, daily, policy, refresh, summary } = mount();
  const field = detail();
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());
  summary("a");
  await vi.waitFor(() => expect(daily.value).toBe("90"));
  policy.mockRejectedValueOnce(new Error("delivery unknown"));
  const clear = card.querySelector<HTMLButtonElement>(".set-actions .danger")!;
  clear.click();
  await vi.waitFor(() => expect(card.querySelector("dialog[open]")).toBeTruthy());
  card.querySelector<HTMLButtonElement>("dialog .danger")!.click();
  await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(2));
  expect(clear.disabled).toBe(true);
  expect(field.disabled).toBe(true);
  expect(field.value).toBe("14");
  policy.mockResolvedValueOnce({ ...status, epoch: "b", entries: 0 });
  summary("b");
  await vi.waitFor(() => expect(field.disabled).toBe(false));
  expect(clear.disabled).toBe(true);
  expect(detail()).toBe(field);
  expect(policy.mock.calls.map(([r]) => r.action)).toEqual(["status", "clear", "status"]);
});

it.each([64, 16 * 1024])("preserves %i MiB and submits a reviewed GiB budget on a capable CLI", async (mib) => {
  const { card, policy } = mount();
  policy.mockResolvedValueOnce({ ...status, mib, max_mib: 128 * 1024 });
  const field = card.querySelector<HTMLInputElement>('[aria-label="Detail budget"]')!;
  await vi.waitFor(() => expect(field.value).toBe(String(mib / 1024)));
  expect(field.max).toBe("128");
  expect(card.textContent).toContain("GiB");
  const apply = card.querySelector<HTMLButtonElement>(".set-actions .primary")!;
  expect(apply.disabled).toBe(true);
  for (const n of ["129", "0", "128"]) {
    field.value = n;
    field.dispatchEvent(new Event("input", { bubbles: true }));
    expect(apply.disabled).toBe(n !== "128");
  }
  apply.click();
  await vi.waitFor(() => expect(card.querySelector("dialog[open]")?.textContent).toContain("128 GiB"));
  card.querySelector<HTMLButtonElement>("dialog .danger")!.click();
  await vi.waitFor(() => expect(policy).toHaveBeenCalledWith({
    action: "configure", epoch: "a", enabled: true, days: 14, mib: 128 * 1024, confirm: true,
  }));
});
