// @vitest-environment happy-dom
import { createComponent, createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";
import { tr } from "../../i18n";
import { ProviderView } from "./ProviderView";
import type { View } from "./view";

const page: View = {
  revision: 1, title: "Weather",
  rows: [{ label: "City", value: "<img src=x>" }],
  actions: [{ id: "refresh", label: "Refresh" }, { id: "find", label: "Search", input: "City name" }],
  graph: [
    { id: "forecast", label: "Forecast", after: ["city", "time"] },
    { id: "city", label: "City", after: [] },
    { id: "time", label: "Time", after: [] },
  ],
};

const dispose: Array<() => void> = [];
afterEach(() => {
  for (const stop of dispose.splice(0)) stop();
  document.body.replaceChildren();
});

function mount() {
  const [view, redraw] = createSignal(page);
  const [busy, setBusy] = createSignal(false);
  const command = vi.fn();
  const root = document.body.appendChild(document.createElement("div"));
  const stop = render(() => createComponent(ProviderView, {
    tr,
    get view() { return view(); },
    get busy() { return busy(); },
    command,
  }), root);
  dispose.push(stop);
  const input = root.querySelector("input")!;
  const enter = (value: string) => {
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const form = root.querySelector("form")!;
  return {
    root, redraw, setBusy, command, input, enter, form, stop,
    refresh: root.querySelector("button")!, search: form.querySelector("button")!,
  };
}

it("renders plain data, an accessible name and explicit numbered dependencies", () => {
  const { root, redraw } = mount();
  const heading = root.querySelector("article")!.getAttribute("aria-labelledby")!;
  expect(document.getElementById(heading)?.textContent).toBe("Weather");
  expect(root.querySelector("dd")?.textContent).toBe("<img src=x>");
  expect(root.querySelector("img")).toBeNull();
  const labels = (selector: string) => [...root.querySelectorAll(selector)].map(e => e.textContent);
  expect(labels("li strong")).toEqual(["1 City", "2 Time", "3 Forecast"]);
  expect(labels("li:last-child .provider-edge")).toEqual(["1 City", "2 Time"]);
  redraw({ ...page, revision: 2, graph: undefined, actions: [], rows: [] });
  expect(root.querySelector("article")).toBeNull();
  redraw({ title: "Another module", revision: 3, actions: [], rows: [] });
  expect(root.querySelector("h3")?.textContent).toBe("Another module");
  expect(root.querySelector("button, ol, dl")).toBeNull();
});

it("uses native keyboard controls and validates the whole field on submit", () => {
  const { refresh, form, input, search, enter, command } = mount();
  expect(refresh.type).toBe("button");
  expect(search.type).toBe("submit");
  expect(input.closest("label")?.textContent).toBe("City name");
  expect(input.required).toBe(true);
  expect(search.disabled).toBe(true);
  input.focus();
  expect(document.activeElement).toBe(input);
  for (const text of ["", " ", "name\u202e", "🌇".repeat(97)]) {
    enter(text);
    expect(search.disabled).toBe(true);
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  }
  expect(command).not.toHaveBeenCalled();
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(document.getElementById(input.getAttribute("aria-describedby")!)?.textContent).toContain("96");
  const value = "🌇".repeat(96);
  enter(value);
  expect(search.disabled).toBe(false);
  expect(form.querySelector("[role=alert]")).toBeNull();
  // Keyboard submission activates the native form independently of button clicks.
  form.requestSubmit();
  refresh.click();
  expect(command.mock.calls).toEqual([["find", value], ["refresh"]]);
});

it("keeps the draft while busy and refuses queued submissions", () => {
  const { refresh, form, input, search, enter, command, setBusy } = mount();
  enter("Barcelona");
  setBusy(true);
  expect(input.disabled && search.disabled && refresh.disabled).toBe(true);
  refresh.click();
  form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  expect(command).not.toHaveBeenCalled();
  setBusy(false);
  expect(input.value).toBe("Barcelona");
  search.click();
  expect(command.mock.calls).toEqual([["find", "Barcelona"]]);
});

it("drops stale events across redraws and remounts even for identical revisions and commands", () => {
  const old = mount();
  old.enter("Tokyo");
  old.redraw({ ...page });
  const live = old.root.querySelector("button")!;
  expect(old.root.querySelector("input")?.value).toBe("");
  // Make old controls reachable by delegated events again.
  document.body.append(old.refresh, old.form);
  old.refresh.click();
  old.form.requestSubmit();
  expect(old.command).not.toHaveBeenCalled();
  live.click();
  expect(old.command).toHaveBeenCalledTimes(1);
  old.stop();
  const replacement = mount();
  document.body.append(live);
  live.click();
  expect(old.command).toHaveBeenCalledTimes(1);
  expect(replacement.command).not.toHaveBeenCalled();
});
