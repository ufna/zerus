import { createMemo, createSignal, createUniqueId, For, Match, onMount, Show, Switch } from "solid-js";
import type { BotAvatar, ChatForum, ChatSpeechProvider, CollectionDelay } from "../../../bridge";
import { telegram, TelegramLoading } from "../../../extensions/messaging/telegram";
import { tr, trNoop } from "../../../i18n";
import { automaticFor, createChatView } from "../../../store/externalChat";
import { grouping, headerOf } from "../../../store/organization";
import { AnchoredTooltip } from "../../lib/AnchoredTooltip";
import { Dropdown } from "../../lib/Dropdown";
import { Icon } from "../../lib/icons";
import { TextInput } from "../../lib/TextField";
import { AccessButton } from "../../sessions/ChatAccess";
import { Actions, Group, Row } from "./ui";
import "../../styles/telegram.css";

export function TelegramForm() {
  const chat = createChatView(telegram);
  return <div class="tg-setup">
    <Show when={chat.view()} fallback={
      <Show when={chat.problem()} fallback={<TelegramLoading />}>
        {issue => <div class="tg-buttons">
          <p role="alert" class="dlg-error">{issue()}</p>
          <button type="button" class="btn small" onClick={() => chat.run({ op: "status" })}>{tr("Retry")}</button>
        </div>}
      </Show>
    }>
      <Show when={chat.view()?.account} fallback={<ConnectBot chat={chat} />}>
        <ConnectedBot chat={chat} />
      </Show>
      <Show when={chat.problem()}>{issue => <p role="alert" class="dlg-error">{issue()}</p>}</Show>
    </Show>
  </div>;
}

type Chat = ReturnType<typeof createChatView>;
const projectName = (id: string) => headerOf(id)?.name ?? tr("Unavailable project");

function ConnectBot(props: { chat: Chat }) {
  const { view, busy, run } = props.chat;
  const [token, setToken] = createSignal("");
  function connect() {
    const value = token().trim();
    if (busy() || !value) return;
    setToken("");
    void run({ op: "connect", token: value });
  }
  return <Group>
    <Switch>
      <Match when={view()?.pending}>
        <Row label={tr("Confirm @%1", view()?.bot?.name ?? "")}>
          <Show when={view()?.candidate} fallback={<span role="status">{tr("Press Start in Telegram to verify your account.")}</span>}>
            {person => <bdi>{person().name ? "@" + person().name + " " : ""}({person().id})</bdi>}
          </Show>
        </Row>
        <p class="set-hint">{tr("Only confirm your own account. Connecting lets this bot read messages in every group you add it to. Use a dedicated bot.")}</p>
        <p class="set-hint">{tr("Zerus will set the bot’s public photo, descriptions and command menus. Its name and username stay the same.")}</p>
        <Actions>
          <button class="btn" disabled={busy()} onClick={() => run({ op: "cancel", ticket: view()!.pending! })}>{tr("Cancel")}</button>
          <button class="btn primary" disabled={busy() || !view()?.candidate} onClick={() => run({ op: "confirm", ticket: view()!.pending! })}>{tr("Confirm account")}</button>
        </Actions>
      </Match>
      <Match when={view()?.cleanup}>
        <Actions><button class="btn" disabled={busy()} onClick={() => run({ op: "status" })}>{tr("Retry")}</button></Actions>
      </Match>
      <Match when={view()}>
        <Row label={trNoop("Bot token")} for="telegram-token" hint={tr("Create a dedicated bot with /newbot in @BotFather. Its token stays in the system credential store on this computer.")}>
          <TextInput id="telegram-token" type="password" class="field set-wide-field" value={token()} autocomplete="off"
            autocapitalize="none" spellcheck={false} maxLength={150} disabled={busy()} onInput={e => setToken(e.currentTarget.value)}
            onKeyDown={e => { if (e.key === "Enter") connect(); }} />
        </Row>
        <Actions>
          <button class="btn" disabled={busy()} onClick={() => run({ op: "setup" })}>{tr("Open @BotFather")}</button>
          <button class="btn primary" disabled={busy() || !token().trim()} onClick={connect}>{tr("Connect")}</button>
        </Actions>
      </Match>
    </Switch>
  </Group>;
}

function ConnectedBot(props: { chat: Chat }) {
  const { view, busy, problem, tested, confirming, setConfirming, run } = props.chat;
  const [manage, setManage] = createSignal(false);
  return <>
    <Group>
      <div class="tg-line tg-bot">
        <Show when={view()?.profile?.status === "synced"} fallback={<span class="tg-logo">{telegram.badge()}</span>}>
          <AvatarPhoto avatar={view()!.profile!.avatar} size={36} />
        </Show>
        <div class="tg-copy">
          <strong dir="ltr">@{view()?.bot?.name}</strong>
          <span class="tg-status" role="status">
            <Show when={!problem() || view()?.pending} fallback={tr("Needs attention")}>
              <Icon name="check" size={14} />{tested() ? tr("Connection successful") : tr("Bot connected")}
            </Show>
          </span>
        </div>
        <Show when={!view()?.pending && !confirming()}>
          <button class="btn ghost" aria-expanded={manage()} disabled={busy()} onClick={() => setManage(!manage())}>
            {tr("Manage bot")}<Icon name="chevron-down" />
          </button>
        </Show>
      </div>
      <Show when={manage()}>
        <Show when={confirming()} fallback={
          <Actions>
            <button class="btn" disabled={busy()} onClick={() => run({ op: "test" })}>{tr("Test connection")}</button>
            <button class="btn" disabled={busy()} onClick={() => setConfirming(true)}>{tr("Disconnect bot")}</button>
          </Actions>
        }>
          <p role="status">{busy() ? tr("Disconnecting…") : tr("Disconnect every session and remove the saved token from this computer?")}</p>
          <Actions>
            <button class="btn" disabled={busy()} onClick={() => setConfirming(false)}>{tr("Cancel")}</button>
            <button class="btn danger" disabled={busy()} onClick={() => run({ op: "disconnect", key: view()!.account! })}>{tr("Disconnect bot")}</button>
          </Actions>
        </Show>
      </Show>
      <Show when={!confirming() && !view()?.pending}>
        <BotProfile chat={props.chat} />
        <Forwarding chat={props.chat} />
        <VoiceNotes chat={props.chat} />
      </Show>
    </Group>
    <Show when={!confirming()}>
      <Show when={view()?.pending} fallback={<>
        <Destinations chat={props.chat} onPick={() => setManage(false)} />
        <ProgressRules chat={props.chat} />
        <BadgeLegend />
      </>}>
        <PairGroup chat={props.chat} />
      </Show>
    </Show>
  </>;
}

// Use prefiltered previews at the actual display sizes. The full JPEG is
// reserved for Telegram uploads and never loaded by the settings WebView.
function AvatarPhoto(props: { avatar: BotAvatar; size: 36 | 64 }) {
  const url = (scale: number) => `/telegram/${props.avatar}-${props.size * scale}.webp`;
  return <img class="tg-profile-icon" alt="" width={props.size} height={props.size}
    src={url(1)} srcset={`${url(1)} 1x, ${url(2)} 2x`} />;
}

function BotProfile(props: { chat: Chat }) {
  const { view, busy, run } = props.chat;
  const [choice, setChoice] = createSignal<BotAvatar>();
  const [expanded, setExpanded] = createSignal(false);
  const profile = () => view()?.profile;
  const syncing = () => profile()?.status === "syncing";
  const defaultPhoto = "shadow";
  // Custom profiles have no selected Zerus photo. Older builds saved a placeholder.
  const savedPhoto = () => profile()?.status === "custom" ? undefined : profile()?.avatar;
  const options = [
    ["original", () => tr("Original")],
    ["carapace", () => tr("Carapace")],
    ["watcher", () => tr("Watcher")],
    ["shadow", () => tr("Shadow")],
    ["hood_armor", () => tr("Chitin")],
    ["larva", () => tr("Larva")],
    ["squint", () => tr("Squint")],
    ["ambush", () => tr("Ambush")],
    ["crest", () => tr("Crest")],
    ["sting", () => tr("Sting")],
  ] as const;
  const more = [
    ["frost", () => tr("Frost")],
    ["chitin", () => tr("Emerald")],
    ["prism", () => tr("Amethyst")],
    ["flame", () => tr("Flame")],
    ["platinum", () => tr("Silver blades")],
  ] as const;
  // Keep the installed photo selectable for people who used an earlier build.
  const previous = [
    ["fold", () => tr("Paper Z")],
    ["buddy", () => tr("Bot buddy")],
    ["flight", () => tr("Flight")],
    ["prompt", () => tr("Terminal chat")],
    ["swift", () => tr("Swift bird")],
  ] as const;
  const earlier = createMemo(() => [...more, ...previous.filter(([id]) => id === savedPhoto())]);
  const photos = createMemo(() => expanded() ? [...options, ...earlier()] : options);
  const compact = createMemo(() => earlier().find(([id]) => id === choice())
    ?? earlier().find(([id]) => id === savedPhoto()));
  function choosePhoto() {
    setExpanded(false);
    // A retired photo can still appear in the bot header, never as a hidden choice.
    const saved = [...options, ...earlier()].find(([id]) => id === savedPhoto());
    setChoice(saved?.[0] ?? defaultPhoto);
  }
  function apply() {
    const avatar = choice();
    if (!avatar || syncing() || busy()) return;
    setChoice(undefined);
    void run({ op: "sync_profile", key: view()!.account!, avatar });
  }
  return <section class="tg-voice tg-profile">
    <div class="tg-line">
      <div class="tg-copy">
        <h3><Icon name="user-round-cog" size={17} />{tr("Bot profile")}</h3>
        <p role="status">
          <Switch fallback={tr("Use the Zerus photo, descriptions and command menus on Telegram.")}>
            <Match when={syncing()}>{tr("Syncing profile with Telegram…")}</Match>
            <Match when={profile()?.status === "custom"}>{tr("Your existing Telegram profile was left unchanged.")}</Match>
            <Match when={profile()?.status === "synced"}>{tr("Zerus profile applied. Sync again to restore it after changes in Telegram.")}</Match>
            <Match when={profile()?.status === "incomplete"}>{tr("Profile sync was not completed. Check Telegram before trying again.")}</Match>
          </Switch>
        </p>
      </div>
      <Show when={!choice()}>
        <button class="btn" disabled={busy() || syncing()} onClick={choosePhoto}>
          <Icon name="refresh-cw" size={14} />{tr("Sync profile…")}
        </button>
      </Show>
    </div>
    <Show when={choice()}>
      <div class="tg-avatar-list" role="group" aria-label={tr("Choose a bot photo")}>
        <For each={photos()}>{([id, label]) =>
          <button type="button" aria-pressed={choice() === id} title={id === defaultPhoto ? tr("Default") : undefined}
            disabled={busy() || syncing()} onClick={() => setChoice(id)}>
            <AvatarPhoto avatar={id} size={64} />{label()}
          </button>}
        </For>
      </div>
      <div class="tg-photo-tools">
        <Show when={!expanded() && compact()} keyed>{([id, label]) =>
          <button type="button" class="tg-earlier-photo" aria-pressed={choice() === id} disabled={busy() || syncing()}
            onClick={() => setChoice(id)}><AvatarPhoto avatar={id} size={36} />{label()}</button>}
        </Show>
        <button type="button" class="btn ghost" aria-expanded={expanded()} onClick={() => setExpanded(!expanded())}>
          {expanded() ? tr("Show less") : tr("More photos")}<Icon name="chevron-down" size={14} />
        </button>
      </div>
      <p>{tr("This replaces the public photo, descriptions and command menus for @%1. The bot’s name, username and access rules stay unchanged.", view()?.bot?.name ?? "")}</p>
      <Actions>
        <button class="btn ghost" disabled={busy()} onClick={() => setChoice(undefined)}>{tr("Cancel")}</button>
        <button class="btn primary" disabled={busy() || syncing()} onClick={apply}>{tr("Sync profile")}</button>
      </Actions>
    </Show>
  </section>;
}

function ProgressRules(props: { chat: Chat }) {
  const { view, busy, run } = props.chat;
  const [adding, setAdding] = createSignal(false);
  const [draft, setDraft] = createSignal("");
  let firstRule!: HTMLDivElement;
  onMount(() => {
    if (props.chat.focusProgress) firstRule.scrollIntoView({ block: "center" });
  });
  const defaults = () => view()?.update_defaults;
  const separate = () => defaults()?.separate_messages !== false;
  const ids = createMemo(() => [...new Set([
    ...(view()?.forums ?? []).flatMap(f => f.project ? [f.project] : Object.keys(f.overrides ?? {})),
    ...Object.keys(defaults()?.projects ?? {}),
    ...(draft() ? [draft()] : []),
  ])]);
  const available = createMemo(() => {
    const visible = new Set(ids());
    return grouping().headers.filter(h => h.accessible && !visible.has(h.id));
  });
  const save = (project: string | null, enabled: boolean | null) =>
    run({ op: "update_defaults", key: view()!.account!, project, enabled });

  function Rule(row: { project: string | null }) {
    const name = () => row.project === null ? tr("All projects") : projectName(row.project);
    const value = () => row.project === null ? undefined : defaults()?.projects[row.project];
    const custom = () => typeof value() === "boolean";
    const enabled = () => custom() ? !!value() : !!defaults()?.enabled;
    return <div ref={el => { if (row.project === null) firstRule = el; }} class="tg-rule" classList={{ project: row.project !== null }}>
      <Icon name={row.project === null ? "layers" : "folder"} size={17} />
      <bdi>{name()}</bdi>
      <div class="chat-rule">
        <span>{row.project === null ? tr("Global rule") : custom() ? tr("Custom rule") : tr("Same as all projects")}</span>
        <Show when={custom()}>
          <button class="chat-action" disabled={busy()} aria-label={tr("Use global rule for %1", name())}
            onClick={() => save(row.project, null)}>
            <Icon name="rotate-ccw" size={14} />{tr("Use global rule")}
          </button>
        </Show>
      </div>
      <button class="chat-toggle" role="switch" aria-label={tr("Progress updates for %1", name())}
        aria-checked={enabled()} disabled={busy() || (row.project !== null && !headerOf(row.project)?.accessible)}
        onClick={() => save(row.project, !enabled())}>
        <span class="switch" classList={{ on: enabled() }} aria-hidden="true" />
      </button>
    </div>;
  }
  return <Group class="tg-progress" title={trNoop("Progress updates")}
    hint={trNoop("Private topics show temporary previews. Final replies use normal notifications.")}>
    <Row label={trNoop("Progress in groups")} for="telegram-group-progress"
      hint={separate()
        ? tr("Each update arrives without sound. Telegram may still show a banner.")
        : tr("Zerus updates the bot’s copy of your prompt. When there’s no editable copy, you’ll only see the typing indicator.")}>
      <Dropdown id="telegram-group-progress" aria-label={tr("Progress in groups")}
        value={separate() ? "separate" : "inline"} disabled={busy()}
        options={[
          { value: "separate", label: tr("Separate messages") },
          { value: "inline", label: tr("No new messages") },
        ]}
        onChange={value => run({ op: "group_progress", key: view()!.account!, separate_messages: value === "separate" })} />
    </Row>
    <p class="dlg-detail">{tr("Send /progress in Telegram to change one chat or the whole group. A chat rule takes priority over its group, and a group rule takes priority over project settings.")}</p>
    <For each={view()?.group_rules}>{rule =>
      <div class="tg-rule">
        <Icon name="message-square" size={17} />
        <bdi>{rule.title}</bdi>
        <div class="chat-rule">
          <span>{tr("Group rule")}</span>
          <button class="chat-action" disabled={busy()} aria-label={tr("Reset group rule for %1", rule.title)}
            onClick={() => run({ op: "forum_updates", key: rule.key, enabled: null })}>
            <Icon name="rotate-ccw" size={14} />{tr("Use project settings")}
          </button>
        </div>
        <button class="chat-toggle" role="switch" aria-label={tr("Progress updates in group %1", rule.title)}
          aria-checked={rule.enabled} disabled={busy()}
          onClick={() => run({ op: "forum_updates", key: rule.key, enabled: !rule.enabled })}>
          <span class="switch" classList={{ on: rule.enabled }} aria-hidden="true" />
        </button>
      </div>
    }</For>
    <Rule project={null} />
    <For each={ids()}>{id => <Rule project={id} />}</For>
    <Show when={available().length}>
      <Show when={adding()} fallback={
        <button class="chat-action" disabled={busy()} onClick={() => setAdding(true)}>
          <Icon name="plus" />{tr("Customize another project")}
        </button>
      }>
        <div class="tg-project">
          <label for="progress-project">{tr("Zerus project")}</label>
          <Dropdown id="progress-project" value="" disabled={busy()}
            options={[{ value: "", label: tr("Choose a project"), disabled: true }, ...available().map(h => ({ value: h.id, label: h.name }))]}
            onChange={id => { setDraft(id); setAdding(false); }} />
          <button class="btn ghost" onClick={() => setAdding(false)}>{tr("Cancel")}</button>
        </div>
      </Show>
    </Show>
  </Group>;
}

function BadgeLegend() {
  const groups = [
    ["global", () => tr("Shared group"), () => tr("For all projects")],
    ["project", () => tr("Project group"), () => tr("For one project")],
    ["session", () => tr("Session group"), () => tr("Only for this session")],
  ] as const;
  return <>
    <Group class="tg-legend" title={trNoop("Card icons")}
      hint={trNoop("The paper plane color shows where you chose the Telegram group.")}>
      <div class="tg-colors">
        <For each={groups}>{([scope, label, meaning]) =>
          <div class="tg-line">
            <span class="chat-badge" data-scope={scope}>{telegram.badge()}</span>
            <div class="tg-copy"><strong>{label()}</strong><p>{meaning()}</p></div>
          </div>}
        </For>
      </div>
    </Group>
    <p class="tg-notice"><Icon name="info" size={15} />{tr("Use External Chat in the session menu to change progress updates for that session only.")}</p>
  </>;
}

function Forwarding(props: { chat: Chat }) {
  const { busy, run, view } = props.chat;
  const delay = () => view()?.collection_delay ?? "ten";
  return <section class="tg-voice">
    <div class="tg-line">
      <div class="tg-copy">
        <h3><Icon name="clock" size={17} />{tr("Collect forwards")}</h3>
        <p>{delay() === "manual"
          ? tr("Forwards and photos wait for Send now. Other messages are sent immediately unless a collection is open.")
          : tr("Forwards and albums form one message. Each addition restarts the timer. A single photo waits 3 seconds.")}</p>
        <p>{tr("Tap Add more in Telegram to pause the timer or use /collect to start a collection.")}</p>
      </div>
      <Dropdown aria-label={tr("Send collected messages")} value={delay()} disabled={busy()}
        options={[
          { value: "five", label: tr("After 5 seconds") },
          { value: "ten", label: tr("After 10 seconds") },
          { value: "thirty", label: tr("After 30 seconds") },
          { value: "manual", label: tr("Only on confirmation") },
        ]}
        onChange={value => run({ op: "collection_delay", key: view()!.account!, delay: value as CollectionDelay })} />
    </div>
  </section>;
}

function VoiceNotes(props: { chat: Chat }) {
  const { busy, run, view } = props.chat;
  const [choosing, setChoosing] = createSignal(false);
  const [choice, setChoice] = createSignal("");
  const active = () => view()?.voice;
  const options = () => view()?.voice_options ?? [];
  const selected = () => options().find(item => item.key === choice());
  const label = (p: ChatSpeechProvider) => tr("%1 on %2", p.name, p.computer);
  async function pick() {
    setChoice("");
    setChoosing(true);
    await run({ op: "voice_options", key: view()!.account! });
    const first = options().find(({ provider }) => provider.profile_id === active()?.profile_id && provider.computer === active()?.computer)
      ?? options().find(item => item.provider.adapter === "gigaam") ?? options()[0];
    if (first) setChoice(first.key);
    if (!view()?.voice_options) setChoosing(false);
  }
  function save(key: string | null) {
    setChoosing(false);
    void run({ op: "voice", key: view()!.account!, choice: key });
  }
  return <section class="tg-voice">
    <div class="tg-line">
      <div class="tg-copy">
        <h3><Icon name="mic" size={17} />{tr("Voice notes")}
          <span class="tg-status">{active() ? tr("Enabled") : tr("Off")}</span>
        </h3>
        <p>{active() ? tr("%1 transcribes your voice notes for all linked chats.", label(active()!))
          : tr("Send voice notes up to 2 minutes long. The agent receives the transcript.")}</p>
      </div>
      <Show when={!choosing()}>
        <div class="tg-buttons">
          <button class="btn" disabled={busy()} onClick={pick}>{active() ? tr("Change provider") : tr("Choose provider")}</button>
          <Show when={active()}>
            <button class="btn ghost" disabled={busy()} onClick={() => save(null)}>{tr("Turn off voice notes")}</button>
          </Show>
        </div>
      </Show>
    </div>
    <Show when={choosing()}>
      <Show when={!busy()} fallback={<p role="status">{tr("Looking for voice providers…")}</p>}>
        <Show when={selected()} fallback={<p role="status">{tr("No providers available. Set one up in Settings → Voice.")}</p>}>
          {item => <>
            <Dropdown aria-label={tr("Voice provider")} value={choice()} onChange={setChoice}
              options={options().map(o => ({ value: o.key, label: label(o.provider) }))} />
            <p>{item().provider.adapter === "openai_http"
              ? tr("All linked chats will send your recordings to the HTTP service configured for %1.", label(item().provider))
              : tr("GigaAM will process your recordings on %1 for all linked chats.", item().provider.computer)}</p>
          </>}
        </Show>
      </Show>
      <Actions>
        <button class="btn ghost" disabled={busy()} onClick={() => setChoosing(false)}>{tr("Cancel")}</button>
        <Show when={selected()}><button class="btn primary" disabled={busy()} onClick={() => save(choice())}>
          {active() ? tr("Use provider") : tr("Enable voice notes")}
        </button></Show>
      </Actions>
    </Show>
  </section>;
}

function PairGroup(props: { chat: Chat }) {
  const { view, busy, run } = props.chat;
  const project = () => view()?.forum_project ?? null;
  const scope = () => project() === null ? tr("All projects") : projectName(project()!);
  const previous = () => view()?.forums?.find(f => f.project === project());
  return <Group class="tg-pair">
    <div class="tg-copy" role="status">
      <Show when={view()?.group} fallback={<>
        <h3>{tr("Finish choosing a group in Telegram")}</h3>
        <strong><bdi>{scope()}</bdi></strong>
        <ol>
          <li>{tr("Select a private group with topics enabled.")}</li>
          <li>{tr("Give the bot permission to manage topics.")}</li>
          <li>{tr("Return here to confirm the group.")}</li>
        </ol>
      </>}>
        {title => <>
          <h3>{tr("Confirm the Telegram group")}</h3>
          <div class="tg-route"><bdi>{scope()}</bdi><Icon name="arrow-right" /><strong><bdi>{title()}</bdi></strong></div>
          <Show when={previous()}>{old =>
            <p>{tr("This replaces %1 for new exports. Existing sessions keep their groups.", old().title)}</p>}
          </Show>
          <p class="tg-notice"><Icon name="lock" />{tr("Everyone in this group can read exported messages and files.")}</p>
          <p>{tr("Only you can send messages to the agent at first. After linking, choose Access to add trusted accounts.")}</p>
          <p>{previous()?.automatic ? tr("New sessions will be exported automatically.")
            : tr("After linking, add sessions manually or turn on automatic export.")}</p>
          <Show when={Object.keys(previous()?.overrides ?? {}).length}>
            <p>{tr("Project exceptions will also apply to this group.")}</p>
          </Show>
        </>}
      </Show>
    </div>
    <Actions>
      <button class="btn" disabled={busy()} onClick={() => run({ op: "cancel", ticket: view()!.pending! })}>{tr("Cancel")}</button>
      <Show when={view()?.group} fallback={
        <button class="btn" disabled={busy()} onClick={() => run({ op: "select_forum", key: view()!.account!, project: project() })}>
          {tr("Open Telegram again")}<Icon name="external-link" />
        </button>
      }>
        <button class="btn primary" disabled={busy()} onClick={() => run({ op: "confirm", ticket: view()!.pending! })}>
          {tr("Use group")}
        </button>
      </Show>
    </Actions>
  </Group>;
}

function AutoExport(props: { chat: Chat; forum: ChatForum; project: string | null; onChange?: () => void }) {
  const id = createUniqueId();
  const [shown, show] = createSignal(false);
  let control!: HTMLButtonElement;
  const checked = () => props.project === null ? !!props.forum.automatic : automaticFor(props.forum, props.project);
  const label = () => props.project === null ? tr("Default auto-export for %1", props.forum.title)
    : tr("Auto-export for %1", projectName(props.project));
  const hint = () => props.project === null
    ? tr("Export new sessions started on this computer to “%1” by default. Project settings take priority.", props.forum.title)
    : tr("Export new sessions started on this computer in “%1” to “%2”. Existing sessions stay unchanged.", projectName(props.project), props.forum.title);
  return <>
    <button ref={control} id={id} type="button" class="tg-auto" role="switch" aria-checked={checked()}
      aria-label={label()} aria-describedby={shown() ? id + "-hint" : undefined}
      disabled={props.chat.busy() || (props.project !== null && !headerOf(props.project)?.accessible)}
      onMouseEnter={() => show(true)} onMouseLeave={() => show(false)}
      onFocus={() => show(true)} onBlur={() => show(false)}
      onKeyDown={e => {
        if (e.key === "Escape" && shown()) { e.stopPropagation(); e.preventDefault(); show(false); }
      }}
      onClick={() => {
        show(false);
        void props.chat.run({ op: "automatic", key: props.forum.key, project: props.project, enabled: !checked() });
        props.onChange?.();
      }}>
      {tr("Auto-export")}
      <span class="switch" classList={{ on: checked() }} aria-hidden="true" />
    </button>
    <Show when={shown()}>
      <AnchoredTooltip id={id + "-hint"} anchor={control} dismiss={() => show(false)}>{hint()}</AnchoredTooltip>
    </Show>
  </>;
}

function Exceptions(props: { chat: Chat; forum: ChatForum; projects: ChatForum[] }) {
  const [adding, setAdding] = createSignal(false);
  const [selected, setSelected] = createSignal("");
  const dedicated = createMemo(() => new Set(props.projects.map(f => f.project)));
  const ids = createMemo(() => [...new Set([...Object.keys(props.forum.overrides ?? {}), ...Object.keys(props.forum.access_projects ?? {})])].filter(id => !dedicated().has(id)));
  const available = createMemo(() => {
    const excluded = new Set([...dedicated(), ...ids()]);
    return grouping().headers.filter(h => h.accessible && !excluded.has(h.id));
  });
  const close = () => { setSelected(""); setAdding(false); };
  function Exception(row: { project: string; draft?: boolean }) {
    return <div class="tg-destination tg-exception">
      <bdi>{projectName(row.project)}</bdi>
      <AutoExport chat={props.chat} forum={props.forum} project={row.project} onChange={row.draft ? close : undefined} />
      <div class="tg-buttons">
        <AccessButton scopeKey={props.forum.key} project={row.project} count={props.forum.access_projects?.[row.project] ?? props.forum.access_count}
          title={projectName(row.project)} group={props.forum.title}
          bot={props.chat.view()!.bot!.name} disabled={props.chat.busy() || !headerOf(row.project)?.accessible}
          refresh={() => { close(); void props.chat.run({ op: "status" }); }} />
        <Show when={!row.draft && Object.hasOwn(props.forum.overrides ?? {}, row.project)}>
          <button class="btn ghost" aria-label={tr("Use default for %1", projectName(row.project))} disabled={props.chat.busy()}
            onClick={() => props.chat.run({ op: "inherit_automatic", key: props.forum.key, project: row.project })}>
            {tr("Use default")}
          </button>
        </Show>
      </div>
    </div>;
  }
  return <>
    <For each={ids()}>{id => <Exception project={id} />}</For>
    <Show when={available().length}>
      <Show when={adding()} fallback={
        <button class="btn ghost" disabled={props.chat.busy()} onClick={() => setAdding(true)}>
          <Icon name="plus" />{tr("Customize by project")}
        </button>
      }>
        <div class="tg-project">
          <label for="telegram-exception">{tr("Zerus project")}</label>
          <Dropdown id="telegram-exception" value={selected()} disabled={props.chat.busy()}
            options={[{ value: "", label: tr("Choose a project"), disabled: true }, ...available().map(h => ({ value: h.id, label: h.name }))]}
            onChange={setSelected} />
          <button class="btn ghost" onClick={close}>{tr("Cancel")}</button>
        </div>
        <Show when={available().some(h => h.id === selected())}>
          <Exception project={selected()} draft />
        </Show>
      </Show>
    </Show>
  </>;
}

function Destinations(props: { chat: Chat; onPick: () => void }) {
  const { view, busy, run } = props.chat;
  const forums = () => view()?.forums ?? [];
  const shared = () => forums().find(f => f.project === null);
  const projects = createMemo(() => forums().filter(f => f.project !== null));
  const available = createMemo(() => {
    const linked = new Set(projects().map(f => f.project));
    return grouping().headers.filter(h => h.accessible && !linked.has(h.id));
  });
  const [adding, setAdding] = createSignal(false);
  const [project, setProject] = createSignal("");
  const [removeKey, setRemoving] = createSignal<string>();
  const removing = () => forums().find(f => f.key === removeKey())?.key;
  const eligible = () => available().some(h => h.id === project());
  function choose(id: string | null) {
    props.onPick();
    void run({ op: "select_forum", key: view()!.account!, project: id });
  }

  function Destination(row: { forum: ChatForum }) {
    const name = () => row.forum.project ? projectName(row.forum.project) : tr("All projects");
    const inherits = () => row.forum.project ? shared() : undefined;
    return <div class="tg-saved">
      <div class="tg-destination">
        <div class="tg-route">
          <bdi>{name()}</bdi><Icon name="arrow-right" />
          <button type="button" class="tg-group-link" role="link" disabled={busy()}
            title={tr("Open “%1” in Telegram", row.forum.title)} aria-label={tr("Open “%1” in Telegram", row.forum.title)}
            onClick={() => run({ op: "open_forum", key: row.forum.key })}>
            <bdi>{row.forum.title}</bdi><Icon name="external-link" size={13} />
          </button>
        </div>
        <Show when={removing() !== row.forum.key}>
          <AutoExport chat={props.chat} forum={row.forum} project={row.forum.project} />
          <div class="tg-buttons">
            <Show when={!row.forum.project || headerOf(row.forum.project)?.accessible}>
              <AccessButton scopeKey={row.forum.key} project={row.forum.project} count={row.forum.access_count}
                title={name()} group={row.forum.title}
                bot={view()!.bot!.name} disabled={busy()} refresh={() => void run({ op: "status" })} />
              <button class="btn" disabled={busy()} aria-label={tr("Change group for %1", name())} onClick={() => choose(row.forum.project)}>
                {tr("Change group")}
              </button>
            </Show>
            <button class="btn ghost" disabled={busy()} aria-label={tr("Unlink %1", row.forum.title)}
              onClick={() => { setAdding(false); setRemoving(row.forum.key); }}>{tr("Unlink")}</button>
          </div>
        </Show>
      </div>
      <Show when={!row.forum.project && removing() !== row.forum.key}>
        <Exceptions chat={props.chat} forum={row.forum} projects={projects()} />
      </Show>
      <Show when={removing() === row.forum.key}>
        <p role="status">{inherits() ? tr("New exports for this project will go to %1. Existing sessions keep their groups.", shared()!.title)
          : tr("Stop using this group for new exports? Existing sessions keep their groups.")}</p>
        <Show when={inherits()}>{fallback => <p>{automaticFor(fallback(), row.forum.project!)
          ? tr("New sessions connect automatically") : tr("Connect sessions manually")}</p>}</Show>
        <Actions>
          <button class="btn" disabled={busy()} onClick={() => setRemoving(undefined)}>{tr("Cancel")}</button>
          <button class="btn" disabled={busy()} onClick={() => run({ op: "remove_forum", key: row.forum.key })}>{tr("Unlink group")}</button>
        </Actions>
      </Show>
    </div>;
  }

  return <>
    <Group class="tg-groups">
      <Show when={!forums().length}>
        <p class="tg-intro">{tr("Use a private Telegram group with topics enabled. When prompted, let the bot manage topics.")}</p>
      </Show>
      <section>
        <div class="tg-line">
          <div class="tg-copy">
            <h3><Icon name="layers" size={17} />{tr("Shared group for all projects")}</h3>
            <p>{tr("Each session gets its own topic, named “Project: Session”.")}</p>
            <Show when={!shared()}><p>{tr("No group selected")}</p></Show>
          </div>
          <Show when={!shared() && !adding() && !removing()}>
            <button class="btn" classList={{ primary: !forums().length }} disabled={busy()} onClick={() => choose(null)}>
              {tr("Choose group in Telegram")}<Icon name="external-link" />
            </button>
          </Show>
        </div>
        <Show when={shared()} keyed>{forum => <Destination forum={forum} />}</Show>
      </section>
      <section>
        <div class="tg-line">
          <div class="tg-copy">
            <h3><Icon name="folder" size={17} />{tr("Project groups")}</h3>
            <p>{tr("A project can use its own group instead. Topics use just the session name.")}</p>
          </div>
          <Show when={!adding() && !removing() && (available().length || !projects().length)}>
            <button class="btn" disabled={busy()} onClick={() => { setProject(""); setAdding(true); }}>
              <Icon name="plus" />{tr("Add project group")}
            </button>
          </Show>
        </div>
        <Show when={adding()}>
          <div class="tg-project">
            <Show when={available().length} fallback={<p role="status">{grouping().loaded ? tr("No other projects are available.") : tr("Loading projects…")}</p>}>
              <label for="telegram-project">{tr("Zerus project")}</label>
              <Dropdown id="telegram-project" value={eligible() ? project() : ""} disabled={busy()}
                options={[{ value: "", label: tr("Choose a project"), disabled: true }, ...available().map(h => ({ value: h.id, label: h.name }))]}
                onChange={setProject} />
            </Show>
            <div class="tg-buttons">
              <button class="btn ghost" disabled={busy()} onClick={() => setAdding(false)}>{tr("Cancel")}</button>
              <Show when={eligible()}>
                <button class="btn primary" disabled={busy()} onClick={() => choose(project())}>
                  {tr("Choose group in Telegram")}<Icon name="external-link" />
                </button>
              </Show>
            </div>
          </div>
        </Show>
        <For each={projects()}>{forum => <Destination forum={forum} />}</For>
      </section>
    </Group>
    <Show when={forums().length} fallback={
      <div class="tg-copy tg-single">
        <h3>{tr("Prefer a separate group for one session?")}</h3>
        <p>{tr("Open the session menu → External Chat → Select Telegram Group. Choose a private group without topics.")}</p>
      </div>
    }>
      <div class="tg-copy tg-single">
        <p>{tr("To connect an existing session, open its menu, choose External Chat and select the group.")}</p>
      </div>
    </Show>
  </>;
}
