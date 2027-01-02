"use strict";
// This page prepares a draft in memory. It has no connection to a team or an operator.
(() => {
  const $ = id => document.getElementById(id);
  const bytes = value => new TextEncoder().encode(value).length;
  const length = value => [...value].length;
  const format = "whitewh.team/1", limit = 65536;
  const pipelines = ["code", "docs", "check", "release", "none", "solo", "desktop"];
  const steps = ["start", "members", "plan", "review"];
  let language = /^ru(-|$)/i.test(navigator.language) ? "ru" : "en";
  const t = (en, ru) => language === "ru" ? ru : en;
  const pipelineHelp = value => ({
    code: t("Review → Test → Lead. Test records a session’s report.", "Рецензия → Тест → Руководитель. Тест фиксирует ответ участника."),
    docs: t("Review. A passing review accepts the work.", "Рецензия. Положительная оценка означает приёмку."),
    check: t("Lead. The lead makes the final decision.", "Руководитель. Решение принимает руководитель."),
    release: t("Review → Build → Lead. Requires the kit’s build tools.", "Рецензия → Сборка → Руководитель. Нужны инструменты сборки из комплекта."),
    none: t("No checks. The worker’s pass accepts the task immediately.", "Без проверок. Задача принимается сразу после положительного ответа исполнителя."),
    solo: t("Self-check → Your decision. One session completes both steps.", "Самопроверка → Ваше решение. Исполнитель сам проверяет работу."),
    desktop: t("Review → Manual build evidence → Lead. You record the result.", "Рецензия → Ручное подтверждение сборки → Руководитель. Вы вносите результат.")
  })[value];
  const options = () => ({
    blank: [t("Blank plan", "Чистый план"), t("Start with one task", "Начните с одной задачи"), "M5 12h14M12 5v14"],
    feature: [t("Feature", "Новая функция"), t("Build, test and document", "Код, тесты и описание"), "M8 6l-6 6 6 6M16 6l6 6-6 6M14 4l-4 16"],
    docs: [t("Documentation", "Документация"), t("Research and peer review", "Исследование и рецензия"), "M5 3h10l4 4v14H5zM14 3v5h5M9 12h6M9 16h6"],
    release: [t("Release", "Выпуск"), t("Review with build evidence", "Рецензия и результат сборки"), "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5M12 12v10M8 5l9 5"],
    game: [t("Game project", "Игровой проект"), t("Two tasks in one folder", "Две задачи в одной папке"), "M8 6h8c3 0 4 2 5 7l1 4c0 3-3 4-5 1l-2-2H9l-2 2c-2 3-5 2-5-1l1-4c1-5 2-7 5-7ZM6 11h4m-2-2v4m7-2h.2m2-2h.2"],
    queue: [t("Support queue", "Открытая очередь"), t("Keep accepting new tasks", "Приём новых задач"), "M4 5h16M4 11h9M4 17h6m8-3v7m-3.5-3.5h7"]
  });
  const task = (text = "", owner = 2, pipeline = "docs", minutes = 30, deps = [], criteria = "") =>
    ({text, criteria, owner, pipeline, minutes, deps});
  const phase = (name, ...tasks) => ({name, barrier: true, tasks});
  function template(id) {
    const lead = t("Lead", "Руководитель"), reviewer = t("Reviewer", "Рецензент");
    const members = [lead, t("Worker A", "Исполнитель А"), t("Worker B", "Исполнитель Б"), reviewer];
    const create = (name, goal, ...phases) => ({format, name, goal, members, phases});
    if (id === "blank") return create("", "", phase(t("First phase", "Первый этап"), task()));
    if (id === "queue") {
      members[1] = t("Responder", "Дежурный");
      members[2] = t("Analyst", "Аналитик");
      return {...create(t("Support queue", "Дежурная смена"),
        t("Investigate requests and verify each response", "Разбирать запросы и проверять ответы"),
        phase(t("Incoming requests", "Новые запросы"),
          task(t("Check the last handover", "Проверить отчёт прошлой смены"), 2, "docs", 10, [],
            t("List open issues", "Перечислить открытые вопросы")))), intake:"free"};
    }
    if (id === "game") {
      members[1] = t("Gameplay", "Механика");
      members[2] = t("Interface", "Интерфейс");
      return create(t("Game score", "Игровой счёт"),
        t("Show each completed round in the score", "Начислять очки за завершённые раунды"),
        phase(t("Shared project", "Общий проект"),
          task(t("Update scoring in score.c only", "Изменить подсчёт очков только в score.c"), 2, "code", 30, [],
            t("Each round adds one point", "Один раунд даёт одно очко")),
          task(t("Show the score in hud.c only", "Вывести счёт только в hud.c"), 3, "code", 20, [],
            t("Handle an empty score", "Показать нулевой счёт"))));
    }
    if (id === "feature") {
      members[1] = t("Developer", "Разработчик");
      members[2] = t("Writer", "Автор");
      return create(t("Search team", "Команда поиска"),
        t("Help readers find a saved note by title", "Дать читателям поиск заметок по заголовку"),
        phase(t("Implementation", "Разработка"),
          task(t("Add title search", "Добавить поиск по заголовку"), 2, "code", 45, [],
               t("Cover an empty query", "Учесть пустой запрос")),
          task(t("Draft the search guide", "Написать инструкцию по поиску"), 3, "docs", 20)),
        phase(t("Hand-off", "Передача"),
          task(t("Verify the guide against the new search", "Сверить инструкцию с новым поиском"), 3, "check", 15, [1, 2])));
    }
    if (id === "docs") {
      members[1] = t("Researcher", "Исследователь");
      members[2] = t("Editor", "Редактор");
      return create(t("Field notes", "Заметки"), t("Prepare a short reference with checked sources", "Подготовить справку с проверенными источниками"),
        phase(t("Research", "Исследование"),
          task(t("Gather three examples", "Собрать три примера"), 2, "docs", 25, [],
               t("Cite each source", "Указать источники")),
          task(t("Write the reference", "Подготовить справку"), 3, "docs", 35, [1]),
          task(t("Check the final citations", "Проверить все ссылки"), 2, "check", 15, [2])));
    }
    return create(t("Release team", "Команда выпуска"), t("Review one release candidate and its build evidence", "Проверить кандидат на выпуск и результат сборки"),
      phase(t("Preparation", "Подготовка"),
        task(t("Summarize changes for this release", "Описать изменения выпуска"), 3, "docs", 20)),
      phase(t("Verification", "Проверка"),
        task(t("Prepare the candidate commit", "Подготовить коммит для выпуска"), 2, "release", 40, [1],
             t("Record the exact version", "Указать версию"))));
  }

  let selected = "feature", data = template(selected);
  let step = 0, group = 0, current = 0, dirty = false, pristine = true, reviewed = null;
  let findings = true, desktopKey = "", operationLimit = "128";
  const tasks = plan => plan.phases.flatMap(p => p.tasks);
  const all = () => tasks(data);
  const names = () => t(["Team", "Members", "Tasks", "Review"], ["Команда", "Участники", "Задачи", "Проверка"]);
  const role = i => i === 0 ? t("Lead", "Руководитель") :
    i === data.members.length - 1 ? t("Reviewer", "Рецензент") : t("Worker", "Исполнитель");
  const phaseLabel = n => t("Phase ", "Этап ") + n;
  const workerName = slot => slot + "  /  " + data.members[slot - 1];
  const untitled = () => t("Untitled task", "Задача без названия");
  const mins = n => n + t(" min", " мин");
  const sizeText = (n, max) => n + " / " + max + t(" bytes", " байт");
  const fail = () => { throw new Error("plan"); };
  const require = ok => { if (!ok) fail(); };
  const integer = (n, min, max) => Number.isInteger(n) && n >= min && n <= max;
  const plain = (s, max, empty = false) => typeof s === "string" && (empty || s.length > 0) &&
    s.trim() === s && length(s) <= max && !/[\p{C}\p{Z}]/u.test(s.replaceAll(" ", ""));
  const shape = (obj, keys) => obj && typeof obj === "object" && !Array.isArray(obj) &&
    Object.keys(obj).length === keys.length && keys.every(key => Object.hasOwn(obj, key));
  // Validate structure before binding a file to any UI fields.
  function decode(raw) {
    const value = JSON.parse(raw);
    const rootKeys = ["format", "name", "goal", "members", "phases"];
    if (value?.intake === "free") rootKeys.push("intake");
    require(shape(value, rootKeys) && value.format === format);
    require(Array.isArray(value.members) && integer(value.members.length, 3, 16));
    require(Array.isArray(value.phases) && integer(value.phases.length, 1, 8));
    let count = 0, fields = rootKeys.length;
    for (const p of value.phases) {
      require(shape(p, ["name", "barrier", "tasks"]) && typeof p.barrier === "boolean" &&
        Array.isArray(p.tasks) && integer(p.tasks.length, 1, 64 - count));
      fields += 3;
      for (const item of p.tasks) {
        const keys = ["text", "criteria", "owner", "pipeline", "minutes", "deps"];
        if (Object.hasOwn(item, "details")) keys.push("details");
        require(shape(item, keys));
        fields += keys.length;
        require(Array.isArray(item.deps) && item.deps.length <= 8);
        count++;
      }
    }
    // JSON.parse collapses duplicate keys and converts floats to Numbers.
    // In this fixed schema each field contributes exactly one unquoted colon.
    const tokens = raw.replace(/"(?:\\.|[^"\\])*"/g, "");
    require(tokens.split(":").length - 1 === fields);
    require((tokens.match(/-?[0-9][.eE0-9+-]*/g) || []).every(n => /^[1-9][0-9]{0,3}$/.test(n)));
    require(!issues(value).length);
    return value;
  }

  function issues(plan) {
    const list = [];
    let section = 0, p = 0, k = 0, n = 0;
    const check = (ok, field, reason) => { if (!ok) list.push({section, p, k, field, reason}); };
    const valid = max => t("Use 1–", "Введите 1–") + max + t(" printable characters without outer spaces.",
      " печатных символов без пробелов по краям.");
    check(plain(plan.name, 48), "name", valid(48));
    check(plain(plan.goal, 96) && bytes(plan.goal) <= 120, "goal",
      t("Use a short goal of 1–96 characters and up to 120 UTF-8 bytes.", "Цель должна занимать 1–96 символов и до 120 байт в UTF-8."));
    section = 1;
    plan.members.forEach((name, i) => {
      check(plain(name, 24), "member-" + i, valid(24));
      check(plan.members.indexOf(name) === i, "member-" + i,
        t("Give every slot a different label.", "У каждого слота должно быть своё название."));
    });
    section = 2;
    for (const item of plan.phases) {
      k = 0;
      check(plain(item.name, 48), "phaseName", valid(48));
      check(p !== 0 || item.barrier === true, "barrier", t("The first phase has a barrier.", "Первый этап начинается с барьера."));
      for (const job of item.tasks) {
        n++;
        check(plain(job.text, 96), "text", valid(96));
        check(plain(job.criteria, 96, true), "criteria", t("Use up to 96 printable characters.", "Укажите до 96 печатных символов."));
        const short = typeof job.text === "string" && typeof job.criteria === "string"
          ? bytes(job.text + job.criteria) : Infinity;
        check(short <= 384, "criteria", t("Assignment and acceptance together must fit in 384 UTF-8 bytes.",
          "Задание и критерий вместе должны занимать до 384 байт в UTF-8."));
        if (Object.hasOwn(job, "details")) {
          check(plain(job.details, 480) && bytes(job.details) <= 480, "details",
            t("Use one printable line with no outer spaces, up to 480 UTF-8 bytes.",
              "Введите одну строку без пробелов по краям, до 480 байт в UTF-8."));
          check(typeof job.details === "string" && short + bytes(job.details) <= 768, "details",
            t("Assignment, acceptance and details together must fit in 768 UTF-8 bytes.",
              "Задание, критерий и подробности вместе должны занимать до 768 байт в UTF-8."));
        }
        check(integer(job.owner, 2, plan.members.length - 1), "owner", t("Choose a worker slot.", "Выберите исполнителя."));
        check(pipelines.includes(job.pipeline), "pipeline", t("Choose a pipeline.", "Выберите процесс."));
        check(integer(job.minutes, 1, 1440), "minutes", t("Use 1–1440 whole minutes.", "Введите целое число от 1 до 1440 минут."));
        check(job.deps.length <= 8 && job.deps.every((id, i) => integer(id, 1, n - 1) && (!i || job.deps[i-1] < id)),
          "deps", t("Choose up to eight earlier tasks.", "Выберите до восьми предыдущих задач."));
        k++;
      }
      p++;
    }
    if (bytes(JSON.stringify(plan)) > limit) {
      list.push({section: 2, p: 0, k: 0, field: "text", reason: t("Shorten the plan to fit in 64 KiB.",
        "Сократите план до 64 КиБ.")});
    }
    return list;
  }

  // All proposal values go through text nodes or native form properties.
  function el(parent, tag, value, cls) {
    const node = document.createElement(tag);
    if (value !== undefined) node.textContent = value;
    if (cls) node.className = cls;
    parent.append(node);
    return node;
  }
  function button(parent, label, action, cls) {
    const node = el(parent, "button", label, cls);
    node.onclick = action;
    return node;
  }
  function icon(parent, d) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(ns, "path");
    path.setAttribute("d", d);
    svg.append(path);
    parent.append(svg);
  }
  function alertUser(reason = "") {
    $("alert").hidden = !reason;
    $("alert").textContent = reason;
  }
  function change() {
    pristine = false;
    dirty = true;
    reviewed = null;
    alertUser();
    update();
  }
  function label(parent, caption, id) {
    const field = el(parent, "div", undefined, "field");
    el(field, "label", caption).htmlFor = id;
    return field;
  }
  function input(parent, caption, id, value, commit, numeric = false) {
    const field = label(parent, caption, id);
    const node = el(field, "input");
    node.id = id;
    node.autocomplete = "off";
    node.required = true;
    if (numeric) {
      node.type = "number";
      node.min = 1;
      node.max = 1440;
      node.step = 1;
    } else {
      node.type = "text";
      node.maxLength = 256;
    }
    node.value = value ?? "";
    node.oninput = () => {
      commit(numeric ? node.valueAsNumber : node.value);
      change();
    };
    return node;
  }
  function instruction(parent, caption, id, job, placeholder) {
    // Keep pasted line breaks and overlong text visible for correction.
    // A single-line input would silently remove newlines.
    const node = el(label(parent, caption, id), "textarea");
    node.id = id;
    node.autocomplete = "off";
    node.rows = id === "details" ? 3 : 1;
    node.required = id === "text";
    node.placeholder = placeholder;
    node.value = job[id] ?? "";
    node.oninput = () => {
      if (id === "details" && !node.value) delete job.details;
      else job[id] = node.value;
      change();
    };
    counter(node, id + "Size");
    node.setAttribute("aria-describedby", id + "Size " + (id === "details" ? "totalBudget" : "budget"));
  }
  function select(parent, caption, id, values, value, commit) {
    const field = label(parent, caption, id);
    const node = el(field, "select");
    node.id = id;
    for (const [key, name] of values) el(node, "option", name).value = String(key);
    node.value = String(value);
    node.onchange = () => {
      commit(node.value);
      change();
    };
    return node;
  }
  function counter(node, id) {
    const span = el(node.parentNode, "small", "", "counter");
    span.id = id;
    node.setAttribute("aria-describedby", id);
  }
  function ask(question, reason, action, onYes) {
    $("confirm").className = "";
    $("accept").disabled = false;
    $("question").textContent = question;
    $("reason").textContent = reason;
    $("choice").replaceChildren();
    $("accept").textContent = action;
    $("accept").onclick = () => {
      $("confirm").close();
      onYes();
    };
    $("confirm").showModal();
    $("question").tabIndex = -1;
    $("question").focus({preventScroll:true});
    $("confirm").scrollTop = 0;
  }
  function usePlan(plan, source, index = 0) {
    pristine = !!source;
    selected = source;
    data = plan;
    group = current = 0;
    dirty = false;
    go(index);
  }
  function pick(id) {
    if (selected === id && pristine) return;
    const apply = () => usePlan(template(id), id);
    if (pristine) apply();
    else ask(t("Replace this draft?", "Заменить черновик?"),
      t("The template replaces the team, members and all tasks in this tab.",
        "Шаблон заменит команду, участников и все задачи в этой вкладке."),
      t("Use template", "Выбрать шаблон"), apply);
  }
  function start(area) {
    const panel = el(area, "section", undefined, "panel");
    el(panel, "h2", t("Choose a starting point", "Выберите шаблон"));
    const grid = el(panel, "div", undefined, "templates");
    for (const [key, [title, detail, path]] of Object.entries(options())) {
      const tile = button(grid, "", () => pick(key), "template");
      tile.id = "template-" + key;
      tile.setAttribute("aria-pressed", String(selected === key));
      icon(tile, path);
      const label = el(tile, "span");
      el(label, "strong", title);
      el(label, "small", detail);
    }
    const name = input(panel, t("Team name", "Название команды"), "name", data.name, v => data.name = v);
    name.placeholder = t("Give the team a short name", "Короткое название команды");
    counter(name, "nameSize");
    const goal = input(panel, t("Goal", "Цель"), "goal", data.goal, v => data.goal = v);
    goal.placeholder = t("What should be ready when the work is done?", "Какой результат должна получить команда?");
    counter(goal, "goalSize");
    el(panel, "p", t("The goal gives members context. Write exact instructions on each task.",
      "Цель задаёт контекст. Конкретные инструкции добавьте в задачи."), "hint");
    if (selected === "game") {
      el(panel, "p", t("Replace the sample filenames and choose a shared folder at installation. Both tasks default to code. Test records an agent’s report.",
        "Замените имена файлов из примера и выберите общую папку при установке. По умолчанию обе задачи используют code. На этапе Test агент сообщает результат проверки."), "hint");
      el(panel, "p", t("For a measured Build, choose release and attach the kit on Linux or macOS (examples/whitewh/console.md). For both checks, save Review → Test → Build → Lead in Designer → Pipeline catalog. Apply it via Change pipeline before phase approval. In the desktop app, choose desktop for manual verification.",
        "Для сборки (Build) по рецепту выберите release и подключите инструменты на Linux или macOS (examples/whitewh/console.md). Для обеих проверок сохраните процесс Review → Test → Build → Lead в Designer → Pipeline catalog. До одобрения этапа назначьте его задачам через Change pipeline. Для ручной проверки сборки в приложении выберите desktop."), "hint");
    }
    const mode = el(panel, "label", undefined, "barrier");
    const intake = el(mode, "input");
    intake.type = "checkbox";
    intake.id = "freeIntake";
    intake.checked = data.intake === "free";
    intake.onchange = () => {
      if (intake.checked) data.intake = "free";
      else delete data.intake;
      change();
    };
    el(mode, "span", t("Keep the last phase open for new tasks (Free). By default you approve each addition.",
      "Оставить последний этап открытым для новых задач (Free). По умолчанию вы одобряете каждое добавление."));
    planningActions(panel, false);
    overview(area);
  }
  function overview(parent) {
    const aside = el(parent, "aside", undefined, "panel side");
    const bar = el(aside, "div", undefined, "line");
    el(bar, "h2", t("Plan overview", "Обзор плана"));
    el(bar, "span", selected ? options()[selected][0] : t("Imported", "Из файла"), "badge");
    const totals = el(aside, "div", undefined, "totals");
    const jobs = all();
    for (const [label, value] of [
      [t("Members", "Участники"), data.members.length], [t("Phases", "Этапы"), data.phases.length],
      [t("Tasks", "Задачи"), jobs.length], [t("Planned work", "Оценка"), mins(jobs.reduce((sum,j) => sum + (j.minutes || 0), 0))]
    ]) {
      const box = el(totals, "div");
      el(box, "strong", value);
      el(box, "small", label);
    }
    el(aside, "h3", t("Phase order", "Порядок этапов"));
    const order = el(aside, "ol", undefined, "order");
    data.phases.forEach((p, i) => {
      const row = el(order, "li");
      el(row, "span", p.name || phaseLabel(i + 1));
      el(row, "small", String(p.tasks.length) + t(p.tasks.length === 1 ? " task" : " tasks", " зад."));
    });
    let note = t("Only labels and tasks go into this plan. Keep passwords and account details out.",
      "В плане нужны названия и задачи. Не указывайте пароли или данные аккаунтов.");
    if (step === 1) note = t("Slot order matters. Check that the selected workers can see each other’s outputs before approving.",
      "Порядок слотов важен. Перед одобрением проверьте, доступны ли участникам результаты работы друг друга.");
    if (jobs.some(job => job.pipeline === "release")) note = pipelineHelp("release");
    el(aside, "p", note, "callout");
  }
  function workers(except) {
    return data.members.slice(1, -1).map((_, i) => [i+2, workerName(i+2)]).filter(([slot]) => slot !== except);
  }
  function removeWorker(slot) {
    const assigned = all().filter(job => job.owner === slot).length;
    const other = workers(slot);
    let move = other[0][0];
    const reason = t("Later slots will be renumbered.", "Номера следующих слотов изменятся.") +
      (assigned ? t(" Tasks to reassign: ", " Задач для переназначения: ") + assigned : "");
    ask(t("Remove worker ", "Удалить исполнителя ") + workerName(slot) + "?", reason,
      t("Remove worker", "Удалить исполнителя"), () => {
        for (const job of all()) {
          if (job.owner === slot) job.owner = move;
          if (job.owner > slot) job.owner--;
        }
        data.members.splice(slot - 1, 1);
        refresh("member-" + (slot - 1));
      });
    if (assigned) {
      const field = el($("choice"), "div", undefined, "field");
      el(field, "label", t("Assign these tasks to", "Передать эти задачи")).htmlFor = "reassign";
      const choice = el(field, "select");
      choice.id = "reassign";
      for (const [n, name] of other) el(choice, "option", name).value = n;
      choice.onchange = () => { move = Number(choice.value); };
    }
  }
  function members(area) {
    const panel = el(area, "section", undefined, "panel members");
    const line = el(panel, "div", undefined, "line");
    el(line, "h2", t("Ordered slots", "Порядок слотов"));
    el(line, "small", data.members.length + " / 16");
    el(panel, "p", t("Give each slot a unique label of up to 24 characters. Keep at least one worker.",
      "Дайте каждому слоту уникальное название до 24 символов. Нужен хотя бы один исполнитель."), "hint");
    data.members.forEach((name, i) => {
      const row = el(panel, "div", undefined, "member");
      el(row, "span", String(i+1).padStart(2, "0"), "slot");
      el(row, "label", role(i)).htmlFor = "member-" + i;
      const node = input(row, role(i) + " " + (i+1), "member-" + i, name, v => data.members[i] = v);
      node.setAttribute("aria-label", role(i) + " " + (i+1));
      if (i && i < data.members.length - 1) {
        const remove = button(row, "×", () => removeWorker(i+1), "remove");
        remove.disabled = data.members.length <= 3;
        remove.title = t("Remove worker ", "Удалить исполнителя ") + (i+1);
        remove.setAttribute("aria-label", remove.title);
      }
    });
    const add = button(panel, t("+ Add worker", "+ Добавить исполнителя"), () => {
      let i = data.members.length - 1;
      let name;
      do { name = t("Worker ", "Исполнитель ") + i++; } while (data.members.includes(name));
      data.members.splice(data.members.length - 1, 0, name);
      refresh("member-" + (data.members.length-2));
    }, "add");
    add.id = "addWorker";
    add.disabled = data.members.length >= 16;
    overview(area);
  }

  // Numbering is positional. Move references with the task objects, never with old row numbers.
  function restructure(edit) {
    const before = all();
    edit();
    const ids = new Map(all().map((job, i) => [job, i + 1]));
    for (const job of before) {
      if (ids.has(job)) job.deps = job.deps.map(n => ids.get(before[n-1])).filter(Boolean);
    }
    data.phases[0].barrier = true;
    refresh("text");
  }
  function erase(whole) {
    const jobs = all(), phase = data.phases[group];
    const removed = new Set(whole ? phase.tasks : [phase.tasks[current]]);
    const affected = jobs.flatMap((job, i) => !removed.has(job) && job.deps.some(id => removed.has(jobs[id - 1])) ? ["#" + (i+1)] : []);
    const question = whole ? t("Remove this phase and its tasks?", "Удалить этап и его задачи?") :
      t("Remove task #", "Удалить задачу №") + (jobs.indexOf(phase.tasks[current]) + 1) + "?";
    const reason = t("Later tasks will be renumbered.", "Номера следующих задач изменятся.") +
      (affected.length ? t(" This removes prerequisites from ", " Зависимости изменятся у задач ") + affected.join(", ") + "." : "");
    ask(question, reason, t("Remove", "Удалить"), () => restructure(() => {
      if (whole) {
        data.phases.splice(group, 1);
        group = Math.min(group, data.phases.length - 1);
        current = 0;
      } else {
        phase.tasks.splice(current, 1);
        current = Math.min(current, phase.tasks.length - 1);
      }
    }));
  }
  function outline(area, jobs) {
    const panel = el(area, "section", undefined, "panel outline");
    const line = el(panel, "div", undefined, "line");
    el(line, "h2", t("Phases", "Этапы"));
    el(line, "small", data.phases.length + " / 8");
    const list = el(panel, "div", undefined, "task-list");
    let id = 0;
    data.phases.forEach((phase, i) => {
      const row = el(list, "div", undefined, "branch");
      const heading = el(row, "h3");
      el(heading, "span", "P" + (i+1));
      el(heading, "b", phase.name || phaseLabel(i+1)).id = "phase-" + i;
      phase.tasks.forEach((job, j) => {
        id++;
        const node = button(row, "", () => {
          group = i;
          current = j;
          draw();
          $("text").focus({preventScroll: true});
          $("editor").scrollIntoView({block: "nearest"});
        });
        node.id = "task-" + id;
        if (group === i && current === j) node.setAttribute("aria-current", "true");
        el(node, "small", "#" + id);
        el(node, "span", job.text || untitled());
      });
      const more = button(row, t("+ Add task", "+ Добавить задачу"), () => restructure(() => {
        group = i;
        current = phase.tasks.length;
        phase.tasks.push(task("", 2 + jobs.length % (data.members.length-2)));
      }), "more");
      more.id = "addTask-" + i;
      more.disabled = jobs.length >= 64;
    });
    const add = button(panel, t("+ Add phase", "+ Добавить этап"), () => restructure(() => {
      group = data.phases.length;
      current = 0;
      data.phases.push(phase(phaseLabel(group+1), task()));
    }), "add");
    add.id = "addPhase";
    add.disabled = jobs.length >= 64 || data.phases.length >= 8;
  }
  function prerequisites(panel, job, prior) {
    const field = el(panel, "fieldset");
    field.id = "deps";
    el(field, "legend", t("Prerequisites", "Предшественники"));
    if (!prior.length) {
      el(field, "small", t("The first task has no prerequisites.", "У первой задачи нет предшественников."));
      return;
    }
    const note = el(field, "small");
    const area = el(field, "div", undefined, "links");
    const boxes = [];
    function sync() {
      note.textContent = t("Choose up to eight earlier tasks. ", "Выберите до восьми предыдущих задач. ") + job.deps.length + " / 8";
      for (const box of boxes) box.disabled = job.deps.length === 8 && !box.checked;
    }
    prior.forEach((item, i) => {
      const row = el(area, "label");
      const box = el(row, "input");
      box.type = "checkbox";
      box.value = String(i+1);
      box.checked = job.deps.includes(i+1);
      boxes.push(box);
      el(row, "span", "#" + (i+1) + "  " + (item.text || untitled()));
      box.onchange = () => {
        job.deps = boxes.filter(b => b.checked).map(b => Number(b.value));
        sync();
        change();
      };
    });
    sync();
  }
  function plan(area) {
    const jobs = all(), phase = data.phases[group], job = phase.tasks[current], id = jobs.indexOf(job)+1;
    outline(area, jobs);
    const panel = el(area, "section", undefined, "panel editor");
    panel.id = "editor";
    let line = el(panel, "div", undefined, "line");
    el(line, "h2", phaseLabel(group+1));
    button(line, t("Remove phase", "Удалить этап"), () => erase(true), "remove").disabled = data.phases.length <= 1;
    input(panel, t("Phase name", "Название этапа"), "phaseName", phase.name, v => phase.name = v);
    const row = el(panel, "label", undefined, "barrier");
    const barrier = el(row, "input");
    barrier.type = "checkbox";
    barrier.id = "barrier";
    barrier.checked = phase.barrier;
    barrier.disabled = !group;
    barrier.onchange = () => { phase.barrier = barrier.checked; change(); };
    el(row, "span", !group ? t("First phase always starts with a barrier.", "Первый этап всегда начинается с барьера.") :
      t("Wait for all earlier phases. Clear for parallel work.", "Ждать все предыдущие этапы. Снимите отметку для параллельной работы."));
    line = el(panel, "div", undefined, "line divider");
    el(line, "h2", t("Task #", "Задача №") + id);
    const eraseTask = button(line, t("Remove task", "Удалить задачу"), () => erase(false), "remove");
    eraseTask.disabled = phase.tasks.length === 1;
    if (eraseTask.disabled) eraseTask.title = t("Keep one task per phase.", "На каждом этапе нужна хотя бы одна задача.");
    instruction(panel, t("Assignment", "Задание"), "text", job,
      t("What should the worker do?", "Что нужно сделать?"));
    instruction(panel, t("Acceptance criteria (optional)", "Критерий приёмки (необязательно)"), "criteria", job,
      t("How can someone verify it?", "Как проверить результат?"));
    el(panel, "small", "", "hint").id = "budget";
    instruction(panel, t("Details (optional)", "Подробности (необязательно)"), "details", job,
      t("Add context, files or constraints in one line", "Укажите контекст, файлы или ограничения в одну строку"));
    el(panel, "small", "", "hint").id = "totalBudget";
    const controls = el(panel, "div", undefined, "controls");
    select(controls, t("Worker", "Исполнитель"), "owner", workers(), job.owner, v => job.owner = Number(v));
    input(controls, t("Minutes", "Минуты"), "minutes", job.minutes, v => job.minutes = v, true);
    select(controls, t("Pipeline", "Процесс"), "pipeline", pipelines.map(p => [p,p]), job.pipeline, v => job.pipeline = v);
    el(panel, "p", "", "hint").id = "meaning";
    prerequisites(panel, job, jobs.slice(0, id-1));
  }
  function review(area) {
    const panel = el(area, "section", undefined, "panel review");
    el(panel, "h2", data.name);
    el(panel, "p", data.goal);
    planningActions(panel, true);
    const members = el(panel, "div", undefined, "roster");
    data.members.forEach((name, i) => {
      const label = name === role(i) ? name : role(i) + "  /  " + name;
      el(members, "span", (i+1) + "  /  " + label);
    });
    const jobs = all();
    const unused = data.members.slice(1, -1).filter((_, i) => !jobs.some(job => job.owner === i + 2));
    if (unused.length) {
      el(panel, "p", t("No work assigned to ", "Нет заданий у следующих участников — ") + unused.join(", ") +
        t(". They may still run tests.", ". Они могут участвовать в тестировании."), "hint");
    }
    let n = 0;
    for (const [i, p] of data.phases.entries()) {
      const caption = el(panel, "div", undefined, "line divider");
      el(caption, "h2", "P" + (i+1) + "  /  " + p.name);
      el(caption, "span", p.barrier ? t("Barrier", "Барьер") : t("Parallel", "Параллельно"), "badge");
      if (data.intake === "free" && i === data.phases.length - 1) {
        el(panel, "p", t("Free queue. This phase stays open after all tasks finish. You can close intake in Phases.",
          "Открытая очередь. Этап останется открытым, когда все задачи завершатся. Закрыть приём можно в Phases."), "hint");
      }
      for (const job of p.tasks) {
        const card = el(panel, "article");
        el(card, "strong", "#" + (++n) + "  " + job.text, "instruction");
        if (job.criteria) el(card, "p", t("Accept when  /  ", "Критерий  /  ") + job.criteria, "instruction");
        else el(card, "p", t("Acceptance criteria are missing.", "Нет критерия приёмки."), "warn");
        if (job.details) el(card, "p", t("Details  /  ", "Подробности  /  ") + job.details, "instruction");
        el(card, "small", [workerName(job.owner), mins(job.minutes), job.pipeline].join("  /  "));
        if (job.deps.length) el(card, "small", t("After ", "После ") + job.deps.map(id => "#" + id).join(", "));
        el(card, "p", pipelineHelp(job.pipeline), job.pipeline === "none" || job.pipeline === "release" ? "warn" : "hint");
      }
    }
    reviewed = JSON.stringify(data);
    const side = el(area, "aside", undefined, "panel side");
    const measured = jobs.some(job => job.pipeline === "release");
    el(side, "h2", t("Install in Zerus", "Установка в Zerus"));
    if (extendedMessages(data)) {
      el(side, "p", t("This team uses longer instructions. Before installation, update Zerus or your source operator to a version that supports them.",
        "В этой команде есть длинные задания. Перед установкой обновите Zerus или оператор из комплекта до версии с поддержкой длинных сообщений."), "callout");
    }
    programOptions(side, reviewed);
    const list = el(side, "ol", undefined, "instructions");
    el(list, "li", t("Open Settings → Extensions → My extensions → Local providers. Choose Add provider and select the downloaded Python file.",
      "Откройте Настройки → Расширения → Мои расширения → Локальные модули. Нажмите «Добавить модуль» и выберите скачанный файл Python."));
    el(list, "li", t("Verify the file, operation limit, accounts and folders. Enable only if you trust this kit.",
      "Сверьте файл, лимит операций, аккаунты и папки участников. Включайте расширение, только если доверяете комплекту."));
    if (measured) {
      el(list, "li", t("For release tasks, connect the kit under Companion tools and choose Attach tools before approving the phase. See examples/whitewh/console.md.",
        "Для задач release перед одобрением этапа подключите комплект в Companion tools и выберите Attach tools. Инструкция в examples/whitewh/console.md."), "warn");
    }
    el(list, "li", data.intake === "free"
      ? t("Review each phase separately. Choose Approve and open for the final phase. Automatic intake stays off until you enable it in WhiteWh.",
        "Проверьте этапы по отдельности. Для последнего выберите Approve and open. Автоприём включается отдельно в WhiteWh.")
      : data.phases.length > 1
      ? t("In WhiteWh, approve one phase at a time or choose Review whole plan to check and approve all initial phases together.",
        "В WhiteWh одобряйте этапы по одному или выберите Review whole plan, чтобы проверить и одобрить весь исходный план.")
      : t("Open WhiteWh, check the draft and choose Approve and run when ready.",
        "Откройте WhiteWh, проверьте черновик и нажмите Approve and run, когда будете готовы."));
    el(side, "p", t("Downloading starts no sessions. Save the JSON privately to edit the plan later.",
      "Скачивание не запускает сессии. Сохраните JSON в закрытой папке, чтобы позже изменить план."), "callout");
    const details = el(panel, "details");
    el(details, "summary", t("Inspect JSON", "Просмотреть JSON"));
    el(details, "pre", JSON.stringify(data, null, 2));
  }

  function explain(field, reason) {
    const id = field.id + "-error";
    if (!reason) {
      $(id)?.remove();
      field.removeAttribute("aria-errormessage");
      return;
    }
    const note = $(id) || el(field.parentNode, "small", "", "problem");
    note.id = id;
    note.textContent = reason;
    field.setAttribute("aria-errormessage", id);
  }
  function update() {
    const errors = issues(data);
    const jobs = all();
    if (step === 0) {
      $("nameSize").textContent = length(data.name) + " / 48";
      $("goalSize").textContent = length(data.goal) + t(" / 96 chars   ", " / 96 симв.   ") + sizeText(bytes(data.goal), 120);
    }
    if (step === 2) {
      const phase = data.phases[group], job = phase.tasks[current];
      $("phase-" + group).textContent = phase.name || phaseLabel(group+1);
      $("task-" + (jobs.indexOf(job)+1)).querySelector("span").textContent = job.text || untitled();
      const short = bytes(job.text + job.criteria), extra = bytes(job.details ?? "");
      for (const id of ["text", "criteria"]) {
        $(id + "Size").textContent = length(job[id]) + " / 96";
        $(id + "Size").classList.toggle("warn", length(job[id]) > 96);
      }
      $("detailsSize").textContent = sizeText(extra, 480);
      $("detailsSize").classList.toggle("warn", extra > 480);
      $("budget").textContent = t("Assignment and acceptance  /  ", "Задание и критерий  /  ") + sizeText(short, 384);
      $("budget").classList.toggle("warn", short > 384);
      $("totalBudget").textContent = t("All three fields  /  ", "Все три поля  /  ") + sizeText(short + extra, 768);
      $("totalBudget").classList.toggle("warn", short + extra > 768);
      $("meaning").textContent = pipelineHelp(job.pipeline);
      $("meaning").classList.toggle("warn", job.pipeline === "none" || job.pipeline === "release");
    }
    for (const field of $("stage").querySelectorAll(".field input, .field select, .field textarea")) {
      // Program options validate the budget independently of the plan.
      if (field.id === "operationLimit") continue;
      const error = errors.find(e => e.section === step && e.field === field.id &&
        (step !== 2 || (e.p === group && (field.id === "phaseName" || e.k === current))));
      field.setAttribute("aria-invalid", String(!!error));
      field.title = error?.reason || "";
      if (document.activeElement === field || field.hasAttribute("aria-errormessage")) explain(field, error?.reason);
    }
    $("notice").textContent = [
      t("Members ", "Участники ") + data.members.length,
      t("Phases ", "Этапы ") + data.phases.length,
      t("Tasks ", "Задачи ") + jobs.length + t(" of 64", " из 64")
    ].join("    /    ");
  }
  function draw() {
    alertUser();
    reviewed = null;
    document.documentElement.lang = language;
    document.title = "WhiteWh Teams — " + t("New team", "Новая команда");
    $("product").textContent = t("New team", "Новая команда");
    $("offline").textContent = t("Offline", "Локально");
    $("languages").setAttribute("aria-label", t("Language", "Язык"));
    $("en").setAttribute("aria-pressed", String(language === "en"));
    $("ru").setAttribute("aria-pressed", String(language === "ru"));
    $("importText").textContent = t("Import JSON", "Загрузить JSON");
    $("cancel").textContent = t("Cancel", "Отмена");
    $("steps").setAttribute("aria-label", t("Setup steps", "Шаги настройки"));
    steps.forEach((id, i) => {
      const control = $(id);
      control.replaceChildren();
      el(control, "span", step > i ? "✓" : String(i+1)).setAttribute("aria-hidden", "true");
      control.append(names()[i]);
      control.classList.toggle("done", step > i);
      if (step === i) control.setAttribute("aria-current", "step");
      else control.removeAttribute("aria-current");
    });
    $("heading").textContent = t(["Plan a new team", "Choose your team", "Map out the work", "Review the plan"],
      ["Создайте команду", "Настройте состав", "Распределите работу", "Проверьте план"])[step];
    $("subtitle").textContent = t([
      "Start with a template or ask your lead for a plan. The editor works offline.",
      "Name the slots in order. You’ll choose actual agents and accounts during desktop approval.",
      "Select a task to edit its instructions, owner and prerequisites. Each phase needs at least one task.",
      "Read every assignment as a future agent instruction. Go back to edit any detail before downloading."
    ], [
      "Выберите шаблон или попросите руководителя составить план. Мастер работает без подключения к сети.",
      "Назовите слоты по порядку. Агентов и аккаунты вы выберете при одобрении в приложении.",
      "Выберите задачу, чтобы задать инструкции, исполнителя и связи. На каждом этапе нужна хотя бы одна задача.",
      "Прочтите каждую задачу как будущую инструкцию агенту. Перед скачиванием можно вернуться и внести правки."
    ])[step];
    $("back").hidden = !step;
    $("back").textContent = t("← Back", "← Назад");
    $("download").textContent = t("Download JSON ↓", "Скачать JSON ↓");
    $("download").hidden = step !== 3;
    $("next").hidden = step === 3;
    $("next").textContent = (names()[step+1] || "") + " →";
    const area = $("stage");
    area.replaceChildren();
    area.className = steps[step];
    [start, members, plan, review][step](area);
    update();
    if (step === 2) {
      const list = area.querySelector(".task-list");
      const active = list.querySelector("[aria-current]");
      list.scrollTop = active.offsetTop - list.clientHeight / 2;
    }
  }
  function go(target) {
    // Keep the findings opt-out. Reconsider package and budget on every new review.
    desktopKey = "";
    operationLimit = "128";
    const issue = issues(data).find(item => item.section < target);
    if (issue) {
      step = issue.section;
      if (step === 2) { group = issue.p; current = issue.k; }
      draw();
      alertUser(issue.reason);
      const field = $(issue.field);
      explain(field, issue.reason);
      field.focus();
      field.scrollIntoView({block: "center"});
      return;
    }
    step = target;
    draw();
    $("heading").focus({preventScroll: true});
    window.scrollTo(0, 0);
  }
  function refresh(focus) {
    pristine = false;
    dirty = true;
    draw();
    $(focus).focus();
  }
  function translate(lang) {
    setGuideLanguage(lang);
    if (lang === language) return;
    language = lang;
    // Localize sample text only while choosing an untouched template.
    if (step === 0 && pristine) data = template(selected);
    draw();
  }
  function planningActions(panel, revision) {
    const row = el(panel, "div", undefined, "lead-actions");
    button(row, revision ? t("Request changes", "Вернуть на доработку") :
      t("Ask the lead for a plan", "Запросить план у руководителя"), () => briefDialog(revision)).id = "lead";
    button(row, t("Paste a proposal", "Вставить предложение"), pasteDialog).id = "paste";
  }
  function briefDialog(revision) {
    // A blank template needs no tasks for the first round.
    const invalid = issues(data).find(x => revision || x.section < 2);
    if (invalid) {
      go(invalid.section + 1);
      return;
    }
    const name = revision ? "revision.txt" : "planning.txt";
    const caption = revision ? t("Request changes", "Вернуть на доработку") :
      t("Ask the lead for a plan", "Запросить план у руководителя");
    ask(caption, revision ?
      t("The request includes this entire draft and your feedback. Keep the file private.",
        "Запрос включает весь черновик и ваши замечания. Храните файл в закрытой папке.") :
      t("The request includes the name, goal, member labels and your notes. To include current tasks, use Review → Request changes.",
        "В запрос войдут название, цель, состав команды и ваши пожелания. Чтобы передать и текущие задачи, выберите «Проверка» → «Вернуть на доработку»."),
      t("Download request ↓", "Скачать запрос ↓"), () => {
        saveFile(preview.textContent, "text/plain;charset=utf-8", name);
        $("notice").textContent = t("Give the request to your lead, then import the JSON reply.",
          "Передайте запрос руководителю и загрузите полученный JSON.");
      });
    $("confirm").className = "wide";
    const box = $("choice");
    el(box, "p", data.goal, "lead-goal");
    const field = label(box, revision ? t("What should change?", "Что нужно изменить?") :
      t("Constraints or priorities (optional)", "Ограничения и приоритеты (необязательно)"), "feedback");
    const input = el(field, "textarea");
    input.id = "feedback";
    // Keep an oversized paste intact so a trailing constraint cannot vanish.
    const size = el(field, "small");
    size.id = "feedbackSize";
    size.setAttribute("role", "status");
    input.setAttribute("aria-describedby", size.id);
    input.required = revision;
    input.rows = 3;
    input.placeholder = t("For example, split verification into a separate phase.",
      "Например, вынести проверку в отдельный этап.");
    const details = el(box, "details");
    el(details, "summary", t("Read the full request", "Посмотреть запрос целиком"));
    const preview = el(details, "pre");
    preview.id = "brief";
    input.oninput = () => {
      const value = input.value;
      const count = value.length > 4000 ? null : length(value);
      const over = count === null || count > 2000;
      const feedback = over ? "" : value.trim();
      size.textContent = over ?
        t("Shorten the text to 2,000 characters. Your entire paste is still here.",
          "Сократите текст до 2 000 символов. Вставленный текст сохранён целиком.") :
        count + t(" / 2,000 characters", " / 2 000 символов");
      size.classList.toggle("warn", over);
      input.setAttribute("aria-invalid", String(over));
      $("accept").disabled = over || (revision && !feedback);
      preview.textContent = over ? "" : !feedback && revision ? t("Enter your feedback first.", "Добавьте замечания.") :
        leadBrief(data, feedback, revision, language);
    };
    input.oninput();
    el(box, "p", t("Share the text with a Zerus lead or use the kit’s planning operator. Import the JSON reply to compare. Downloading sends nothing.",
      "Передайте текст руководителю в Zerus или используйте утилиту planner.py из комплекта. Загрузите JSON ответа для сравнения. Мастер сам ничего не отправляет."), "hint");
    input.focus();
  }
  function pasteDialog() {
    ask(t("Paste a proposal", "Вставить предложение"),
      t("Paste the complete JSON reply. You can compare it before replacing your draft.",
        "Вставьте ответ целиком в формате JSON. Можно сравнить планы до замены черновика."),
      t("Compare", "Сравнить"), () => showProposal(proposal, true));
    $("confirm").className = "wide";
    const field = label($("choice"), t("Lead’s reply", "Ответ руководителя"), "reply");
    const input = el(field, "textarea");
    input.id = "reply";
    input.rows = 7;
    const hint = el(field, "small");
    hint.setAttribute("role", "status");
    let proposal;
    input.oninput = () => {
      proposal = null;
      try {
        require(input.value.length <= limit && bytes(input.value) <= limit);
        proposal = decode(input.value);
      } catch {
        // Keep the text available for correction. Never evaluate a response.
      }
      $("accept").disabled = !proposal;
      hint.textContent = !input.value ? t("Up to 64 KiB", "До 64 КиБ") : proposal ?
        t("Ready to compare", "Готово к сравнению") :
        t("Check the plan and its size. Paste JSON only, without formatting.",
          "Проверьте поля и размер плана. Нужен только JSON без разметки.");
    };
    input.oninput();
    input.focus();
  }
  function showProposal(plan, pasted) {
    const changes = planChanges(data, plan, language);
    const info = [plan.name, plan.members.length + t(" members", " уч."), tasks(plan).length + t(" tasks", " зад.")];
    ask(t("Compare plans", "Сравнить планы"), info.join("  /  ") + ". " +
      t("Members and tasks are compared by number. Opening replaces the draft in this tab.",
        "Участники и задачи сравниваются по номерам. При открытии черновик в этой вкладке будет заменён."),
      t("Open for review", "Открыть для проверки"), () => {
        usePlan(plan, null, 3);
        dirty = pasted;
      });
    $("confirm").className = "wide";
    const box = $("choice");
    if (!changes.length) {
      el(box, "p", t("No changes to this draft.", "Черновик не изменился."));
      return;
    }
    const cost = p => issues(p).length ? "—" : onePass(p).operations;
    const warnings = changes.filter(change => change.warning).length;
    const chip = el(box, "div", undefined, "lead-stats");
    el(chip, "span", t("Changes  ", "Изменений  ") + changes.length);
    if (warnings) el(chip, "span", t("Check closely  ", "Обратите внимание  ") + warnings, "warn");
    el(chip, "span", t("Operations  ", "Операций  ") + cost(data) + " → " + cost(plan));
    const list = el(box, "div", undefined, "diff-list");
    list.tabIndex = 0;
    list.setAttribute("role", "region");
    list.setAttribute("aria-label", t("Plan changes", "Изменения плана"));
    for (const change of changes) {
      const item = el(list, "section");
      el(item, "strong", change.label);
      if (change.warning) el(item, "span", t("Check closely", "Обратите внимание"), "warn");
      const pair = el(item, "div", undefined, "diff-pair");
      for (const [title, text] of [[t("Current draft", "Сейчас"), change.before],
                                    [t("Proposal", "Предложение"), change.after]]) {
        const col = el(pair, "div");
        el(col, "small", title);
        el(col, "p", text);
      }
    }
  }
  async function loadFile() {
    const file = $("importFile").files[0];
    $("importFile").value = "";
    if (!file) return;
    $("import").disabled = true;
    const before = JSON.stringify(data);
    try {
      require(file.size > 0 && file.size <= limit);
      const raw = await file.slice(0, limit + 1).arrayBuffer();
      require(raw.byteLength === file.size);
      const plan = decode(new TextDecoder("utf-8", {fatal:true, ignoreBOM:true}).decode(raw));
      if (before !== JSON.stringify(data) || $("confirm").open) {
        alertUser(t("Your draft changed. Choose the file again to compare.",
          "Черновик изменился. Заново выберите файл для сравнения."));
        return;
      }
      showProposal(plan, false);
    } catch {
      alertUser(t("Could not import. Choose a valid whitewh.team/1 JSON file up to 64 KiB. Your draft is unchanged.",
        "Не удалось загрузить файл. Выберите корректный JSON в формате whitewh.team/1 до 64 КиБ. Черновик сохранён без изменений."));
      $("alert").scrollIntoView({block: "nearest"});
    } finally {
      $("import").disabled = false;
    }
  }
  function saveFile(content, type, name) {
    const url = URL.createObjectURL(new Blob([content], {type}));
    const link = el(document.body, "a");
    link.href = url;
    link.download = name;
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 30000);
  }
  function programOptions(side, snapshot) {
    const cost = onePass(data).operations;
    const quota = el(label(side, t("Starts and sends (128–1024)", "Запуски и отправки (128–1024)"),
                           "operationLimit"), "input");
    quota.id = "operationLimit";
    quota.inputMode = "numeric";
    quota.autocomplete = "off";
    quota.value = operationLimit;
    quota.setAttribute("aria-describedby", "cost");
    const estimate = el(side, "p");
    estimate.id = "cost";
    estimate.setAttribute("aria-live", "polite");
    const separate = el(side, "details", undefined, "parallel");
    separate.open = desktopKey !== "";
    el(separate, "summary", t("Keep another team in Zerus", "Добавить ещё одну команду в Zerus"));
    const field = el(separate, "label", t("Short name", "Короткое имя"));
    field.htmlFor = "desktopKey";
    const key = el(separate, "input");
    key.id = "desktopKey";
    key.dir = "ltr";
    key.autocomplete = "off";
    key.spellcheck = false;
    key.setAttribute("autocapitalize", "none");
    key.placeholder = "docs";
    key.value = desktopKey;
    const help = el(separate, "p", t(
      "Each name gets separate access. Leave blank for the default installation. You can install up to four local providers in total.",
      "У каждой команды со своим именем отдельный доступ. Оставьте поле пустым для обычной установки. В разделе «Локальные модули» всего четыре места."
    ));
    help.id = "keyHelp";
    key.setAttribute("aria-describedby", "keyHelp identity");
    const identity = el(side, "p");
    identity.id = "identity";
    identity.setAttribute("aria-live", "polite");
    const box = el(side, "div", undefined, "findings");
    const notesLabel = el(box, "label");
    const check = el(notesLabel, "input");
    check.id = "findings";
    check.type = "checkbox";
    check.autocomplete = "off";
    check.checked = findings;
    notesLabel.append(t("Allow review notes", "Разрешить замечания"));
    el(box, "p", t(
      "Reviewers can explain what to fix in up to 384 UTF-8 bytes. The extension can save these notes and share them with other agents. On individual tasks you can also share the worker’s answer with a checker or allow a question. Your reply returns to the same member. Leave out secrets. Copies may remain after removal.",
      "Проверяющий сможет пояснить, что исправить. На заметку отводится до 384 байт в UTF-8. Расширение может сохранить её и передать другим агентам. Для отдельной задачи можно передать ответ исполнителя на проверку или разрешить вопрос. Ваш ответ получит тот же участник. Не сообщайте секреты. Копии могут остаться после удаления модуля."
    )).id = "sharing";
    check.setAttribute("aria-describedby", "sharing");
    const tip = el(box, "p", t("Each computer needs a compatible Zerus. JSON saves only the plan.",
      "На каждом компьютере нужна совместимая версия Zerus. В JSON сохраняется только план."), "compatibility");
    const output = el(side, "div");
    const refresh = () => {
      box.classList.toggle("enabled", findings);
      // Remove the previous download and pin synchronously. Each digest
      // owns a fresh container, so an older completion cannot replace it.
      output.replaceChildren();
      operationLimit = quota.value;
      const operations = Number(operationLimit);
      const valid = validOperationLimit(operations) && String(operations) === operationLimit;
      const fits = valid && cost <= operations;
      tip.hidden = !findings && !(valid && operations > 128);
      quota.setAttribute("aria-invalid", String(!fits));
      estimate.classList.toggle("warn", !fits);
      estimate.textContent = t("One pass needs " + cost + " operations. ", "Операций за один проход — " + cost + ". ") +
        (!valid ? t("Enter a whole number from 128 to 1024.", "Введите целое число от 128 до 1024.")
        : !fits ? t("Choose a larger limit or split the plan.", "Увеличьте лимит или разделите план.")
        : t("This leaves " + (operations - cost) + " for retries and new work.",
            "На повторы и новые задачи останется " + (operations - cost) + "."));
      desktopKey = key.value;
      const bad = desktopKey !== "" && !validDesktopKey(desktopKey);
      key.setAttribute("aria-invalid", String(bad));
      identity.classList.toggle("warn", bad);
      identity.textContent = bad ? t(
        "Use 1–24 lowercase English letters, digits or hyphens. Start with a letter. End with a letter or digit.",
        "Введите от 1 до 24 строчных латинских букв, цифр или дефисов. Начните с буквы, закончите буквой или цифрой."
      ) : desktopKey ? "WhiteWh Teams / " + desktopKey : "";
      if (!bad && desktopKey) el(identity, "code", "whitewh.teams-" + desktopKey);
      identity.hidden = desktopKey === "";
      if (!bad && fits) offerProgram(el(output, "div"), snapshot, findings, desktopKey, operations);
    };
    quota.oninput = refresh;
    key.oninput = refresh;
    check.onchange = () => {
      findings = check.checked;
      refresh();
    };
    refresh();
  }
  async function offerProgram(side, snapshot, withNotes, tag, operations) {
    try {
      const program = makeTeamProgram(data, withNotes, tag, operations);
      const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", program));
      if (!side.isConnected || snapshot !== reviewed) return;
      const pin = Array.from(digest, b => b.toString(16).padStart(2, "0")).join("");
      const action = button(side, t("Download provider ↓", "Скачать расширение ↓"), () => {
        if (!side.isConnected || $("findings").checked !== withNotes || $("desktopKey").value !== tag || step !== 3 ||
            $("operationLimit").value !== String(operations) || reviewed !== snapshot ||
            snapshot !== JSON.stringify(data) || issues(data).length) return;
        const file = (withNotes ? "whitewh-team-findings" : "whitewh-team") + (tag ? "_" + tag : "");
        saveFile(program, "application/octet-stream", file + ".py");
        $("notice").textContent = t("Provider download requested. Save the JSON too.", "Расширение подготовлено. Сохраните и JSON.");
      }, "primary");
      action.id = "provider";
      const detail = el(side, "details");
      el(detail, "summary", t("Verify SHA-256", "Проверить SHA-256"));
      el(detail, "code", pin).id = "fingerprint";
    } catch {
      const command = "configure.py --plan FILE" + (withNotes ? " --findings" : "") +
        (tag ? " --desktop-key " + tag : "") + (operations > 128 ? " --operations " + operations : "");
      el(side, "p", t("Save JSON and prepare the program with ", "Сохраните JSON и подготовьте расширение командой ") +
        command + ".", "warn");
    }
  }
  function download() {
    if (step !== 3 || !reviewed || reviewed !== JSON.stringify(data) || issues(data).length) return;
    saveFile(reviewed, "application/json", "whitewh-team.json");
    dirty = false;
    $("notice").textContent = t("Download requested. Keep the file private.", "Скачивание запрошено. Храните файл в закрытой папке.");
  }
  steps.forEach((id, i) => $(id).onclick = () => go(i));
  $("en").onclick = () => translate("en");
  $("ru").onclick = () => translate("ru");
  $("import").onclick = () => $("importFile").click();
  $("importFile").onchange = loadFile;
  $("cancel").onclick = () => $("confirm").close();
  $("next").onclick = () => go(step+1);
  $("back").onclick = () => go(step-1);
  $("download").onclick = download;
  window.addEventListener("beforeunload", event => {
    if (dirty) { event.preventDefault(); event.returnValue = true; }
  });
  const element = el;
  /*GUIDEBOOK_JS*/
  setGuideLanguage(language);
  draw();
})();
