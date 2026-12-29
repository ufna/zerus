// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { applyBatch } from "./catalog";
import { setPage, setSearch, setStateFilter } from "./ui";
import { activateSearchItem, groupCalls, type SearchItem, contentSearch, searchItems, searchStatus } from "./contentSearch";
import { searchPreview } from "./searchSelection";
import { metadataMatches, type SearchReply } from "./content-search-model";
import { emptyBatch } from "../types";
import { rowOut } from "./testing";

const fixture = vi.hoisted(() => ({ answer: (_reply: SearchReply) => {}, preview: (_reply: SearchReply) => {} }));
vi.mock("./content-search-model", async (importOriginal) => {
  const model = await importOriginal<typeof import("./content-search-model")>();
  return {
    ...model, metadataMatches: vi.fn(model.metadataMatches),
    createContentSearch: () => model.createContentSearch({
      cancel() {}, read: (_host, _query, _generation, _scope, publish) => new Promise((resolve) => {
        fixture.preview = publish; fixture.answer = resolve;
      }),
    }),
  };
});

afterEach(() => {
  setSearch(""); contentSearch.dispose(); vi.useRealTimers();
});

it("stops at the metadata cap and adds local hits without scanning the catalog again", async () => {
  vi.useFakeTimers();
  const rows = Array.from({ length: 320 }, (_, n) => rowOut("", n, { run_id: String(n) }));
  applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }], upserts: rows });
  setPage("sessions"); setStateFilter("all"); setSearch("sample-project");
  expect(searchItems()).toHaveLength(300);
  expect(searchStatus()).toContain("Limited history searched");
  expect(metadataMatches).toHaveBeenCalledTimes(301);
  await vi.advanceTimersByTimeAsync(150);
  const { session } = searchItems()[0];
  vi.mocked(metadataMatches).mockClear();
  fixture.answer({ query: "sample-project", truncated: false, unavailable_sessions: 0, results: [{
    name: session.name, run_id: session.runId!, conversation_id: "", archive_id: "", message_id: "one",
    at: 1, role: "assistant", snippet: "sample-project", event: { type: "AgentMessage", detail: "sample-project" },
    content_truncated: false, session: null, group: "",
  }] });
  await vi.advanceTimersByTimeAsync(0);
  expect(searchItems()[1].found?.hit.message_id).toBe("one");
  expect(metadataMatches).not.toHaveBeenCalled();
  setSearch("missing");
  expect(searchItems()).toHaveLength(0);
  expect(metadataMatches).toHaveBeenCalledTimes(320);
});

it("fills in an open exact match when the fresh scan supplies its neighbours", async () => {
  vi.useFakeTimers();
  const row = rowOut("", 342, { run_id: "342", conversation_id: "history" });
  applyBatch({ ...emptyBatch(), computers: [{ computer: "", status: "live", attempt: 0 }], upserts: [row] });
  setPage("sessions"); setStateFilter("all"); setSearch("needle");
  await vi.advanceTimersByTimeAsync(150);
  const hit = { name: row.row.name!, run_id: "342", conversation_id: "history", archive_id: "", message_id: "exact",
    at: 1, role: "assistant", snippet: "needle", event: { type: "AgentMessage", detail: "needle" },
    content_truncated: false, session: null, group: "" };
  const reply = { query: "needle", truncated: false, unavailable_sessions: 0, results: [hit] };
  fixture.preview(reply);
  activateSearchItem(searchItems().find(item => item.found)!);
  expect(searchPreview()?.hit.message_id).toBe("exact");
  const context = { before: [{ mine: true, text: "question" }], after: [] };
  fixture.preview({ ...reply, results: [{ ...hit, context, at: 333 }] });
  expect(searchPreview()?.hit.context).toBeUndefined();
  fixture.answer({ ...reply, results: [{ ...hit, context }] });
  await vi.advanceTimersByTimeAsync(0);
  expect(searchPreview()?.hit.context).toEqual(context);
});

it("collapses only complete identical calls in the same session and keeps the original IDs", () => {
  const calls = ["a","a","b","a","a"].map((key, index) => ({
    id: String(index), session: { key }, found: { hit: {
      category: index === 4 ? "output" : "tool", event: { detail: "read file" }, content_truncated: index === 3,
    } },
  })) as unknown as SearchItem[];
  const grouped = groupCalls(calls, new Set());
  expect(grouped.map((item) => item.id)).toEqual(["0","2","3","4"]);
  expect(grouped[0].repeats).toBe(2);
  expect(groupCalls(calls, new Set(["0"]))).toEqual(calls);
});
