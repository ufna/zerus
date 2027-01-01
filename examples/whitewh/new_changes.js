// Compare the positions used by whitewh.team/1. Neither tasks nor members
// have persistent IDs that could identify a move across two different files.
function planChanges(before, after, lang) {
  const t = (en, ru) => lang === "ru" ? ru : en;
  const absent = t("Not in plan", "Нет в плане");
  const empty = t("Not specified", "Не указано");
  const slot = n => t("Slot ", "Слот ") + n;
  const phase = n => t("Phase ", "Этап ") + n;
  const number = n => t("#", "№") + n;
  const task = n => t("Task ", "Задача ") + number(n);
  const field = (label, text) => label + "  /  " + text;
  const changes = [];
  function compare(label, left, right, warning = false) {
    if (left !== right) changes.push({
      label, before: left ?? absent, after: right ?? absent, warning: !right || Boolean(warning)
    });
  }
  // The current draft can contain line breaks and invisible characters.
  // Keep each supplied value on its own line, including unfinished edits.
  function quote(text) {
    if (text == null) return empty;
    const visible = String(text).replace(/(?! )[\p{C}\p{Z}]/gu, c => "\\u{" + c.codePointAt(0).toString(16) + "}");
    const invalid = visible === text ? "" : t("Invalid text ", "Недопустимый текст ");
    return invalid + t("“" + visible + "”", "«" + visible + "»");
  }
  function member(plan, i) {
    if (i >= plan.members.length) return;
    const role = i === 0 ? t("Lead", "Руководитель") :
      i === plan.members.length - 1 ? t("Reviewer", "Рецензент") : t("Worker", "Исполнитель");
    return field(role, quote(plan.members[i]));
  }
  function header(p, i) {
    if (!p) return;
    if (!i && p.barrier) return field(quote(p.name), t("First phase with barrier", "Первый этап с барьером"));
    return field(quote(p.name), p.barrier ? t("Wait for earlier phases", "Ждать предыдущие этапы") :
      t("Can run in parallel", "Можно выполнять параллельно"));
  }
  function tasks(plan) {
    const count = plan.members.length;
    const assigned = n => Number.isInteger(n) && n >= 1 && n <= count ?
      slot(n) + " " + quote(plan.members[n-1]) : empty;
    const stage = (label, n) => label + " (" + assigned(n) + ")";
    const review = stage(t("Review", "Рецензия"), count), lead = stage(t("Lead", "Руководитель"), 1);
    function checks(job) {
      // The next worker tests. A sole worker has the reviewer test instead.
      const tester = count === 3 ? count : 2 + ((job.owner - 1) % (count - 2));
      switch (job.pipeline) {
        case "docs": return review;
        case "code": return [review, stage(t("Test", "Тест"), tester), lead].join(" → ");
        case "check": return lead;
        case "release": return [review, t("Measured build", "Сборка у оператора"), lead].join(" → ");
        case "desktop": return [review, t("Manual build evidence", "Ручное подтверждение сборки"), lead].join(" → ");
        case "solo": return stage(t("Self-check", "Самопроверка"), job.owner) + t(" → Your decision", " → Ваше решение");
        case "none": return t("No checks. The worker decides.", "Без проверок. Решает исполнитель.");
        default: return quote(job.pipeline);
      }
    }
    const jobs = plan.phases.flatMap(p => p.tasks);
    let n = 0;
    return plan.phases.flatMap((p, i) => p.tasks.map(job => {
      const owner = assigned(job.owner), route = checks(job);
      const deps = job.deps.map(id => {
        // An unfinished paste can be arbitrarily long. Show it once in the
        // assignment. Valid titles have at most 96 Unicode code points.
        const title = jobs[id-1]?.text;
        return number(id) + (title?.length <= 192 ? " " + quote(title) : "");
      }).join("\n");
      const description = [
        field(task(++n), phase(i+1) + " " + quote(p.name)),
        field(t("Assignment", "Задание"), quote(job.text)),
        field(t("Details", "Подробности"), quote(job.details)),
        field(t("Acceptance criteria", "Критерий приёмки"), job.criteria ? quote(job.criteria) : empty),
        field(t("Worker", "Исполнитель"), owner),
        field(t("Time", "Время"), Number.isFinite(job.minutes) ? job.minutes + t(" min", " мин") : empty),
        field(t("Prerequisites", "Зависимости"), deps || t("None", "Нет")),
        field(t("Checks", "Проверки"), route)
      ].join("\n");
      return {job, phase: i, owner, route, deps, description};
    }));
  }

  compare(t("Team name", "Название команды"), quote(before.name), quote(after.name));
  compare(t("Goal", "Цель"), quote(before.goal), quote(after.goal));
  const intake = plan => plan.intake === "free"
    ? t("Free queue in phase ", "Открытая очередь на этапе ") + plan.phases.length
    : t("Standard", "Обычный план");
  compare(t("New tasks", "Приём новых задач"), intake(before), intake(after), true);
  for (let i = 0; i < Math.max(before.members.length, after.members.length); i++) {
    compare(slot(i+1), member(before, i), member(after, i), i < before.members.length);
  }
  for (let i = 0; i < Math.max(before.phases.length, after.phases.length); i++) {
    const a = before.phases[i], b = after.phases[i];
    compare(phase(i+1), header(a, i), header(b, i), !b?.barrier && a?.barrier);
  }
  const old = tasks(before), next = tasks(after);
  for (let i = 0; i < Math.max(old.length, next.length); i++) {
    const a = old[i], b = next[i];
    compare(task(i+1), a?.description, b?.description,
      !a || !b || a.owner !== b.owner || a.route !== b.route || a.deps !== b.deps || a.phase !== b.phase ||
      !b.job.criteria || (a.job.details && !b.job.details) || ["none", "solo"].includes(b.job.pipeline));
  }
  return changes;
}
