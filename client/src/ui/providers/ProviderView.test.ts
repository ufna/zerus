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

it("offers named alternatives without a default action and binds the value to one view", () => {
  const { root, redraw, setBusy, command } = mount();
  const actions = [{ id: "pick", label: "Use", input: "Location",
    choices: [{ value: "06", label: "Harbour" }, { value: "11", label: "Station" }] }];
  const picker = { ...page, actions };
  redraw(picker);
  const select = root.querySelector("select")!;
  const submit = root.querySelector("button")!;
  expect(select.value).toBe("");
  expect(submit.disabled).toBe(true);
  select.value = "11";
  select.dispatchEvent(new Event("change", { bubbles: true }));
  expect(command).not.toHaveBeenCalled();
  setBusy(true);
  expect(select.disabled).toBe(true);
  setBusy(false);
  const form = root.querySelector("form")!;
  form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  expect(command).toHaveBeenCalledWith("pick", "11");
  redraw({ ...picker, revision: 2 });
  form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  expect(command).toHaveBeenCalledTimes(1);
  expect(root.querySelector("select")!.value).toBe("");
});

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

it("prefills short and long edits, rejects invalid lines and retires drafts on redraw", () => {
  const { root, redraw, command, setBusy } = mount();
  const actions = [
    { id: "name", input: "Name", label: "Rename", edit: { initial: "<img>", max: 5 } },
    { id: "story", input: "Story", label: "Save", edit: { initial: "🌊".repeat(480), max: 480 } },
  ];
  redraw({ ...page, actions });
  const name = root.querySelector("input")!;
  const story = root.querySelector("textarea")!;
  const enter = (field: HTMLInputElement | HTMLTextAreaElement, value: string) => {
    field.value = value;
    field.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const submit = (field: HTMLInputElement | HTMLTextAreaElement) =>
    field.closest("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  expect(name.value).toBe("<img>");
  expect(root.querySelector("img")).toBeNull();
  expect(story.value).toBe(actions[1].edit.initial);
  expect(root.querySelector("[data-provider-dirty]")).toBeNull();
  enter(name, "longer");
  submit(name);
  expect(name.closest("form")!.querySelector("[role=alert]")?.textContent).toContain("5");
  for (const invalid of ["", " a", "a\nb", "a\u00adb", "🌇".repeat(481)]) {
    enter(story, invalid);
    expect(story.closest("form")!.querySelector("button")?.disabled).toBe(true);
    submit(story);
  }
  expect(story.closest("form")!.querySelector("[role=alert]")?.textContent).toContain("480");
  const value = "🌇".repeat(480);
  enter(story, value);
  setBusy(true);
  expect(story.disabled && name.disabled).toBe(true);
  submit(story);
  expect(command).not.toHaveBeenCalled();
  setBusy(false);
  submit(story);
  expect(command).toHaveBeenCalledWith("story", value);
  redraw({ ...page, actions });
  document.body.append(story.closest("form")!);
  submit(story);
  expect(command).toHaveBeenCalledTimes(1);
  expect(root.querySelector("textarea")?.value).toBe(actions[1].edit.initial);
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

const recipe: View = {
  revision: 1, title: "Recording", rows: [],
  actions: [{ id: "route", label: "Save sources", input: "Source channels" }, ...page.actions],
  graph: [
    { id: "mic", label: "<Mic>", after: [] },
    { id: "aux", label: "Aux", after: [] },
    { id: "cue", label: "Cue", after: [] },
    { id: "keys", label: "Keys", after: [] },
    { id: "mix", label: "Mix", after: ["aux"] },
    { id: "export", label: "Export", after: ["mix"] },
  ],
  graphEdit: { action: "route", max: 2, editable: ["mix", "export"], allowed: [
    { id: "mix", choices: ["keys", "aux", "mic"] },
    { id: "export", choices: ["mix"] },
  ] },
};

function graphEditor(view = recipe) {
  const panel = mount();
  panel.redraw(view);
  const buttons = () => [...panel.root.querySelectorAll<HTMLButtonElement>(".provider-map button")];
  const button = (text: string) => [...panel.root.querySelectorAll<HTMLButtonElement>("button")]
    .find(el => el.textContent === text)!;
  const boxes = () => [...panel.root.querySelectorAll<HTMLInputElement>("input[type=checkbox]")];
  return { ...panel, buttons, button, boxes };
}

it("inspects directed links, supports keyboard navigation and never submits a node click", () => {
  const { root, buttons, command, button } = graphEditor();
  expect(root.querySelector("mic")).toBeNull();
  expect(root.querySelectorAll("form")).toHaveLength(1);
  expect(root.querySelector(".provider-map svg path.active")?.getAttribute("d")).toContain("M40");
  expect(buttons()[4].getAttribute("aria-pressed")).toBe("true");
  expect(root.querySelector(".provider-inspect")?.textContent).toContain("Aux");
  expect(root.querySelector(".provider-inspect")?.textContent).toContain("Export");
  buttons()[0].click();
  expect(root.querySelector(".provider-inspect strong")?.textContent).toContain("<Mic>");
  expect(button("Change dependencies")).toBeUndefined();
  for (const [key, i] of [["End", 5], ["ArrowUp", 4], ["Home", 0], ["ArrowDown", 1]] as const) {
    document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key }));
    expect(document.activeElement).toBe(buttons()[i]);
    expect(buttons()[i].tabIndex).toBe(0);
  }
  root.querySelector<HTMLButtonElement>(".provider-related button")!.click();
  expect(document.activeElement).toBe(buttons()[4]);
  expect(command).not.toHaveBeenCalled();
});

it("navigates a full read-only map without an edit or save action", () => {
  const graph = Array.from({ length: 64 }, (_, n) => ({
    id: String(n), label: `Clip ${n}`, after: n ? [String(n - 1)] : [],
  }));
  const { root, buttons, command } = graphEditor({
    ...recipe, graph, graphEdit: { max: 1, editable: [] }, actions: [],
  });
  expect(buttons()).toHaveLength(64);
  expect(buttons()[0].getAttribute("aria-pressed")).toBe("true");
  buttons()[0].dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "End" }));
  expect(document.activeElement).toBe(buttons()[63]);
  root.querySelector<HTMLButtonElement>(".provider-related button")!.click();
  expect(document.activeElement).toBe(buttons()[62]);
  expect(root.querySelector(".provider-inspect")?.textContent).toContain("Read only");
  expect(root.querySelector("input, .btn, .provider-edit-actions")).toBeNull();
  expect(command).not.toHaveBeenCalled();
});

it("limits choices, previews edits and confirms only a canonical replacement in graph order", () => {
  const { root, buttons, command, button, boxes } = graphEditor();
  button("Change dependencies").click();
  const confirm = button("Save sources");
  expect(confirm.type).toBe("button");
  expect(confirm.disabled).toBe(true);
  expect(root.querySelector("legend")?.textContent).toBe("Source channels");
  const [mic, aux, keys] = boxes();
  expect(boxes()).toHaveLength(3);
  expect(mic.closest("label")?.textContent).toContain("<Mic>");
  expect(keys.closest("label")?.textContent).toContain("Keys");
  expect(aux.checked).toBe(true);
  keys.click();
  expect(root.querySelector("[role=status]")?.textContent).toBe("2 of 2 selected");
  expect(mic.disabled).toBe(true);
  expect(buttons().every(el => el.disabled)).toBe(true);
  expect(button("Refresh").disabled).toBe(true);
  root.querySelector("form")!.requestSubmit();
  aux.click();
  mic.click();
  expect(command).not.toHaveBeenCalled();
  expect(confirm.disabled).toBe(false);
  confirm.click();
  expect(command.mock.calls).toEqual([["route", "mix mic keys"]]);
});

it("cancels locally, supports clearing all links and drops stale or queued confirmations", () => {
  const { command, button, boxes, setBusy, redraw, root } = graphEditor();
  button("Change dependencies").click();
  boxes()[1].click();
  const first = button("Save sources");
  first.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(boxes()).toHaveLength(0);
  expect(document.activeElement).toBe(button("Change dependencies"));
  button("Change dependencies").click();
  expect(boxes()[1].checked).toBe(true);
  boxes()[1].click();
  const second = button("Save sources");
  setBusy(true);
  expect(second.disabled).toBe(true);
  setBusy(false);
  document.body.append(first);
  first.click();
  expect(command).not.toHaveBeenCalled();
  second.click();
  expect(command.mock.calls).toEqual([["route", "mix"]]);
  redraw({ ...recipe });
  expect(root.querySelector("input[type=checkbox]")).toBeNull();
  document.body.append(second);
  second.click();
  expect(command).toHaveBeenCalledTimes(1);
});

it("handles all 64 nodes without a restriction table, including an 80-character command", () => {
  const nodes = Array.from({ length: 64 }, (_, n) => ({
    id: String(n).padStart(8, "0"), label: "🌊".repeat(96), after: [],
  }));
  const { buttons, button, boxes, command } = graphEditor({
    ...recipe, graph: nodes, graphEdit: { action: "route", max: 8, editable: [nodes[63].id] },
  });
  expect(buttons()).toHaveLength(64);
  button("Change dependencies").click();
  expect(boxes()).toHaveLength(63);
  for (const check of boxes().slice(-8).reverse()) check.click();
  expect(boxes()[0].disabled).toBe(true);
  button("Save sources").click();
  expect(command.mock.calls).toEqual([["route", [nodes[63], ...nodes.slice(-9, -1)].map(n => n.id).join(" ")]]);
  expect(command.mock.calls[0][1].length).toBe(80);
});
