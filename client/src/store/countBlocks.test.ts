import { batch, createRoot, createSignal } from "solid-js";
import { expect, it } from "vitest";
import { countBlocks } from "./countBlocks";

it("recounts only the touched eight-row slices, including a partial tail", () => {
  createRoot(dispose => {
    try {
      const rows = Array.from({ length: 67 }, () => createSignal(false));
      let visited = 0;
      const total = countBlocks(rows, part => {
        visited += part.length;
        return { working: part.reduce((n, [get]) => n + Number(get()), 0), all: part.length };
      }, 8);
      expect(total()).toEqual({ working: 0, all: 67 });
      expect(visited).toBe(67);
      visited = 0;
      batch(() => {
        rows[1][1](true);
        rows[7][1](true);
        rows[66][1](true);
      });
      expect(total()).toEqual({ working: 3, all: 67 });
      expect(visited).toBe(11);
      visited = 0;
      rows[1][1](false);
      expect(total()).toEqual({ working: 2, all: 67 });
      expect(visited).toBe(8);
    } finally { dispose(); }
  });
});
