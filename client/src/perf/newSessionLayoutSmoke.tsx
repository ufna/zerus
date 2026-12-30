// Run scripts/new-session-layout-smoke.html on the client Vite server.
// Use real browser layout. The synthetic store never starts a session.
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { applySkin, skin } from "../skin/runtime";
import { setup, folder, project } from "../store/newSessionFake";
import type { NewSessionState } from "../store/newSession";
import "../ui/styles/base.css";
import "../ui/styles/app.css";
import "../ui/styles/sessions.css";
import "../ui/styles/detail.css";
import "../ui/styles/client.css";
import "../ui/styles/priority.css";
import { NewSessionForm } from "../ui/sessions/NewSessionDialog";
import { createConfirm } from "../ui/sessions/newsession-view";

const frame = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
const failures: string[] = [];
const controls = [".ns-dlg", "#ns-project", "#ns-computer", ".ns-source .ns-seg", "#ns-worktree-options",
  ".ns-filters .ns-search", "#ns-account", "#ns-name", ".ns-model-slot", "#ns-advanced", ".ns-start"];

function bounds(selector: string) {
  const box = document.querySelector(selector)!.getBoundingClientRect();
  return [box.x, box.y, box.width, box.height];
}

async function run() {
  const t = setup(world => {
    world.projects = Array.from({ length: 40 }, (_, i) =>
      project("project-" + i, i === 1 ? "Long project ".repeat(10) : "Project " + i,
        [folder("local", "", "/fixture/project-" + i)], { is_default: !i }));
  });
  await t.open({ agent: "codex", project: "project-0" });
  const base: NewSessionState = { ...t.state(), agent: "codex", error: "", accountStatus: "",
    form: { ...t.state().form!, worktree_target: "/fixture/work-branch", automatic: true },
    launchCatalog: {
      defaults: { model: "sample", effort: "high" }, provider_defaults: { model: "", effort: "" }, effort_supported: true,
      models: [{ id: "sample", label: "Sample", effort_options: ["high"] }, { id: "basic", label: "Basic", effort_options: [] }],
    },
  };
  const cases: Record<string, Partial<NewSessionState>> = {
    loading: { project: 1, form: undefined, accounts: [], account: -1, folderPath: "", accountStatus: "Loading accounts…", launchCatalog: undefined },
    folder: { project: 2, form: { ...base.form!, automatic: false, worktree_target: "", preview: { source: "Choose a folder." } } },
    outside: { form: { ...base.form!, worktree_target: "/work/" + "long/".repeat(45), outside_project: true,
      preview: { source: "This folder is outside the project.\nStarting here will add it to this project." } } },
    clone: { repository: true, form: { ...base.form!, start_text: { source: "Clone and start" } } },
    project: { repository: true, newProjectRow: true, newProjectVisible: true },
    account: { agent: "claude", manualPriority: true, priorityHint: "Manual choice", hiddenAgents: true },
    warning: { priorityHint: "Project order", agentChange: "At a usage limit the agent may change from Codex to Claude." },
    unavailable: { computers: [], computer: -1, noMachine: true, error: "Offline. ".repeat(30) },
    invalid: { form: { ...base.form!, name_problem: { source: "Invalid session name" } } },
    waiting: { optionsLoading: true, launchCatalog: undefined },
    failed: { optionsError: "Catalog unavailable. ".repeat(12), launchCatalog: undefined },
    effort: { launchOptions: { ...base.launchOptions, model: "basic" } },
  };
  applySkin(skin());
  const dialog = document.querySelector("dialog")!;
  const [state, setState] = createSignal(base), [popup, setPopup] = createSignal<string>();
  render(() => <NewSessionForm s={state} popup={popup} setPopup={setPopup} confirm={createConfirm()} />, dialog);
  dialog.showModal();
  await Promise.all(dialog.getAnimations().map(animation => animation.finished));
  await document.fonts.ready;
  const body = dialog.querySelector(".ns-body")!;
  for (const width of [660, 540, 360]) {
    dialog.style.width = width + "px";
    dialog.style.minWidth = "0";
    setState(base);
    await frame();
    const initial = controls.map(bounds), model = bounds("#ns-codex-model");
    const projectButton = dialog.querySelector<HTMLButtonElement>("#ns-project")!;
    projectButton.click();
    projectButton.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await frame();
    const list = dialog.querySelector("#ns-project-list")!;
    const last = list.querySelector(".active")!.getBoundingClientRect();
    if (last.bottom > list.getBoundingClientRect().bottom + 1 || body.scrollWidth > body.clientWidth || body.scrollTop)
      failures.push(`${width} project navigation moved the form or hid the selected option`);
    projectButton.click();
    for (const [name, patch] of Object.entries(cases)) {
      setState({ ...base, ...patch });
      await frame();
      const check = (selector: string, before: number[]) => {
        if (bounds(selector).some((n, i) => Math.abs(n - before[i]) > 0.5)) failures.push(`${width} ${name} moved ${selector}`);
      };
      controls.forEach((selector, i) => check(selector, initial[i]));
      if (name === "effort") check("#ns-codex-model", model);
      if (body.scrollWidth > body.clientWidth || body.scrollTop) failures.push(`${width} ${name} scrolled the form`);
    }
  }
  if (t.world.creating().length) failures.push("Unexpected launch command");
}

void run().catch(error => failures.push(String(error))).finally(() => {
  const result = JSON.stringify({ failures });
  document.title = failures.length ? "FAIL " + result : "PASS";
  (window as Window & { webkit?: { messageHandlers: { result: { postMessage(text: string): void } } } })
    .webkit?.messageHandlers.result.postMessage(result);
});
