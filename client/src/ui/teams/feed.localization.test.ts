import { expect, it, vi } from "vitest";
import { inboxText, journalDetail, journalSentence } from "./feed";
import notice from "./fixtures/unreadable-notice.json";
import stageNotice from "./fixtures/unreadable-stage-notice.json";

const locale = vi.hoisted(() => ({ language: "en" as "en" | "ru" }));
vi.mock("../../i18n", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../i18n")>();
  const catalog = (await import("../../i18n.ru.json")).default;
  return {
    ...original,
    tr: (source: string, ...args: (string | number)[]) =>
      original.translateWithCatalog(catalog, locale.language, source, ...args),
  };
});

// Produced by export_teams81_readability_store using the real actor,
// Teams inbox writer and client drawer decoder.
it("localizes the unreadable staffing notice with its original member IDs", () => {
  locale.language = "en";
  expect(inboxText(notice)).toBe(notice.text);
  locale.language = "ru";
  expect(inboxText(notice)).toBe(
    "Задача 1 готова к выдаче. Службе недоступны данные всех подходящих участников (m1, m2). Служба повторит проверку.",
  );
});

// The pipeline writer and the client drawer decoder produce this row.
it("labels an unreadable review stage in English and Russian", () => {
  locale.language = "en";
  expect(inboxText(stageNotice)).toBe(
    "Pipeline stage 2 is ready. The service cannot read any eligible member (m3). It will check again.",
  );
  locale.language = "ru";
  expect(inboxText(stageNotice)).toBe(
    "Этап конвейера 2 готов к выдаче. Службе недоступны данные всех подходящих участников (m3). Служба повторит проверку.",
  );
});

it("preserves raw text for a different kind or a mismatched task identity", () => {
  locale.language = "ru";
  expect(inboxText({ ...notice, kind: "question:1" })).toBe(notice.text);
  expect(inboxText({ ...notice, node: 2 })).toBe(notice.text);
  expect(inboxText({ ...notice, text_truncated: true })).toBe(notice.text);
});

it("distinguishes reserving and returning a review or a queue", () => {
  locale.language = "ru";
  expect(journalSentence("reassign_attempt")).toBe("Выбран новый исполнитель задачи");
  expect(journalSentence("park_review")).toBe("Задача зарезервирована для внешнего ревью");
  expect(journalSentence("reclaim_review")).toBe("Ревью задачи возвращено команде");
  expect(journalSentence("park_queue")).toBe("Задачи из очереди зарезервированы для внешнего планировщика");
  expect(journalSentence("reclaim_queue")).toBe("Очередь задач возвращена команде");
});

it("localizes the journal templates without translating notes or implying acceptance", () => {
  const transfer = "10000000-0000-4000-8000-000000000001";
  const receipt = "20000000-0000-4000-8000-000000000002";
  const program = "ab".repeat(32);
  const note = "Please check %1 and %3";
  const notes = `#2 (${receipt}) ${note}\n#5 (${transfer}) Ready`;
  const examples = [
    ["reassign_attempt", "Selected m4 to replace m1 on task #2.",
      "Для задачи №2 выбран m4 вместо m1."],
    ["park_queue", `Reserved tasks #2, #5 for program ${program}. The team stays paused.`,
      `Задачи #2, #5 зарезервированы для программы ${program}. Команда остаётся на паузе.`],
    ["park_review", `Review of task #2 reserved for program ${program}. The team stays paused.`,
      `Ревью задачи №2 зарезервировано для программы ${program}. Команда остаётся на паузе.`],
    ["reclaim_queue", `Discarded transfer ${transfer}. All transferred tasks stay on hold for the owner.`,
      `Результаты передачи ${transfer} отклонены. Все переданные задачи ждут решения владельца.`],
    ["reclaim_queue", `Operator notes from transfer ${transfer}. These tasks stay on hold for the owner.\n${notes}`,
      `Заметки оператора по передаче ${transfer}. Эти задачи ждут решения владельца.\n${notes}`],
    ["reclaim_review", `Review ${transfer} returned by the operator (${receipt}). Advisory only. ${note}`,
      `Оператор вернул ревью ${transfer} (${receipt}). Это только рекомендация. ${note}`],
    ["reclaim_review", `Review ${transfer} closed without applying a result.`,
      `Ревью ${transfer} закрыто без применения результата.`],
  ] as const;
  for (const [kind, text, translated] of examples) {
    const row = { kind, text, text_truncated: false };
    locale.language = "en";
    expect(journalDetail(row)).toBe(text);
    locale.language = "ru";
    expect(journalDetail(row)).toBe(translated);
    expect(journalDetail({ ...row, text_truncated: true })).toBe(text);
    expect(journalDetail({ ...row, kind: "future_transfer" })).toBe(text);
  }
});
