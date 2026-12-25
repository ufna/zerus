// @vitest-environment happy-dom
import { render } from "solid-js/web";
import { createComponent, createSignal } from "solid-js";
import { expect, it, vi } from "vitest";
import { setExtensionEnabled } from "../../extensions/registry";
import { settingsReady } from "../../store/settings";
import { taskItem } from "../screens/tasks-ui";
import { ActivityTaskLink, ActivityTasks, dispatchedTask, TaskSession } from "./ActivityTasks";
import type { Session } from "./types";

const f = vi.hoisted(() => ({ open: vi.fn(), resolve: vi.fn(), notify: vi.fn(), list: vi.fn() }));
vi.mock("../../store/actions", () => ({ notify: f.notify }));
vi.mock("../../bridge", () => ({ resolveTaskReference: f.resolve }));
vi.mock("../../store/taskNavigation", () => ({ openTask: f.open, linkBoard: () => () => true }));
vi.mock("../../store/taskContext", () => ({ taskProject: () => ({ id: "p", name: "sample" }) }));
vi.mock("../../store/tasks", () => ({ tasks: { project: () => "p", error: () => "", tasks: () => { f.list(); return rows(); } } }));

const [rows, setRows] = createSignal<ReturnType<typeof taskItem>[]>([]);
it("links each active executor by stable host and identity and withdraws finished work", async () => {
  const agent = { computer: "", runId: "r", name: "codex/example" } as Session;
  const [session, setSession] = createSignal<Session | undefined>(agent);
  const card = (uuid: string, host: string, id: string, stage = "active") => taskItem({
    stage, uuid, id: "T-" + uuid, title: uuid, session: { host, session_id: id, session: agent.name },
  });
  setRows([card("local1", "", "run_id:r"), card("local2", "", "run_id:r"),
    card("other1", "other", "run_id:r"), card("other2", "", ""), card("other3", "", "run_id:old")]);
  const host = document.createElement("div");
  document.body.append(host);
  const dispose = render(() => createComponent(TaskSession.Provider, {
    value: session,
    get children() { return [
      createComponent(ActivityTasks, {}),
      createComponent(ActivityTaskLink, { body: "[Zerus task sample/T-abc123]\nDescription" }),
      createComponent(ActivityTaskLink, { body: "[Zerus task other/T-abc123]\nDescription" }),
    ]; },
  }), host);
  try {
    expect(host.querySelectorAll("button")).toHaveLength(3);
    host.querySelector<HTMLButtonElement>("nav button")!.click();
    expect(f.open).toHaveBeenCalledWith("p", "local1");
    setRows([card("local1", "", "run_id:r", "done")]);
    expect(host.querySelector("nav")).toBeNull();
    f.resolve.mockResolvedValueOnce("confirmed");
    host.querySelector("button")!.click();
    await Promise.resolve();
    expect(f.resolve).toHaveBeenCalledWith("p", "sample/T-abc123");
    expect(f.open).toHaveBeenCalledWith("p", "confirmed");
    setSession(undefined);
    expect(host.querySelector("button")).toBeNull();
    expect(dispatchedTask("An example [Zerus task sample/T-abc123]")).toBeUndefined();
    expect(dispatchedTask("[Zerus task sample/T-abc123 cancelled]")).toBeUndefined();
  } finally { dispose(); host.remove(); }
});

it("drops the Activity projection and retires a click across disable, re-enable and row reuse", async () => {
  await settingsReady;
  const enable = (on: boolean) => setExtensionEnabled("activity.task-links", on);
  await enable(false);
  vi.clearAllMocks();
  const agent = { key: "session", computer: "", runId: "r", name: "codex/example" } as Session;
  const [body, setBody] = createSignal("[Zerus task sample/T-abc123]\nDescription");
  const message = vi.fn(body);
  const active = taskItem({
    stage: "active", uuid: "task", id: "T-abc123", title: "Work", session: { host: "", session_id: "run_id:r", session: agent.name },
  });
  setRows([active]);
  const host = document.body.appendChild(document.createElement("div"));
  const dispose = render(() => createComponent(TaskSession.Provider, {
    value: () => agent,
    get children() { return [
      createComponent(ActivityTasks, {}),
      createComponent(ActivityTaskLink, { get body() { return message(); } }),
    ]; },
  }), host);
  const dispatch = () => host.querySelector<HTMLButtonElement>('button[title^="sample/"]')!;
  try {
    expect(host.querySelector("button")).toBeNull();
    expect(f.list).not.toHaveBeenCalled();
    expect(message).not.toHaveBeenCalled();
    await enable(true);
    expect(host.querySelectorAll("button")).toHaveLength(2);
    expect(f.resolve).not.toHaveBeenCalled();
    let finish!: (uuid: string) => void;
    f.resolve.mockReturnValueOnce(new Promise<string>(resolve => { finish = resolve; }));
    dispatch().click();
    dispatch().click();
    expect(f.resolve).toHaveBeenCalledOnce();
    await enable(false);
    expect(host.querySelector("button")).toBeNull();
    f.list.mockClear(); message.mockClear();
    setRows([{ ...active, title: "Revised" }]);
    setBody("[Zerus task sample/T-abc123]\nUpdated");
    expect(f.list).not.toHaveBeenCalled();
    expect(message).not.toHaveBeenCalled();
    await enable(true);
    expect(host.querySelector("nav")?.textContent).toContain("Revised");
    finish("old");
    await Promise.resolve();
    expect(f.open).not.toHaveBeenCalled();
    let fail!: (error: Error) => void;
    f.resolve.mockReturnValueOnce(new Promise((_, reject) => { fail = reject; }));
    dispatch().click();
    setBody("[Zerus task sample/T-def123]\nNew link");
    fail(new Error("stale"));
    await Promise.resolve();
    expect(f.notify).not.toHaveBeenCalled();
    f.resolve.mockResolvedValueOnce("current");
    dispatch().click();
    await Promise.resolve();
    expect(f.resolve).toHaveBeenLastCalledWith("p", "sample/T-def123");
    expect(f.open).toHaveBeenCalledExactlyOnceWith("p", "current");
  } finally {
    dispose(); host.remove();
    await enable(true);
  }
});
