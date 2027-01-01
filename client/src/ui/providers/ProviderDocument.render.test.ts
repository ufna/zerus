// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { tr, translateWithCatalog } from "../../i18n";
import russian from "../../i18n.ru.json";
import { ProviderSurface } from "./ProviderSurface";
import { retireProvider } from "./provider";

const provider = "cedar.notes";
const token = "1".repeat(32);
const binding = { provider, surface: "page", selection: null } as const;
const dispose: Array<() => void> = [];
afterEach(() => {
  for (const stop of dispose.splice(0)) stop();
  document.body.replaceChildren();
  clearMocks();
  retireProvider(provider);
  vi.useRealTimers();
});

async function mount(maxBytes = 65_536, tab = false, translate = tr) {
  vi.useFakeTimers();
  const action = { id: "import", label: "Import notes", input: "Source text", document: { maxBytes } };
  const view = { title: "Notes", revision: 1, rows: [], actions: [action] };
  const calls = vi.fn().mockResolvedValueOnce({ token, view });
  mockIPC(calls);
  let current = true;
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderSurface, {
    binding: tab ? { provider, surface: "tab", selection: "2".repeat(32) } : binding,
    current: () => current, follow: () => true, tr: translate,
  }), root);
  dispose.push(stop);
  await vi.advanceTimersByTimeAsync(1);
  const picker = () => root.querySelector<HTMLInputElement>("input[type=file]")!;
  const select = (file: File, change = true) => {
    Object.defineProperty(picker(), "files", { configurable: true, value: [file] });
    if (change) picker().dispatchEvent(new Event("change", { bubbles: true }));
  };
  const send = () => root.querySelector<HTMLButtonElement>("button[type=submit]");
  const cancel = () => [...root.querySelectorAll("button")].find(button => button.textContent === translate("Cancel"))!.click();
  return { root, view, calls, select, send, cancel, retire: () => { current = false; } };
}

it("reviews a bounded literal preview locally and sends only the pinned text on explicit confirmation", async () => {
  const { root, calls, select, send, view } = await mount();
  const value = " \t\r\n<img src=x>" + "🌊".repeat(600) + "конец\n ";
  const file = new File([value], "private-name.txt");
  const read = vi.spyOn(file, "arrayBuffer");
  expect(send()).toBeNull();
  expect(root.textContent).toContain("Import notes");
  expect(root.textContent).toContain("Source text");
  select(file);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(calls).toHaveBeenCalledTimes(1);
  expect(root.querySelector("img")).toBeNull();
  expect(root.querySelector("pre")?.textContent).toBe([...value].slice(0, 512).join(""));
  expect(root.querySelector("[role=status]")?.textContent).toContain(String(file.size));
  expect(send()?.textContent).toBe("Send full text to cedar.notes");
  expect(root.querySelector("form[data-provider-dirty]")).toBeTruthy();
  calls.mockRejectedValueOnce(new Error("reply lost")).mockResolvedValueOnce({ status: "applied" })
    .mockResolvedValueOnce({ token: "2".repeat(32), view });
  const approve = send()!;
  approve.click();
  approve.click();
  await vi.advanceTimersByTimeAsync(1);
  expect(read).toHaveBeenCalledTimes(1);
  expect(root.querySelector("pre")).toBeNull();
  expect(root.querySelector("[role=alert]")?.textContent).toContain("unknown");
  root.querySelector<HTMLButtonElement>("[role=alert] button")!.click();
  await vi.advanceTimersByTimeAsync(1);
  expect(calls.mock.calls).toEqual([
    { op: "view", ...binding },
    { op: "command", ...binding, token, id: "import", value, documentMax: 65_536 },
    { op: "outcome", ...binding, token },
    { op: "view", ...binding },
  ].map(request => ["provider_views", { request }]));
  expect(send()).toBeNull();
});

it("keeps the original offer while a file chooser is open across a poll", async () => {
  const { root, calls, select, send } = await mount();
  const choose = root.querySelector<HTMLButtonElement>(".provider-document button")!;
  choose.click();
  expect(document.activeElement).toBe(choose);
  await vi.advanceTimersByTimeAsync(5_001);
  expect(calls).toHaveBeenCalledTimes(1);
  select(new File(["notes"], "note.txt"));
  await vi.advanceTimersByTimeAsync(1);
  expect(send()).toBeTruthy();
  expect(calls).toHaveBeenCalledTimes(1);
});

it("rejects oversized files before reading and fails closed on malformed, changed or unreadable files", async () => {
  const { root, calls, select, send } = await mount(8);
  for (const text of ["", "🌊🌊a"]) {
    const file = new File([text], "test");
    const read = vi.spyOn(file, "arrayBuffer");
    select(file);
    expect(read).not.toHaveBeenCalled();
    expect(root.querySelector("[role=alert]")?.textContent).toContain("byte limit");
  }
  const changed = new File(["ab"], "test");
  vi.spyOn(changed, "arrayBuffer").mockResolvedValue(new ArrayBuffer(3));
  const unreadable = new File(["a"], "test");
  vi.spyOn(unreadable, "arrayBuffer").mockRejectedValue(new Error("/private/path"));
  for (const file of [changed, unreadable, new File([new Uint8Array([0xc3, 0x28])], "test"),
    new File([new Uint8Array([0xef, 0xbb, 0xbf, 65])], "test"), new File(["a\u202eb"], "test")]) {
    select(file);
    await vi.advanceTimersByTimeAsync(1);
    expect(root.querySelector("[role=alert]")).toBeTruthy();
    expect(root.textContent).not.toContain("/private/path");
    expect(send()).toBeNull();
  }
  expect(calls).toHaveBeenCalledTimes(1);
});

it("discards interrupted and out-of-order reads, cleared drafts and replaced file selections", async () => {
  const { root, calls, select, send, cancel } = await mount(8);
  let finish!: (buffer: ArrayBuffer) => void;
  const slow = new File(["old"], "test");
  vi.spyOn(slow, "arrayBuffer").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  select(slow);
  await vi.advanceTimersByTimeAsync(5_001);
  expect(send()).toBeNull();
  select(new File(["new"], "test"));
  finish(new TextEncoder().encode("old").buffer);
  await vi.advanceTimersByTimeAsync(1);
  expect(root.querySelector("pre")?.textContent).toBe("new");
  const previous = send()!;
  select(new File(["now"], "test"));
  await vi.advanceTimersByTimeAsync(1);
  root.querySelector("form")!.append(previous);
  previous.click();
  previous.remove();
  expect(root.querySelector("pre")?.textContent).toBe("now");
  select(new File(["now"], "test"), false);
  send()!.click();
  expect(root.querySelector("[role=alert]")).toBeTruthy();
  select(slow);
  cancel();
  finish(new TextEncoder().encode("old").buffer);
  await vi.advanceTimersByTimeAsync(1);
  expect(root.querySelector("pre, [data-provider-dirty]")).toBeNull();
  expect(calls).toHaveBeenCalledTimes(1);
});

it("ignores stale confirmations after a refresh, a changed offer or a retired installation", async () => {
  const { root, calls, select, send, view, retire } = await mount();
  select(new File(["first"], "test"));
  await vi.advanceTimersByTimeAsync(1);
  const old = root.querySelector("form")!;
  calls.mockResolvedValueOnce({ token: "2".repeat(32), view });
  root.querySelector<HTMLButtonElement>(".provider-refresh")!.click();
  await vi.advanceTimersByTimeAsync(1);
  expect(send()).toBeNull();
  root.append(old);
  old.requestSubmit();
  old.remove();
  select(new File(["second"], "test"));
  await vi.advanceTimersByTimeAsync(1);
  view.actions[0].document.maxBytes = 64;
  send()!.click();
  view.actions[0].document.maxBytes = 65_536;
  retire();
  send()!.click();
  expect(calls).toHaveBeenCalledTimes(2);
});

it("never displays a document picker for a session tab", async () => {
  const { root, calls } = await mount(8, true);
  expect(root.querySelector("input, form")).toBeNull();
  expect(root.textContent).toContain("Could not load");
  expect(calls).toHaveBeenCalledTimes(1);
});

it("keeps the recipient, keyboard preview and cancellation clear in Russian", async () => {
  const { root, calls, select, send, cancel } = await mount(4, false,
    (source, ...args) => translateWithCatalog(russian, "ru", source, ...args));
  const choose = root.querySelector<HTMLButtonElement>(".provider-document button")!;
  expect(choose.textContent).toBe("Выбрать файл…");
  select(new File([" \r\n\t"], "test"));
  await vi.advanceTimersByTimeAsync(1);
  const preview = root.querySelector<HTMLElement>("[role=region]")!;
  expect(preview.tabIndex).toBe(0);
  expect(document.getElementById(preview.getAttribute("aria-labelledby")!)?.textContent)
    .toBe("Предпросмотр перед отправкой");
  expect(send()?.textContent).toBe("Отправить весь текст модулю cedar.notes");
  expect(root.querySelector("[role=status]")?.textContent).toContain("4 / 4");
  cancel();
  expect(document.activeElement).toBe(choose);
  expect(send()).toBeNull();
  expect(calls).toHaveBeenCalledTimes(1);
});
