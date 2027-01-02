// The reader has no connection to the plan or the operator.
const setGuideLanguage = (() => {
  const en = {
    help: "Help", title: "Field guide", language: "Guide language", close: "Close guide",
    search: "Search the guide", contents: "Chapters", read: "Read", clear: "Clear search",
    previous: "Previous", next: "Next", of: "of", matches: "Matching chapters", empty: "No matching chapters",
    tryAgain: "Try a shorter search, such as “wait” or “build”. This search covers guide text only.",
    shortcuts: "Press / to search, ← or → to turn pages and Esc to close.",
    groups: ["Plan the work", "Five recipes", "When work stops", "Read the results"],
    pages: [
      ["graph", 0, "Graph and dependencies", "What can start next?",
        "Follow the links from an unfinished task. This offline Designer shows one saved revision. The live team may have moved on.",
        [
          "Choose *Graph*. Enter a title or number in *Find a task* and press Enter. Each row belongs to a work owner. Columns group tasks by dependency wave.",
          "Open a card. Check *Prerequisites* for earlier tasks and *Unlocks* for the work that depends on it. A barrier also waits for every earlier phase.",
          "Turn on *Critical path*. Amber traces the longest chain by estimated minutes. A dashed segment represents a wait across a phase barrier."
        ],
        "An available task can still wait for a member, an output lock or a team decision. Check the live plan before acting."],
      ["approve", 0, "Drafts and approval", "How do I put edits into effect?",
        "The browser prepares a proposal. A source operator reviews the edits, then a person releases the phase in WhiteWh.",
        [
          "Use *Add task* in a draft phase or select a draft card. Set the title, whole minutes and up to eight earlier prerequisites. Choose *Update draft* before leaving the card.",
          "Open *Review changes*. Check each assignment as an instruction an agent may receive. Use *Undo* to revise it or *Download JSON* to save a private proposal.",
          "Have the operator check the exact revision and changes with *designer.py review*. Apply only the reviewed digest on the same plan. In live WhiteWh, check assignments and choose *Approve and run* for a standard phase. For a new Standard plan with multiple phases, *Review whole plan* offers one decision on the last page."
        ],
        "Closing this file loses local edits. If the plan changed, check which edits took effect and export a fresh copy. Keep both files private."],
      ["roles", 0, "Members and roles", "Who should do the work and check it?",
        "In the default team, slot 1 leads, 2 and 3 do the work and 4 reviews. The installation fixes each session’s account, folder and computer.",
        [
          "In live WhiteWh, open *Designer → Members and roles*. Use *Set slot label* with *2 Editor* for a name, or *Set role members* with *writing 2,3* for a pool.",
          "Open the task’s *Task settings → Choose members and roles*. Use *Assign by role* with *writing* or pin one member. Use *Route a check* with *review 4*.",
          "For a draft, check folder and account access first. *Set standby worker* can name one compatible alternative. A confirmed launch refusal uses no work attempt. If the session immediately refuses the first assignment as unavailable, switching requires a second attempt.",
          "Choose *Preview workflow*. Review, Test and Lead must each exclude every current or previous author of that task."
        ],
        "Standby cannot switch after delivery or when delivery is unknown. Renaming a slot leaves permissions unchanged. WhiteWh does not sync files between computers."],
      ["new-team", 0, "New team", "How do I turn a goal into a plan?",
        "Open *new-team.html* from the kit. The editor works offline. You can start with a template or ask a Lead for a proposal.",
        [
          "In *Team*, enter a name and a goal. In *Members*, label the slots. The first leads, the last reviews and the middle slots do the work.",
          "To ask for a plan, return to *Team* and choose *Ask the lead for a plan*. Read the request, download it and share it separately. Use *Paste a proposal* or *Import JSON* to compare the reply before replacing your draft.",
          "In *Tasks*, check each instruction, worker and pipeline. A phase barrier waits for all earlier phases. Use prerequisites for specific tasks.",
          "Open *Review*. Choose *Request changes* for another round or *Download JSON* to keep an editable copy. Follow the installation steps only after checking the assignments."
        ],
        "Keep drafts and requests private. Downloading a file starts no sessions. Closing the editor loses unsaved changes."],
      ["git", 1, "Git worktrees", "How do we build one feature on separate branches?",
        "Give each member a separate Git worktree. Agree on the exact commit that reviewers and tests should inspect.",
        [
          "Use *Separate folder* for an existing checkout. On Linux, create a batch with *checkouts.py*. Before launch, use *branches.py* for one branch per task in a dedicated worker folder.",
          "Choose *code* for Review, Test and Lead. For measured tests, design a pipeline with *Build* after Test and before Lead. Set the draft’s pipeline before approval.",
          "For affected suites, review the base commit and path rules with *runner.py*. If a changed file has no match, fix the mapping or choose a full run."
        ],
        "Test is a session’s report. Build runs the approved recipe. For a committed change use *--pin-reviews* in both branch commands. Ask the author to commit. Each check then gets the same Git range."],
      ["shared", 1, "Shared game folder", "Can I test one change while someone else edits?",
        "Select whole tracked files for the build. The operator’s snapshot uses committed HEAD for every other path.",
        [
          "Before dispatch, record unrelated edits with the source operator. Give tasks that write the same file a shared output lock and agree who owns the file.",
          "At *Build*, review the pinned commit, recipe and up to 16 selected tracked files. Leave unfinished files out. If two people edited one file, separate their changes first.",
          "Run the recipe against that snapshot and check the measured result. For large resources, review a separate read-only asset pack."
        ],
        "An output lock orders tasks. Anyone with file access can still edit the folder. The isolated recipe cannot protect commands run in a live editor."],
      ["docs", 1, "Docs and research", "How do we get an independent second read?",
        "Choose *docs* to accept a passing Review, or *check* for a Lead decision after Work.",
        [
          "Give the researcher and peer different slots. In the draft, use *Set acceptance* to name the expected evidence, such as a source for every figure.",
          "Set the author and reviewer. Preview the route. Make the editor’s task depend on the research task.",
          "Inspect the actual writing and sources. A return keeps the editor waiting until the corrected work is accepted."
        ],
        "A numeric pass identifies the reviewer’s judgment. Check citations yourself. A request to read only leaves the session’s permissions unchanged."],
      ["free", 1, "Free intake and urgency", "How do I keep a queue open?",
        "Free mode lets the last phase accept new work after it starts. An empty queue stays open until intake closes.",
        [
          "Start with *Support queue* in New team or choose *Use Free mode* in the last draft under *Phases*. Check the default pipeline and workers. Return to the plan and choose *Approve and open*.",
          "Use *Add and approve* for one task. It may start immediately. Auto-accept is a separate opt-in. Urgent work goes ahead of ready routine work and still waits for required checks.",
          "Choose *Phases → Close intake* to stop additions. Approved work can finish. With the Linux source operator, *Workflow → Tests and builds* can request a fresh build and close on success. A new task or pause cancels automatic closing."
        ],
        "One installation allows up to eight phases and 64 tasks. The default limit is 128 starts and sends combined. In *Review*, choose up to 1,024 for a new team. Leave room for retries and future work."],
      ["release", 1, "Release and Land", "When is the local release complete?",
        "The built-in *release* ends at Lead. To require a local Git update, select the publication workflow before approval.",
        [
          "In live *Designer → Pipeline catalog*, choose *Add release with local Git update*. Name it and choose it for the draft. Check the order Work → Review → Test → Build → Lead → Land.",
          "Have the Linux source operator run *--full* on the exact committed candidate without working files. Require every suite in the approved recipe to pass and keep the original Build ticket private.",
          "After Lead approval, review the target branch and both commits. The operator queues the local update, advances it and delivers its confirmed receipt. Check that the team applied it."
        ],
        "Seeing the commit on the branch does not settle a missing receipt. Keep the same installation through delivery. A local update never pushes to a remote."],
      ["returns", 2, "Returns and holds", "Should I authorize another attempt?",
        "Open the task’s *History* first. A failed check may have already sent the work back. A held task needs inspection.",
        [
          "Compare the attempt, stage and recorded finding with the actual files. Look for an active correction before doing anything else.",
          "In live WhiteWh use *Pause assignments* if you need time to investigate. Outstanding turns can finish. Correct any invalid route and check earlier authors.",
          "For held work with settled delivery, use *Authorize a new attempt* and enter a precise correction. If asked, review the shared files again first. Work and the required checks run again."
        ],
        "A return keeps dependent tasks waiting. If a delivery is missing or unknown, resolve the original request first."],
      ["wait", 2, "Waits and resuming", "Can a member work elsewhere while waiting?",
        "A task can wait before Work or the first Review. The member’s slot is then free for other tasks.",
        [
          "In live WhiteWh, pause new assignments if needed. Open the released task before dispatch. Choose *Wait before dispatch* or *Let the member wait once*.",
          "Use *after 120* for two minutes, *task 3* for an eligible earlier task or *external Desktop update* with a separately approved observer. A label alone cannot confirm a condition.",
          "Keep the scheduler running and resume assignments. The member option allows a single reply of 6 on that request. The same member resumes in the same attempt."
        ],
        "*Resume now without waiting* withdraws the wait and keeps all checks. A failed external condition holds the task. A reviewed shared-folder baseline rules out waiting."],
      ["unknown", 2, "Unknown delivery", "What if the reply never arrived?",
        "Stop before repeating the action. An interrupted request may already have changed the plan, sent work or updated a branch.",
        [
          "Keep the original request, ticket and journal private. Identify the installation, task, attempt and affected operation. Answer native permission questions directly in the session.",
          "Ask the operator to look up that exact outcome. For remote builds, query the original worker. For a Git update, read the queue record. A matching branch tip alone proves too little.",
          "Compare confirmed results with the live plan. Export again once the state is known. If the outcome stays unknown, leave it unresolved and ask the operator to investigate."
        ],
        "Never issue a replacement request, retry an update or replay an offline proposal to settle uncertainty."],
      ["time", 3, "Time and workload", "Where did the time go?",
        "Compare estimates with recorded stages. Finished spans include waits, and several people can work at once.",
        [
          "Open *Workload* to compare planned minutes by owner. In *Graph*, use *Heat* to see elapsed Work across attempts. Warmer cards took longer.",
          "Open *Time*. Rank by *Work over estimate*, *Checks* or *Gates*. Search for a task by title or number to narrow the rows and totals.",
          "Select a row to compare each stage and attempt. *Rework* counts earlier attempts already included in Work. A dash means no measurement applies or was recorded. A measured zero reads *0s*."
        ],
        "Pending stages stay out of the totals. Adding overlapping tasks can exceed the elapsed time of the phase."],
      ["builds", 3, "Builds and flaky tests", "Did the tests run and did they count?",
        "Open *Builds* and check the task, attempt and activation. A measured pass and task acceptance are separate decisions.",
        [
          "If results are missing, ask for a new export with *--measurements*. It includes up to 64 recent requests. Earlier activations belong to older plans.",
          "Expand a run to compare step times, limits and queue wait. *Reused build* can still run tests. *Reused verdict* means no new tests ran.",
          "Filter by *Test retries*. A flaky test passed only after failing and still blocks the gate. Ask the operator to investigate and require a clean full recheck for a quarantined suite."
        ],
        "Look for both *Passed* and *Result recorded*. Check the plan for remaining decisions. Unconfirmed delivery needs the original outcome."]
    ]
  };

  const ru = {
    help: "Справка", title: "Руководство", language: "Язык справки", close: "Закрыть справку",
    search: "Поиск по справке", contents: "Главы", read: "Читать", clear: "Сбросить поиск",
    previous: "Назад", next: "Далее", of: "из", matches: "Результаты поиска", empty: "Ничего не найдено",
    tryAgain: "Попробуйте короткий запрос, например «пауза» или «сборка». Поиск идёт только по тексту справки.",
    shortcuts: "Клавиша / открывает поиск, ← и → листают главы, Esc закрывает справку.",
    groups: ["План работы", "Пять сценариев", "Если работа остановилась", "Анализ результатов"],
    pages: [
      ["graph", 0, "Граф и зависимости", "Какие задачи уже можно начать?",
        "Проследите связи незавершённой задачи. Здесь сохранена одна версия плана. В самой команде за это время могли произойти изменения.",
        [
          "Откройте *Graph*. Введите название или номер в *Find a task* и нажмите Enter. В каждой строке показаны задачи одного исполнителя. Столбцы группируют задачи по уровню зависимостей.",
          "Откройте карточку. В *Prerequisites* указаны предшественники, в *Unlocks* — зависимые задачи. Если перед этапом стоит барьер, придётся дождаться всех предыдущих этапов.",
          "Включите *Critical path*. Янтарным цветом выделена самая длинная цепочка по плановым затратам времени. Пунктир означает ожидание из-за барьера."
        ],
        "Даже готовая к запуску задача может ждать исполнителя, освобождения файла или решения по команде. Сверьтесь с текущим планом в WhiteWh."],
      ["approve", 0, "Черновики и одобрение", "Как применить изменения?",
        "В браузере вы готовите предложение. Оператор проверяет и применяет правки, а запуск этапа человек одобряет отдельно в WhiteWh.",
        [
          "Нажмите *Add task* в черновом этапе или выберите карточку черновика. Задайте название, оценку в целых минутах и до восьми предшественников. Перед переходом к другой карточке нажмите *Update draft*.",
          "Откройте *Review changes*. Прочтите каждую задачу как будущую инструкцию агенту. Отменить правку можно через *Undo*, сохранить предложение в личной папке — через *Download JSON*.",
          "Попросите оператора сверить версию плана и правки через *designer.py review*. Применять можно только проверенный вариант по его хешу. В самой WhiteWh проверьте назначения и выберите *Approve and run* для обычного этапа. В новом плане Standard с несколькими этапами выберите *Review whole plan*, чтобы одобрить весь план на последней странице."
        ],
        "При закрытии страницы несохранённые правки пропадут. Если план изменился, проверьте, какие правки уже внесены, и сделайте новый экспорт. Храните оба файла в закрытой папке."],
      ["roles", 0, "Участники и роли", "Кому поручить работу и проверку?",
        "По умолчанию руководитель занимает слот 1, исполнители — 2 и 3, рецензент — 4. Аккаунт, папку и компьютер каждого сеанса выбирают при установке.",
        [
          "В самой WhiteWh откройте *Designer → Members and roles*. Чтобы назвать слот, введите *2 Editor* в *Set slot label*. Чтобы создать роль, введите *writing 2,3* в *Set role members*.",
          "На карточке откройте *Task settings → Choose members and roles*. Назначьте роль *writing* через *Assign by role* или укажите исполнителя. В *Route a check* введите *review 4*.",
          "Сначала проверьте доступ к папке и аккаунту. В черновике через *Set standby worker* можно выбрать одного подходящего запасного исполнителя. Подтверждённый отказ в запуске не расходует попытку. Если сеанс сразу отклонил первое задание из-за недоступности, для замены нужна вторая попытка.",
          "Нажмите *Preview workflow*. Рецензию, тестирование и решение руководителя нельзя поручить ни текущему, ни прежним авторам этой задачи."
        ],
        "Если задание уже доставлено или исход отправки неизвестен, замены не будет. Смена названия слота сохраняет прежние права. WhiteWh не синхронизирует файлы между компьютерами."],
      ["new-team", 0, "Новая команда", "Как перейти от цели к плану?",
        "Откройте *new-team.html* из комплекта. Редактор работает без сети. Можно начать с шаблона или запросить план у руководителя.",
        [
          "В разделе *Команда* укажите название и цель. В разделе *Участники* назовите слоты. Первый слот занимает руководитель, последний — рецензент, остальные — исполнители.",
          "Чтобы получить план, вернитесь в раздел *Команда* и выберите *Запросить план у руководителя*. Прочитайте запрос, скачайте и передайте его отдельно. Нажмите *Вставить предложение* или *Загрузить JSON*, чтобы сравнить ответ с черновиком до замены.",
          "В разделе *Задачи* проверьте каждое задание, исполнителя и процесс. Этап с барьером ждёт завершения всех предыдущих этапов. Для отдельных задач укажите зависимости.",
          "В разделе *Проверка* выберите *Вернуть на доработку*, чтобы запросить изменения, или *Скачать JSON*, чтобы сохранить редактируемую копию. Перед установкой проверьте назначения."
        ],
        "Храните черновики и запросы в закрытой папке. Скачивание файла не запускает сеансы. При закрытии редактора несохранённые изменения пропадут."],
      ["git", 1, "Рабочие деревья Git", "Как вести разработку в отдельных ветках?",
        "Выделите каждому участнику своё рабочее дерево Git. Договоритесь, какой именно коммит должны увидеть рецензент и тесты.",
        [
          "Для готовой рабочей копии выберите *Своя папка*. В Linux создайте рабочие копии через *checkouts.py*. Чтобы каждая задача получала свою ветку, до запуска настройте *branches.py* для отдельной папки исполнителя.",
          "Выберите *code*, чтобы после работы шли рецензия, тестирование и решение руководителя. Для измеряемой сборки создайте процесс со стадией *Build* между Test и Lead. Укажите его в черновике до одобрения.",
          "Для проверки затронутых тестов сверьте исходный коммит и правила выбора по путям в *runner.py*. Если для файла нет правила, исправьте список или выберите полный прогон."
        ],
        "На стадии Test участник сообщает свой вывод. На стадии Build оператор проверяет код по утверждённому рецепту. Добавьте *--pin-reviews* в обе команды для веток и попросите автора сделать коммит. Все участники проверки получат один и тот же диапазон Git."],
      ["shared", 1, "Игра и общая папка", "Как проверить свою правку, пока коллега редактирует проект?",
        "Выберите для сборки целые файлы, которые уже отслеживает Git. Остальные файлы оператор возьмёт из коммита HEAD.",
        [
          "До выдачи задачи вместе с оператором отметьте чужие незавершённые правки. Задайте одинаковую блокировку результата для задач, меняющих один файл, и договоритесь, кто его редактирует.",
          "На стадии *Build* проверьте коммит, рецепт и до 16 выбранных файлов. Исключите незаконченные правки. Если два человека меняли один файл, сначала разделите изменения.",
          "Запустите проверку этого снимка и изучите результат. Для больших ресурсов можно отдельно одобрить набор данных, доступный только для чтения."
        ],
        "Блокировка определяет очерёдность задач. Участники с доступом к папке по-прежнему могут менять файлы. Изоляция сборки не распространяется на команды в редакторе."],
      ["docs", 1, "Документы и исследования", "Как получить независимую рецензию?",
        "Если для приёмки нужна только успешная рецензия, выберите *docs*. В процессе *check* после исполнителя решение принимает руководитель.",
        [
          "Выделите исследователю и рецензенту разные слоты. В черновике через *Set acceptance* укажите критерий, например источник для каждой цифры.",
          "Назначьте автора и рецензента. Проверьте порядок работы. Сделайте задачу редактора зависимой от исследования.",
          "Изучите сам текст и источники. Если работу вернули на исправление, редактор ждёт, пока исправленный результат примут."
        ],
        "Числовой ответ передаёт оценку рецензента. Проверьте ссылки самостоятельно. Просьба только читать документы оставляет права сеанса без изменений."],
      ["free", 1, "Свободный режим и срочность", "Как оставить очередь открытой?",
        "В режиме Free на последний этап можно добавлять задачи после запуска. Даже пустая очередь остаётся открытой до окончания приёма.",
        [
          "Выберите шаблон *Открытая очередь* в мастере или *Use Free mode* у последнего черновика в разделе *Phases*. Проверьте процесс по умолчанию и исполнителей. Вернитесь к плану и нажмите *Approve and open*.",
          "Через *Add and approve* добавьте задачу. Она может начаться сразу. Автоматическое одобрение включается отдельно. Срочные задачи идут перед обычными готовыми задачами и проходят обязательные проверки.",
          "Команда *Phases → Close intake* завершает приём. Одобренные задачи продолжат выполняться. С оператором из комплекта для Linux в *Workflow → Tests and builds* можно запросить сборку и закрыть приём после успеха. Новая задача или пауза отменяет автоматическое закрытие."
        ],
        "В одной установке до восьми этапов и 64 задач. По умолчанию доступно 128 запусков и отправок в сумме. На шаге *Проверка* для новой команды можно выбрать до 1024 операций. Оставьте запас на повторы и новые задачи."],
      ["release", 1, "Релиз и стадия Land", "Когда локальный релиз завершён?",
        "Встроенный процесс *release* заканчивается решением руководителя. Если требуется обновить локальную ветку Git, выберите процесс публикации до одобрения задачи.",
        [
          "В самой WhiteWh откройте *Designer → Pipeline catalog* и выберите *Add release with local Git update*. Задайте имя процесса и укажите его в черновике. Проверьте порядок Work → Review → Test → Build → Lead → Land.",
          "Попросите оператора Linux выполнить полный прогон *--full* на выбранном коммите без правок из рабочей папки. Все тесты из одобренного рецепта должны пройти. Сохраните исходный идентификатор Build в закрытой папке.",
          "После решения руководителя сверьте целевую ветку и оба коммита. Оператор ставит обновление в очередь, выполняет его и передаёт подтверждение. Убедитесь, что команда его приняла."
        ],
        "Нужный коммит в ветке сам по себе не подтверждает исход операции. До доставки результата сохраните ту же установку. Локальное обновление не отправляет изменения на сервер."],
      ["returns", 2, "Возврат и приостановка", "Стоит ли разрешать ещё одну попытку?",
        "Сначала откройте *History* в карточке. После неудачной проверки задача уже могла вернуться на доработку. Состояние Held требует внимания.",
        [
          "Сверьте номер попытки, стадию и замечание с файлами. Прежде чем что-то менять, проверьте, идёт ли уже исправление.",
          "Если нужна пауза, в самой WhiteWh нажмите *Pause assignments*. Уже выданная работа может завершиться. Исправьте ошибочные назначения и проверьте список прежних авторов.",
          "Если задача приостановлена и исход отправки известен, выберите *Authorize a new attempt* и коротко опишите исправление. При запросе заново проверьте общие файлы. Работа и обязательные проверки начнутся заново."
        ],
        "После возврата зависимые задачи ждут. Если подтверждение доставки отсутствует или исход неизвестен, сначала выясните судьбу исходного запроса."],
      ["wait", 2, "Ожидание и продолжение", "Может ли участник заняться другим делом?",
        "Задача может подождать перед началом работы или первой рецензией. На это время слот участника свободен для других задач.",
        [
          "При необходимости приостановите выдачу задач в WhiteWh. Откройте одобренную задачу до отправки. Выберите *Wait before dispatch* или *Let the member wait once*.",
          "Введите *after 120* для паузы на две минуты, *task 3* для ожидания подходящей предыдущей задачи или *external Desktop update* для отдельно одобренной внешней проверки. Одной подписи для её подтверждения недостаточно.",
          "Оставьте планировщик включённым и возобновите выдачу задач. Во втором режиме участник может один раз ответить 6 именно на этот запрос. После ожидания тот же участник продолжит ту же попытку."
        ],
        "*Resume now without waiting* снимает ожидание и сохраняет проверки. Неудачная внешняя проверка приостановит задачу. Для задач с проверенным исходным состоянием общей папки ожидание недоступно."],
      ["unknown", 2, "Неизвестный исход", "Что делать, если ответ не пришёл?",
        "Остановитесь. Даже если связь прервалась, запрос мог изменить план, отправить задачу или обновить ветку.",
        [
          "Сохраните исходный запрос, его идентификатор и журнал в закрытой папке. Уточните установку, задачу, попытку и операцию. На запросы разрешений отвечайте в самом сеансе.",
          "Попросите оператора проверить исход именно этого запроса. Для удалённой сборки запросите результат у исходного исполнителя. Для обновления Git проверьте запись очереди. Совпадения вершины ветки недостаточно.",
          "Сверьте подтверждённые результаты с текущим планом. Когда исход станет известен, повторите экспорт. Если статус остаётся неизвестным, сохраните его и попросите оператора разобраться."
        ],
        "Пока нет подтверждения, не создавайте новый запрос, не повторяйте обновление и не применяйте заново предложение из сохранённого файла."],
      ["time", 3, "Время и нагрузка", "На что ушло время?",
        "Сравните оценку с длительностью завершённых стадий. Они включают ожидание. Несколько участников могут работать параллельно.",
        [
          "Откройте *Workload*, чтобы сравнить плановую нагрузку по исполнителям. На вкладке *Graph* включите *Heat*. Чем теплее цвет карточки, тем дольше шла работа по всем попыткам.",
          "В разделе *Time* выберите сортировку по превышению оценки *Work over estimate*, проверкам *Checks* или решениям *Gates*. Поиск по названию или номеру ограничит строки и итоги.",
          "Нажмите на строку, чтобы сравнить стадии и попытки. Время прошлых попыток *Rework* уже входит в Work. Прочерк означает отсутствие данных или неприменимость показателя. Измеренный ноль показан как *0s*."
        ],
        "Незавершённые стадии не входят в итог. Из-за параллельной работы сумма по задачам может превышать длительность этапа."],
      ["builds", 3, "Сборка и нестабильные тесты", "Запускались ли тесты и принят ли результат?",
        "Откройте *Builds* и сверьте задачу, попытку и активацию. Успешная проверка и приёмка задачи фиксируются отдельно.",
        [
          "Если результатов нет, попросите новый экспорт с параметром *--measurements*. В нём будет до 64 последних запросов. Более ранние активации относятся к прежним планам.",
          "Раскройте запись. Сравните время шагов, лимиты и ожидание в очереди. При *Reused build* тесты могут запускаться заново. *Reused verdict* означает, что использован прежний результат тестов.",
          "Выберите фильтр *Test retries*. Если тест прошёл только со второй или третьей попытки, он считается нестабильным и блокирует сборку. Попросите оператора найти причину. Для снятия карантина нужен чистый полный повторный прогон."
        ],
        "Проверьте обе отметки *Passed* и *Result recorded*. Посмотрите в плане, какие решения ещё нужны. Если доставка под вопросом, уточните исход первоначального запроса."]
    ]
  };
  const guide = $("guide"), help = $("help");
  const search = $("guideSearch"), topics = $("guideTopics"), article = $("guideArticle");
  const contents = $("guideContents"), prev = $("guidePrev"), next = $("guideNext");
  const compact = matchMedia("(max-width: 700px)");
  let text, page = help.dataset.chapter || "graph", results, pattern, headerLanguage;

  // Index only the built-in copy. Never search the exported tasks or persist a query.
  const fold = value => value.toLowerCase().replaceAll("ё", "е");
  function rich(parent, tag, value, cls) {
    const node = element(parent, tag, undefined, cls);
    for (const [i, part] of value.split("*").entries()) {
      const area = i % 2 ? element(node, "b") : node;
      if (!pattern) {
        area.append(part);
        continue;
      }
      for (const [j, match] of part.split(pattern).entries()) {
        if (j % 2) element(area, "mark", match);
        else area.append(match);
      }
    }
    return node;
  }
  function showContents(open) {
    contents.setAttribute("aria-expanded", String(open));
    contents.textContent = open ? text.read : text.contents;
    guide.classList.toggle("show-topics", open);
  }
  function read() {
    showContents(false);
    article.focus();
  }
  function display(index, reveal = false) {
    article.replaceChildren();
    article.scrollTop = 0;
    prev.disabled = index <= 0;
    next.disabled = index < 0 || index >= results.length - 1;
    const position = $("guidePosition");
    if (index < 0) {
      element(article, "h3", text.empty).id = "guideQuestion";
      element(article, "p", text.tryAgain);
      button(article, text.clear, () => {
        search.value = "";
        filter();
        search.focus();
      });
      position.textContent = "0 " + text.of + " 0";
      showContents(false);
      return;
    }
    const [id, group, title, question, summary, steps, note] = results[index];
    page = id;
    const choices = topics.querySelectorAll("button");
    for (const node of choices) node.removeAttribute("aria-current");
    choices[index].setAttribute("aria-current", "page");
    if (reveal) choices[index].scrollIntoView({block:"nearest"});
    position.textContent = (index + 1) + " " + text.of + " " + results.length;
    rich(article, "div", text.groups[group] + "  /  " + title, "eyebrow");
    rich(article, "h3", question).id = "guideQuestion";
    rich(article, "p", summary, "guide-answer");
    const list = element(article, "ol");
    for (const step of steps) rich(list, "li", step);
    rich(article, "p", note, "guide-note");
    element(article, "small", text.shortcuts);
  }
  function filter() {
    // Only Unicode letters and digits reach the highlighting pattern.
    const words = fold(search.value).match(/[\p{L}\p{N}]+/gu) || [];
    pattern = words.length ? new RegExp("(" + words.join("|").replaceAll("е", "[её]") + ")", "giu") : null;
    results = text.pages;
    if (pattern) {
      const matches = value => words.every(word => value.includes(word));
      const headline = chapter => matches(fold(chapter[2] + " " + chapter[3]));
      results = text.pages.filter(([, group, ...copy]) =>
        matches(fold([text.groups[group], ...copy.flat()].join(" ").replaceAll("*", ""))));
      results.sort((a, b) => headline(b) - headline(a));
    }
    topics.replaceChildren();
    contents.disabled = !results.length;
    if (pattern && results.length) element(topics, "h4", text.matches);
    let group;
    results.forEach(([id, section, label], index) => {
      if (!pattern && section !== group) element(topics, "h4", text.groups[section]);
      group = section;
      const choice = button(topics, "", () => {
        display(index);
        read();
      });
      choice.dataset.page = id;
      rich(choice, "span", label);
    });
    showContents(!!pattern && !!results.length);
    const currentPage = pattern ? 0 : results.findIndex(item => item[0] === page);
    display(results.length ? Math.max(0, currentPage) : -1, true);
  }
  function translate(language) {
    text = language === "ru" ? ru : en;
    guide.lang = language;
    help.lang = headerLanguage || language;
    const header = help.lang === "ru" ? ru : en;
    $("guideHelp").textContent = header.help;
    help.title = header.title + " (?)";
    $("guideTitle").textContent = text.title;
    $("guideLanguages").setAttribute("aria-label", text.language);
    $("guideEn").setAttribute("aria-pressed", String(language === "en"));
    $("guideRu").setAttribute("aria-pressed", String(language === "ru"));
    $("guideClose").setAttribute("aria-label", text.close);
    $("guideClose").title = text.close + " (Esc)";
    topics.setAttribute("aria-label", text.contents);
    search.setAttribute("aria-label", text.search);
    search.placeholder = text.search;
    search.value = "";
    prev.textContent = "← " + text.previous;
    next.textContent = text.next + " →";
    if (guide.open) filter();
  }
  function turn(delta) {
    const index = results.findIndex(chapter => chapter[0] === page) + delta;
    if (index >= 0 && index < results.length) display(index, true);
  }
  function open() {
    guide.showModal();
    filter();
    search.focus();
  }
  translate(/^ru(-|$)/i.test(navigator.language) ? "ru" : "en");
  help.onclick = open;
  $("guideClose").onclick = () => guide.close();
  $("guideRu").onclick = () => translate("ru");
  $("guideEn").onclick = () => translate("en");
  contents.onclick = () => {
    if (guide.classList.contains("show-topics")) read();
    else {
      showContents(true);
      topics.querySelector("[aria-current]")?.focus();
    }
  };
  guide.onclose = () => { search.value = ""; };
  search.oninput = filter;
  prev.onclick = () => turn(-1);
  next.onclick = () => turn(1);
  document.addEventListener("keydown", event => {
    if (event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
    const {key, target} = event;
    if (!guide.open) {
      if (key !== "?" || document.querySelector("dialog[open]") ||
          target.matches?.("input,textarea,select") || target.isContentEditable) return;
      open();
    } else if (key === "Escape") guide.close();
    else if (target === search) {
      if (key === "Enter") read();
      else if (key === "ArrowDown" || key === "ArrowUp") turn(key === "ArrowDown" ? 1 : -1);
      else return;
    } else if (key === "/") {
      search.focus();
      search.select();
    } else if (key === "ArrowLeft" || key === "ArrowRight") {
      turn(key === "ArrowRight" ? 1 : -1);
      if (topics.contains(target)) {
        if (compact.matches) read();
        else topics.querySelector("[aria-current]")?.focus();
      }
    } else return;
    event.preventDefault();
  });
  // The wizard owns its header language. Changing a chapter's language
  // never calls the wizard's translator or redraws its draft.
  return language => {
    headerLanguage = language;
    translate(language);
  };
})();
