// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { watchRows } from "./liveRows";

afterEach(() => vi.restoreAllMocks());

it("separates visible identity, order, project, movement and overscan during arrival", () => {
  let frame!: FrameRequestCallback;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(cb => { frame = cb; return 42; });
  const cancel = vi.spyOn(window, "cancelAnimationFrame");
  const scroll = document.createElement("section");
  scroll.getBoundingClientRect = () => new DOMRect(0, 100, 400, 300);
  const card = (key: string, y: number) => {
    const node = document.createElement("div");
    node.className = "vrow";
    node.dataset.type = "card";
    node.dataset.key = key;
    node.getBoundingClientRect = () => new DOMRect(0, y, 400, 100);
    scroll.append(node);
    return node;
  };
  const selected = card("target", 300);
  const first = card("one", 100);
  const second = card("two", 200);
  const rows = watchRows(scroll, "target", key => key === "three" ? "other" : "same");
  card("above", 0);
  card("below", 400);
  first.remove();
  card("one", 100);
  frame(1);
  second.dataset.key = "three";
  frame(2);
  second.getBoundingClientRect = () => new DOMRect(0, 90, 400, 100);
  selected.getBoundingClientRect = () => new DOMRect(0, 296, 400, 100);
  frame(3);
  selected.remove();
  frame(4);
  expect(rows.finish()).toEqual({ frames: 5, changed: 2, entered: 1, otherProject: 1, moved: 1, missing: 1 });
  expect(cancel).toHaveBeenCalledWith(42);
});
