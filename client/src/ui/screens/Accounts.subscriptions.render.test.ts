// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createComponent } from "solid-js";
import { render } from "solid-js/web";
import { usageKeyApply, usageKeyOpen } from "../../bridge";
import * as accounts from "../../store/accounts";
import { accountSetup } from "../../store/accountSetup";
import { accountUsageKeys } from "../../store/accountUsageKeys";
import { NOW, projected, usageOf } from "../../store/testing";
import { emptyAccounts, emptyUsage, type Account, type Profile, type Subscription, type Usage } from "../../types";
import { AccountsScreen } from "./Accounts";

vi.mock("../../bridge", async (original) => ({
  ...await original<typeof import("../../bridge")>(),
  usageKeyOpen: vi.fn(),
  usageKeyApply: vi.fn(),
}));

vi.mock("../../store/latest", async (original) => ({
  ...await original<object>(), useNow: () => () => NOW,
}));

const locale = vi.hoisted(() => ({ language: "en" as "en" | "ru" }));
vi.mock("../../i18n", async original => {
  const i18n = await original<typeof import("../../i18n")>();
  const ru = (await import("../../i18n.ru.json")).default;
  return { ...i18n, uiLanguage: () => locale.language, tr: (source: string, ...args: (string | number)[]) =>
    locale.language === "ru" ? i18n.translateWithCatalog(ru, "ru", source, ...args) : i18n.tr(source, ...args) };
});
let dispose: (() => void) | undefined;
afterEach(() => { dispose?.(); dispose = undefined; document.body.replaceChildren(); vi.restoreAllMocks(); locale.language = "en";
  accounts.setAccountMachine("*"); accounts.setRequestedProfile(undefined); });

const PLAN = "Z.ai GLM Coding Plan", TIER = "GLM Coding Plan Max";
const identity = (plan: string) => ({ email: "", name: "", plan, organization: "", account_id: "", auth_method: "" });

/** One computer's Z.ai Coding Plan row as the core reports it, without a key; `host` names its computer. */
function subscription(host: string, extra: Partial<Subscription> = {}): Subscription {
  return {
    key: `${host}\u001fzai`, host, machine: "arch", online: true, id: "zai", name: PLAN, label: "",
    key_saved: false, state: "no-key",
    detail: { source: "No key is saved on %1.", args: [{ kind: "verbatim", value: "arch" }] },
    usage: emptyUsage("zai"), ...extra,
  };
}
/** A saved key's plan limits as Z.ai answered them: one window and the plan's tier. */
const planUsage = (extra: Partial<Usage> = {}): Usage => usageOf({ provider: "zai", status: "ok", windows: [projected()], identity: identity(TIER), ...extra });
/** The same row with a saved key whose plan limits answered. */
const saved = (host: string, extra: Partial<Subscription> = {}): Subscription => subscription(host, {
  label: "Work", key_saved: true, state: "ready", detail: null, usage: planUsage(), ...extra,
});
/** A saved key of a computer that is offline, as the core answers it: the limits it had, the offline flag and its own sentence. */
const offline = (host: string): Subscription => saved(host, { online: false, state: "offline", usage: planUsage({ offline: true }),
  detail: { source: "%1 is offline.", args: [{ kind: "verbatim", value: "arch" }] } });

const member = {
  key: "local\u001fnative-dsh", host: "local", machine: "arch", id: "native-dsh", label: "DeepSeek API", provider: "dsh",
  native: true, installed: true, is_default: true, home: "/home/example/.dsh", auth_revision: "", online: true,
  state: "apikey", detail: { source: "API key configured on %1.", args: ["arch"] }, signed_in: false,
  permission: "bypass", permission_label: { source: "Bypass" }, permission_hint: { source: "" }, model_supported: false, model_text: { source: "" },
  usage: usageOf({ provider: "dsh", status: "configured" }), opencode: null,
} as unknown as Profile;
const account: Account = { key: "dsh-key", label: "DeepSeek API", provider: "dsh", installed: true, machines: ["arch"], members: [member],
  usage: member.usage, permission: { source: "Bypass" }, identity_lines: [], identity_note: null };

function show(subscriptions: Subscription[], listed?: Account) {
  vi.spyOn(accounts, "accountsPage").mockReturnValue({ ...emptyAccounts(), snapshot: true, accounts: listed ? [listed] : [], subscriptions });
  const host = document.createElement("div"); document.body.append(host);
  dispose = render(() => createComponent(AccountsScreen, {}), host);
  return host;
}
const row = (host: HTMLElement) => host.querySelector<HTMLButtonElement>(".acct-sub-row")!;
/** The row's first line. */
const title = (row: HTMLElement) => row.querySelector(".acct-l1")?.textContent;
/** The line under a row's first line. */
const under = (row: HTMLElement) => row.querySelector(".acct-l1 + *")?.textContent;
/** The texts of the buttons of the picked subscription's actions, the shared actions row with the key actions in it. */
const actions = (host: HTMLElement) => [...host.querySelectorAll<HTMLButtonElement>(".set-actions.acct-sub-actions button")].map((button) => button.textContent);
const main = (host: HTMLElement) => host.querySelector(".acct-main")?.textContent ?? "";
/** Whether a list row is the picked one. */
const picked = (element: Element | null) => element?.getAttribute("aria-current") === "true";
/** The list a row belongs to, by its name. */
const listName = (element: Element | null) => element?.closest('[role="list"]')?.getAttribute("aria-label");
/** The detail the main pane shows: an account's, or the picked subscription's. */
const detail = (host: HTMLElement) => host.querySelector<HTMLElement>(".acct-main .acct-detail");
/** The picked subscription's detail, which an account's lacks: the row of the key actions tells the two apart. */
const subscriptionDetail = (host: HTMLElement) => (detail(host)?.querySelector(".acct-sub-actions") ? detail(host) : null);
/** The shown account's detail, which has no key actions; null while a subscription is picked. */
const accountDetail = (host: HTMLElement) => (detail(host)?.querySelector(".acct-sub-actions") ? null : detail(host));
/** The store's `open` without its admission, which needs the desktop hub; a render test reads only the calls. */
const stubOpen = () => vi.spyOn(accountUsageKeys, "open").mockResolvedValue(undefined);
const type = (input: HTMLInputElement, value: string) => { input.value = value; input.dispatchEvent(new Event("input", { bubbles: true })); };
const submit = (host: HTMLElement) => host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));

describe("Subscriptions on Accounts", () => {
  it.each(["en", "ru"] as const)("lists a plan without a key under a Subscriptions caption, and its detail offers Add key in %s", language => {
    locale.language = language;
    const text = (en: string, ru: string) => language === "ru" ? ru : en;
    // Each case names its own computer: the picked row stays picked across screens.
    const host = show([subscription(`a-${language}`)]);
    expect(host.querySelector(".acct-sub-head")?.textContent).toBe(text("Subscriptions", "Подписки"));
    expect(title(row(host))).toBe(PLAN);
    expect(row(host).textContent).toContain("arch");
    expect(row(host).textContent).toContain(text("No key", "Без ключа"));
    expect(picked(row(host))).toBe(false);
    row(host).click();
    expect(picked(row(host))).toBe(true);
    expect(main(host)).toContain(text("No key is saved on arch.", "На arch нет сохранённого ключа."));
    expect(actions(host)).toEqual([text("Add key", "Добавить ключ")]);
  });

  it("titles a saved key with the person's name, puts the plan tier on the row's next line, and details it with Replace, Remove and a Plan usage panel", () => {
    const host = show([saved("b")]);
    expect(title(row(host))).toBe("Work");
    expect(under(row(host))).toBe(TIER);
    expect(row(host).textContent).not.toContain(PLAN);
    expect(row(host).textContent).not.toContain("No key");
    const meter = row(host).querySelector(".acct-row-usage .usage-meters");
    expect(meter).not.toBeNull();
    expect(meter?.textContent).toContain("34%");
    row(host).click();
    expect(host.querySelector(".acct-main h2")?.textContent).toBe("Work");
    expect(actions(host)).toEqual(["Replace…", "Remove…"]);
    expect(main(host)).toContain(`Plan: ${TIER}`);
    expect(main(host)).not.toContain("No key");
    const panel = host.querySelector(".acct-usage")!;
    expect(panel.querySelector("h3")?.textContent).toBe("Plan usage");
    expect(panel.textContent).toContain("One quota is shared by every tool and computer that uses this plan.");
    expect(panel.textContent).not.toContain("Shared by sessions using this account.");
  });

  it("titles a saved key without a name with the plan's name, the tier on the next line all the same", () => {
    const host = show([saved("c", { label: "" })]);
    expect(title(row(host))).toBe(PLAN);
    expect(under(row(host))).toBe(TIER);
  });

  it("titles a saved key whose plan tier is not known with the person's name alone, and still names the plan in the details", () => {
    const host = show([saved("n", { usage: planUsage({ identity: identity("") }) })]);
    expect(title(row(host))).toBe("Work");
    expect(host.querySelector(".acct-sub-tier")).toBeNull();
    // The line under the title is the machine's.
    expect(under(row(host))).toBe("arch");
    row(host).click();
    expect(main(host)).toContain(`Plan: ${PLAN}`);
  });

  it("keeps the subscriptions in a list of their own, named after their caption, under the accounts' list", () => {
    const host = show([saved("p")], account);
    expect(listName(host.querySelector(".acct-row:not(.acct-sub-row)"))).toBe("Agent accounts");
    expect(listName(row(host))).toBe("Subscriptions");
    expect(host.querySelector(".acct-sub-head")?.closest('[role="list"]')).toBeNull();
  });

  it("follows the machine filter, and hides while the search box has text", () => {
    const host = show([subscription("d")]);
    accounts.setAccountMachine("d");
    expect(host.querySelectorAll(".acct-sub-row")).toHaveLength(1);
    accounts.setAccountMachine("elsewhere");
    expect(host.querySelector(".acct-sub-row")).toBeNull();
    expect(host.querySelector(".acct-sub-head")).toBeNull();
    accounts.setAccountMachine("*");
    const search = host.querySelector<HTMLInputElement>(".acct-search input")!;
    search.value = "work";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    expect(host.querySelector(".acct-sub-row")).toBeNull();
    expect(host.querySelector(".acct-sub-head")).toBeNull();
    search.value = "";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    expect(host.querySelector(".acct-sub-row")).not.toBeNull();
  });

  it("shows the picked subscription in place of the account detail until an account is picked", () => {
    const host = show([saved("e")], account);
    const accountRow = host.querySelector<HTMLButtonElement>(".acct-row:not(.acct-sub-row)")!;
    expect(accountDetail(host)?.querySelector("h2")?.textContent).toBe("DeepSeek API");
    row(host).click();
    expect(accountDetail(host)).toBeNull();
    expect(subscriptionDetail(host)?.querySelector("h2")?.textContent).toBe("Work");
    expect(picked(accountRow)).toBe(false);
    accountRow.click();
    expect(subscriptionDetail(host)).toBeNull();
    expect(accountDetail(host)?.querySelector("h2")?.textContent).toBe("DeepSeek API");
    expect(picked(row(host))).toBe(false);
  });

  it("an account asked for from the Overview replaces the picked subscription", () => {
    const host = show([saved("j")], account);
    row(host).click();
    expect(subscriptionDetail(host)).not.toBeNull();
    accounts.setRequestedProfile(member.key);
    expect(subscriptionDetail(host)).toBeNull();
    expect(picked(row(host))).toBe(false);
    expect(main(host)).toContain("DeepSeek API");
  });

  it("opens the key dialog of the picked computer for Replace and Remove", () => {
    const open = stubOpen();
    const host = show([saved("f")]);
    row(host).click();
    const [replace, remove] = host.querySelectorAll<HTMLButtonElement>(".acct-sub-actions button");
    replace!.click();
    remove!.click();
    expect(open.mock.calls).toEqual([["f\u001fzai", "replace", replace], ["f\u001fzai", "remove", remove]]);
  });

  it("opens the key dialog of the picked computer to add a key it has none of", () => {
    const open = stubOpen();
    const host = show([subscription("g")]);
    row(host).click();
    const [add] = host.querySelectorAll<HTMLButtonElement>(".acct-sub-actions button");
    add!.click();
    expect(open).toHaveBeenCalledExactlyOnceWith("g\u001fzai", "add", add);
  });

  it("says that an offline computer is offline beside its key actions, and keeps them disabled", () => {
    const open = stubOpen();
    const host = show([offline("h")]);
    row(host).click();
    expect(main(host)).toContain("arch is offline.");
    const buttons = [...host.querySelectorAll<HTMLButtonElement>(".acct-sub-actions button")];
    expect(buttons.map((button) => button.textContent)).toEqual(["Replace…", "Remove…"]);
    expect(buttons.every((button) => button.disabled)).toBe(true);
    buttons.forEach((button) => button.click());
    expect(open).not.toHaveBeenCalled();
  });

  it("shows the plan's panel busy line, and no other, while a subscription's limits are read again", () => {
    const host = show([saved("o", { usage: planUsage({ refreshing: true }) })]);
    row(host).click();
    const lines = [...host.querySelectorAll(".acct-main .set-status")];
    expect(lines).toHaveLength(1);
    expect(lines[0].classList.contains("k-busy")).toBe(true);
    expect(lines[0].textContent).toBe("Updating… Previous values remain visible.");
  });

  it("the header's Add account closes the usage-key dialog and clears its notice", () => {
    const close = vi.spyOn(accountUsageKeys, "close");
    const clear = vi.spyOn(accountUsageKeys, "clearNotice");
    const setup = vi.spyOn(accountSetup, "open").mockResolvedValue(undefined);
    const host = show([subscription("m")]);
    const add = host.querySelector<HTMLButtonElement>(".acct-header-add")!;
    add.click();
    expect(close).toHaveBeenCalled();
    expect(clear).toHaveBeenCalled();
    expect(setup).toHaveBeenCalledExactlyOnceWith("add", add, "", "", "*");
  });

  it("shows the notice the store holds below the picked subscription's limits, in the core's words", () => {
    vi.spyOn(accountUsageKeys, "notice").mockReturnValue({ source: "Z.ai Coding Plan key saved on %1.", args: [{ kind: "verbatim", value: "arch" }] });
    const host = show([saved("k")]);
    row(host).click();
    expect(main(host)).toMatch(/Plan usage[\s\S]*Z\.ai Coding Plan key saved on arch\./);
    // The notice is the detail's last line, a success notice as the account-setup one is.
    expect(subscriptionDetail(host)?.lastElementChild?.textContent).toBe("Z.ai Coding Plan key saved on arch.");
    expect(subscriptionDetail(host)?.querySelector(":scope > .set-status.k-ok")?.textContent).toBe("Z.ai Coding Plan key saved on arch.");
  });

  it("mounts the key dialog for the store's prompt, whose confirmation reaches the store with the handle", async () => {
    const confirm = vi.spyOn(accountUsageKeys, "confirm").mockResolvedValue(undefined);
    vi.spyOn(accountUsageKeys, "prompt").mockReturnValue({ handle: "key-1", action: "add", id: "zai", name: PLAN, label: "", machine: "arch",
      origin: document.createElement("button") });
    const host = show([saved("i")]);
    await vi.dynamicImportSettled();
    expect(host.querySelector("dialog.dlg h2")?.textContent).toBe("Z.ai Coding Plan key on arch");
    type(host.querySelector<HTMLInputElement>("#ak-name")!, "Work");
    type(host.querySelector<HTMLInputElement>("#ak-key")!, "fixture-secret");
    submit(host);
    expect(confirm).toHaveBeenCalledExactlyOnceWith({ label: "Work", api_key: "fixture-secret" }, "key-1");
  });

  it("after add the focus rests on the subscription's row in the list", async () => {
    const plan = subscription("focus");
    vi.mocked(usageKeyOpen).mockResolvedValueOnce({
      handle: "focus-add", action: "add", id: "zai", name: PLAN, label: "", machine: "arch",
    });
    vi.mocked(usageKeyApply).mockResolvedValueOnce({ notices: [] });
    const host = show([plan]);
    const subscriptionRow = row(host);
    subscriptionRow.click();
    const add = host.querySelector<HTMLButtonElement>(".acct-sub-actions button")!;
    add.focus();
    add.click();
    await vi.waitFor(() => expect(host.querySelector("#ak-key")).not.toBeNull());
    type(host.querySelector<HTMLInputElement>("#ak-key")!, "fixture-secret");
    submit(host);
    await vi.waitFor(() => expect(host.querySelector("dialog.dlg")).toBeNull());
    expect(usageKeyOpen).toHaveBeenCalledWith(plan.key, "add");
    expect(usageKeyApply).toHaveBeenCalledWith("focus-add", { label: "", api_key: "fixture-secret" });
    expect(add.isConnected).toBe(true);
    expect(document.activeElement).toBe(subscriptionRow);
  });
});
