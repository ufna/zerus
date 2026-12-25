import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { processActivityReply } from "./activity";
import { loadMarkdown, MAX_SOURCE } from "../ui/sessions/markdown";
import * as media from "../ui/sessions/media";

beforeAll(loadMarkdown);
afterEach(() => { vi.restoreAllMocks(); });

it("keeps the first twelve distinct local media links within the Markdown parser's bounds", () => {
  const paths = Array.from({ length: 15 }, (_, i) => `images/${i}.png`);
  const text = [
    "![external](https://example.test/skip.png)",
    "`[code](skip.png)`",
    "[document](log.txt)",
    "![first](images/0.png)",
    ...paths.map((path) => `[picture](${path})`),
  ].join(" ");
  expect(processActivityReply(text).media).toEqual(paths.slice(0, 12));
  expect(processActivityReply(text + " ".repeat(MAX_SOURCE)).media).toEqual([]);
});

it("isolates a processor error and retries the next reply without logging message contents", () => {
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  vi.spyOn(media, "mediaReferences").mockImplementationOnce(() => { throw Error("private fixture"); });
  expect(processActivityReply("[private fixture](private.png)").media).toEqual([]);
  expect(warn).toHaveBeenCalledExactlyOnceWith("Activity reply processor failed", "activity.reply-media");
  expect(processActivityReply("[new](new.gif)").media).toEqual(["new.gif"]);
});
