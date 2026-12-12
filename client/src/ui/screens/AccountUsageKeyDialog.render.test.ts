// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createComponent } from "solid-js";
import type { UsageKeyAction } from "../../bridge";
import AccountUsageKeyDialog from "./AccountUsageKeyDialog";

const fixture = vi.hoisted(() => ({ language: "en" as "en" | "ru" }));
vi.mock("../../i18n", async (original) => {
  const i18n = await original<typeof import("../../i18n")>();
  const ru = (await import("../../i18n.ru.json")).default;
  return { ...i18n, tr: (source: string, ...args: (string | number)[]) =>
    i18n.translateWithCatalog(ru, fixture.language, source, ...args) };
});

afterEach(() => { document.body.replaceChildren(); fixture.language = "en"; });

/** The dialog's prose in the test's language: [English, Russian]. */
const BODY = [
  "Sessions that use the Z.ai Coding Plan show its limits. The key stays on this computer and is not given to any agent.",
  "Сессии, использующие Z.ai Coding Plan, показывают его лимиты. Ключ остаётся на этом компьютере и не передаётся агентам.",
];
const CONSEQUENCES = [
  "Sessions that use the Z.ai Coding Plan on arch show no limits until a key is saved again.\n\nOpenCode and other tools keep their own keys. Zerus only forgets the copy it saved.",
  "Сессии, использующие Z.ai Coding Plan на arch, не показывают лимиты, пока ключ не будет сохранён заново.\n\nOpenCode и другие инструменты сохраняют свои ключи. Zerus забывает только сохранённую им копию.",
];

/** Mounts the dialog the Accounts screen mounts for a prompt of the arch computer. */
function open(action: UsageKeyAction, label = "", busy = false, applied = () => false) {
  const origin = document.body.appendChild(document.createElement("button"));
  const host = document.body.appendChild(document.createElement("div"));
  const close = vi.fn(), confirm = vi.fn();
  const dispose = render(() => createComponent(AccountUsageKeyDialog, {
    prompt: { handle: "key-1", action, id: "zai", name: "Z.ai GLM Coding Plan", label, machine: "arch", origin },
    busy, applied, close, confirm,
  }), host);
  return { host, origin, close, confirm, dispose };
}
const type = (input: HTMLInputElement, value: string) => { input.value = value; input.dispatchEvent(new Event("input", { bubbles: true })); };
const submit = (host: HTMLElement) => host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
/** Lets the queued first focus land. */
const settled = () => Promise.resolve();

it.each(["en", "ru"] as const)("the key form names the plan and the computer, and submits the name and the key with its handle in %s", async language => {
  fixture.language = language;
  const text = (en: string, ru: string) => language === "ru" ? ru : en;
  const d = open("add");
  try {
    await settled();
    expect(d.host.querySelector("h2")?.textContent).toBe(text("Z.ai Coding Plan key on arch", "Ключ Z.ai Coding Plan на arch"));
    expect(d.host.querySelector(".dlg-body")?.textContent).toContain(BODY[language === "ru" ? 1 : 0]);
    const name = d.host.querySelector<HTMLInputElement>("#ak-name")!;
    const key = d.host.querySelector<HTMLInputElement>("#ak-key")!;
    expect(d.host.querySelector('label[for="ak-name"]')?.textContent).toBe(text("Name (optional)", "Имя (необязательно)"));
    expect(d.host.querySelector('label[for="ak-key"]')?.textContent).toBe(text("API key", "API-ключ"));
    expect(key.type).toBe("password");
    // The key is the one value the form needs, so it takes the first focus.
    expect(document.activeElement).toBe(key);
    const save = d.host.querySelector<HTMLButtonElement>(".dlg-foot .primary")!;
    expect(save.textContent).toBe(text("Save on arch", "Сохранить на arch"));
    expect(save.disabled).toBe(true);
    type(name, "Work");
    submit(d.host);
    expect(d.confirm).not.toHaveBeenCalled();
    type(key, "fixture-secret");
    expect(save.disabled).toBe(false);
    submit(d.host);
    expect(d.confirm).toHaveBeenCalledExactlyOnceWith({ label: "Work", api_key: "fixture-secret" }, "key-1");
    // The typed key leaves the form with the submission, the field it was typed into included.
    expect(key.value).toBe("");
  } finally { d.dispose(); }
});

it.each(["Cancel", "Escape", "the Close button"] as const)("a typed key is wiped with the dialog when it is closed by %s", how => {
  const d = open("add");
  try {
    const key = d.host.querySelector<HTMLInputElement>("#ak-key")!;
    type(key, "fixture-secret");
    expect(key.value).toBe("fixture-secret");
    if (how === "Cancel") d.host.querySelector<HTMLButtonElement>(".dlg-foot .btn:not(.primary)")!.click();
    else if (how === "Escape") d.host.querySelector("dialog")!.dispatchEvent(new Event("cancel", { bubbles: true, cancelable: true }));
    else d.host.querySelector<HTMLButtonElement>(".dlg-head .icon-btn")!.click();
    expect(d.close).toHaveBeenCalledExactlyOnceWith("key-1");
    expect(d.confirm).not.toHaveBeenCalled();
    // The store drops its prompt on close, which unmounts the dialog.
    d.dispose();
    expect(key.isConnected).toBe(false);
    expect(key.value).toBe("");
  } finally { d.dispose(); }
});

it("replace starts from the saved name and never shows the saved key", async () => {
  const d = open("replace", "Work");
  try {
    await settled();
    expect(d.host.querySelector<HTMLInputElement>("#ak-name")?.value).toBe("Work");
    expect(d.host.querySelector<HTMLInputElement>("#ak-key")?.value).toBe("");
  } finally { d.dispose(); }
});

it.each(["en", "ru"] as const)("the remove variant asks for confirmation, focuses Cancel and leaves the decision to Remove key in %s", async language => {
  fixture.language = language;
  const text = (en: string, ru: string) => language === "ru" ? ru : en;
  const d = open("remove", "Work");
  try {
    await settled();
    expect(d.host.querySelector("h2")?.textContent).toBe(text("Remove the Z.ai Coding Plan key on arch", "Удалить ключ Z.ai Coding Plan на arch"));
    const body = d.host.querySelector(".dlg-body")?.textContent ?? "";
    expect(body).toContain(text("Remove the saved key from arch?", "Удалить сохранённый ключ на arch?"));
    expect(body).toContain(CONSEQUENCES[language === "ru" ? 1 : 0]);
    // Remove has no form to fill.
    expect(d.host.querySelector("input")).toBeNull();
    const cancel = d.host.querySelector<HTMLButtonElement>(".dlg-foot .primary")!;
    const remove = d.host.querySelector<HTMLButtonElement>(".dlg-foot .solid-danger")!;
    expect(cancel.textContent).toBe(text("Cancel", "Отмена"));
    expect(remove.textContent).toBe(text("Remove key", "Удалить ключ"));
    expect(document.activeElement).toBe(cancel);
    // A form submit, Escape, Cancel and Close each close the dialog; none of them removes the key.
    submit(d.host);
    d.host.querySelector("dialog")!.dispatchEvent(new Event("cancel", { bubbles: true, cancelable: true }));
    cancel.click();
    d.host.querySelector<HTMLButtonElement>(".dlg-head .icon-btn")!.click();
    expect(d.confirm).not.toHaveBeenCalled();
    expect(d.close.mock.calls).toEqual([["key-1"], ["key-1"], ["key-1"], ["key-1"]]);
    remove.click();
    expect(d.confirm).toHaveBeenCalledExactlyOnceWith({}, "key-1");
  } finally { d.dispose(); }
});

function pickedSubscription() {
  const row = document.body.appendChild(document.createElement("button"));
  row.className = "acct-sub-row";
  row.setAttribute("aria-current", "true");
  return row;
}

it("while busy the remove variant disables both its buttons and removes nothing", async () => {
  const d = open("remove", "", true);
  try {
    await settled();
    const remove = d.host.querySelector<HTMLButtonElement>(".dlg-foot .solid-danger")!;
    const cancel = d.host.querySelector<HTMLButtonElement>(".dlg-foot .primary")!;
    expect(remove.disabled, "Remove key is disabled").toBe(true);
    expect(cancel.disabled, "Cancel is disabled").toBe(true);
    remove.click();
    cancel.click();
    expect(d.confirm).not.toHaveBeenCalled();
    expect(d.close).not.toHaveBeenCalled();
  } finally { d.dispose(); }
});

it("returns the focus to the button the dialog opened from", async () => {
  pickedSubscription();
  const d = open("remove");
  await settled();
  d.host.querySelector<HTMLButtonElement>(".dlg-foot .primary")!.click();
  d.dispose();
  expect(document.activeElement).toBe(d.origin);
});

it("after an applied add or remove the focus goes to the subscription's row in the list", async () => {
  const row = pickedSubscription();
  for (const action of ["add", "remove"] as const) {
    const d = open(action, "", false, () => true);
    await settled();
    d.dispose();
    expect(d.origin.isConnected).toBe(true);
    expect(document.activeElement, `focus after ${action}`).toBe(row);
  }
});

it("a replace returns the focus to its button", async () => {
  pickedSubscription();
  const d = open("replace", "", false, () => true);
  await settled();
  d.dispose();
  expect(document.activeElement).toBe(d.origin);
});

it("an origin that is already gone hands the focus to the list row", async () => {
  const row = pickedSubscription();
  const d = open("replace");
  await settled();
  d.origin.remove();
  d.dispose();
  expect(document.activeElement).toBe(row);
});
