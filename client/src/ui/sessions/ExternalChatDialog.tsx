import { createEffect, createMemo, createSignal, mapArray, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { Portal } from "solid-js/web";
import { availableMessengers } from "../../extensions/messaging";
import { tr } from "../../i18n";
import { chatError, createChatView, setChatTarget, showProgressOnOpen, type ChatTarget } from "../../store/externalChat";
import { Dropdown } from "../lib/Dropdown";
import { AccessButton } from "./ChatAccess";
import { Icon } from "../lib/icons";

export default function ExternalChatDialog(props: ChatTarget) {
  const clients = mapArray(availableMessengers, provider => ({
    provider, ...createChatView(provider, props.selection),
  }));
  const [picked, setPicked] = createSignal<string>();
  const configured = () => clients().filter(c => c.view()?.account);
  const integrations = () => configured().map(c => ({ value: c.provider.id, label: tr(c.provider.settings.label) }));
  const current = createMemo(() => clients().find(c => c.view()?.binding || c.view()?.pending)
    ?? configured().find(c => c.provider.id === picked()) ?? configured()[0] ?? clients()[0]);
  createEffect(() => { if (!current()) setChatTarget(undefined); });
  return <Show when={current()} keyed>{client => {
    const { provider, view, busy, problem, confirming, setConfirming, run } = client;
    const [initialUpdates, setInitialUpdates] = createSignal<boolean>();
    const [explaining, setExplaining] = createSignal(false);
    const [personal, setPersonal] = createSignal<boolean>();
    const [move, setMove] = createSignal<{ key: string; destination: string }>();
    const isPrivate = () => !!view()?.private_topic;
    const privateChoice = () => provider.privateTopics && (personal() ?? !view()?.suggested);
    const moveTo = () => isPrivate() ? view()?.suggested?.key : view()?.account;
    const moving = () => !!move() && move()?.key === view()?.binding && move()?.destination === moveTo();
    const moveLabel = () => isPrivate() ? tr("Move to “%1”", view()?.suggested?.title ?? "") : tr("Move to private topic");
    const updateChoice = () => initialUpdates() === undefined ? {} : { updates: initialUpdates() };
    const custom = () => (view()?.binding ? view()?.update_override : initialUpdates()) !== undefined;
    const groupRule = () => view()?.binding || (!privateChoice() && !view()?.pending) ? view()?.update_group : undefined;
    const enabled = () => view()?.binding ? !!view()?.updates : initialUpdates() ?? groupRule() ?? !!view()?.updates;
    const needsAttention = () => view()?.paused || problem() || view()?.missed_notice;
    const hint = () => tr("Private topics show temporary previews. Group delivery follows Telegram settings in Zerus. Final replies use normal notifications.");
    function changeUpdates(value?: boolean) {
      const key = view()?.binding;
      if (key) void run({ op: "updates", key, enabled: value ?? null });
      else setInitialUpdates(value);
    }
    createEffect(() => { if (view()?.binding) setInitialUpdates(undefined); });
    const topic = () => isPrivate() || view()?.scope === "project" || view()?.scope === "global";
    const inactive = () => props.inactive || !props.selection.run || !props.selection.conversation;
    let dialog!: HTMLDialogElement;
    const close = () => setChatTarget(undefined);
    onMount(() => dialog.showModal());
    onCleanup(() => dialog.close());
    function settings() {
      close();
      void import("../screens/settings/sections").then(m => m.openSettings(provider.settings.id));
    }
    return <Portal>
      <dialog ref={dialog} class="dlg external-chat" style={{ width: "504px" }} aria-labelledby="external-chat-title"
        onCancel={e => { e.preventDefault(); close(); }}>
        <div class="dlg-head">
          <h2 id="external-chat-title">{tr("External Chat")}</h2><span class="grow" />
          <Show when={view()?.binding}>
            <span class="chat-status" classList={{ attention: !!needsAttention() }} role="status">
              <Icon name={needsAttention() ? "triangle-alert" : "check"} size={14} />
              {needsAttention() ? tr("Needs attention") : tr("Connected")}
            </span>
          </Show>
          <button class="icon-btn" aria-label={tr("Close")} onClick={close}><Icon name="x" size={16} /></button>
        </div>
        <div class="dlg-body">
          <div class="chat-session"><Icon name="terminal" size={14} /><bdi>{props.title}</bdi></div>
          <Show when={view()?.account && !view()?.binding}>
            <Show when={integrations().length > 1} fallback={
              <div class="set-row"><span>{tr(provider.settings.label)}</span><bdi>@{view()?.bot?.name}</bdi></div>
            }>
              <div class="set-row">
                <label for="chat-integration">{tr("Integration")}</label>
                <Dropdown id="chat-integration" class="field" value={provider.id} options={integrations()}
                  disabled={busy() || !!view()?.binding || !!view()?.pending} onChange={setPicked} />
              </div>
              <div class="set-row"><span>{tr("Bot")}</span><bdi>@{view()?.bot?.name}</bdi></div>
            </Show>
          </Show>
          <Switch>
            <Match when={!view()}><Show when={busy()}>{tr("Loading…")}</Show></Match>
            <Match when={!view()?.binding && inactive()}>{tr("Resume this session before connecting an external chat.")}</Match>
            <Match when={!view()?.account}>{tr(provider.connectHint)}</Match>
            <Match when={view()?.binding}>
              <div class="chat-destination">
                <span class="chat-badge" data-scope={view()?.scope ?? "session"}>{provider.badge()}</span>
                <div>
                  <strong><bdi>{isPrivate() ? tr("Only you") : view()?.chat}</bdi></strong>
                  <div class="chat-route">
                    <span>{isPrivate() ? tr("Private topic") : topic() ? (view()?.scope === "project" ? tr("Project group") : tr("Shared group")) : tr("Session group")}</span>
                    <Show when={view()?.bot}><bdi>@{view()?.bot?.name}</bdi></Show>
                  </div>
                </div>
              </div>
              <Show when={view()?.missed_notice}>{notice =>
                <div class="set-row">
                  <span role="alert">{tr("An incoming message was not delivered to this session. Check Activity before resending.")}</span>
                  <button class="btn" disabled={busy() || confirming()} onClick={() => run({ op: "dismiss", key: view()!.binding!, notice: notice() })}>{tr("Dismiss")}</button>
                </div>}
              </Show>
            </Match>
            <Match when={view()?.pending}>
              <Show when={view()?.group} fallback={<p role="status">{tr(provider.groupHint)}</p>}>
                {group => <div class="set-row"><span>{tr("Group")}</span><strong><bdi>{group()}</bdi></strong></div>}
              </Show>
            </Match>
            <Match when={view()?.account && !view()?.problem}>
              <div class="chat-choices" role="group" aria-label={tr("Destination")}>
                <Show when={provider.privateTopics}>
                  <button class="chat-destination" aria-pressed={privateChoice()} disabled={busy()} onClick={() => setPersonal(true)}>
                    <span class="chat-badge" data-scope="session">{provider.badge()}</span>
                    <span><strong>{tr("Only you")}</strong><span class="chat-route">{tr("A private topic with the bot. No messages go to a group.")}</span></span>
                    <Show when={privateChoice()}><Icon name="check" size={17} /></Show>
                  </button>
                </Show>
                <Show when={view()?.suggested}>{forum =>
                  <button class="chat-destination" aria-pressed={!privateChoice()} disabled={busy()} onClick={() => setPersonal(false)}>
                    <span class="chat-badge" data-scope={forum().project ? "project" : "global"}>{provider.badge()}</span>
                    <span><strong><bdi>{forum().title}</bdi></strong><span class="chat-route">{forum().project ? tr("Project group") : tr("Shared group")}</span></span>
                    <Show when={!privateChoice()}><Icon name="check" size={17} /></Show>
                  </button>}
                </Show>
              </div>
            </Match>
          </Switch>
          <Show when={view()?.binding || (view()?.account && !inactive() && !view()?.problem)}>
            <div class="chat-progress">
              <Icon name="message-square" size={17} />
              <div>
                <strong>{tr("Progress updates")}</strong>
                <button class="icon-btn" title={hint()} aria-label={hint()} aria-expanded={explaining()}
                  onClick={() => setExplaining(!explaining())}><Icon name="info" size={14} /></button>
                <Show when={explaining()}><p class="dlg-detail">{hint()}</p></Show>
                <div class="chat-rule">
                  <Show when={custom()} fallback={
                    <button class="chat-action" disabled={busy() || confirming() || !!view()?.pending} onClick={() => { showProgressOnOpen(provider); settings(); }}>
                      <bdi>{groupRule() !== undefined ? tr("Same as Telegram group") : view()?.update_project ? tr("As in project %1", view()!.update_project!) : tr("Same as all projects")}</bdi>
                      <Icon name="chevron-right" size={13} />
                    </button>
                  }>
                    <span>{tr("Custom rule")}</span>
                    <button class="chat-action" disabled={busy() || confirming()} onClick={() => changeUpdates()}>
                      <Icon name="rotate-ccw" size={13} />{groupRule() !== undefined ? tr("Use group rule") : view()?.update_project ? tr("Use project rule") : tr("Use global rule")}
                    </button>
                  </Show>
                </div>
              </div>
              <button class="chat-toggle" role="switch" aria-checked={enabled()} aria-label={tr("Send progress updates")}
                disabled={busy() || confirming()} onClick={() => changeUpdates(!enabled())}>
                <span class="switch" classList={{ on: enabled() }} aria-hidden="true" />
              </button>
            </div>
          </Show>
          <Show when={view()?.binding && !isPrivate() && provider.id === "messaging.telegram" && view()?.bot}>
            <AccessButton scopeKey={view()!.binding!} selection={props.selection} title={props.title} group={view()!.chat!}
              summary={view()?.trusted_count === 0 ? tr("Only you") : view()?.trusted_count ? tr("You + %1", String(view()?.trusted_count)) : tr("Manage access")}
              bot={view()!.bot!.name} disabled={busy() || confirming()} refresh={() => void run({ op: "status" })} />
          </Show>
          <Show when={view()?.binding && !confirming() && !inactive() && provider.privateTopics && moveTo() && !needsAttention()}>
            <Show when={moving()} fallback={
              <button class="chat-action chat-move" disabled={busy()} onClick={() => setMove({ key: view()!.binding!, destination: moveTo()! })}>
                <bdi>{moveLabel()}</bdi><Icon name="chevron-right" size={14} />
              </button>}>
              <p role="alert">{isPrivate()
                ? tr("Everyone in the group will see new messages. The agent remembers the private conversation. Start a new session to keep that context separate.")
                : tr("New messages will go only to you. The group keeps its history and loses access to this session.")}</p>
            </Show>
          </Show>
          <Show when={view()?.binding && confirming()}>
            <p role="status">{busy() ? tr("Disconnecting…") : topic()
              ? tr("Disconnecting stops messages in both directions for this session. The topic and its history stay in Telegram.")
              : tr("Disconnect this session and have the bot leave the group? Chat history will be kept.")}</p>
          </Show>
          <Show when={view()?.account && !view()?.binding && !inactive() && !view()?.problem}>
            <Show when={!view()?.pending && !problem() && view()?.export_notice}>
              {notice => <div class="dlg-error" role="alert">{chatError(provider, notice())}</div>}
            </Show>
            <p class="dlg-detail">{privateChoice() && !view()?.pending ? tr("Only new messages are shared. Your group settings stay unchanged.") : tr("Everyone in the group can read new messages and agent replies and see attached files. You and trusted accounts can message the agent. Photos and files can include a caption. Limit of 10 MiB per file.")}</p>
          </Show>
          <Show when={(!inactive() || view()?.binding) && problem()}>{issue => <div class="dlg-error" role="alert">{issue()}</div>}</Show>
        </div>
        <div class="dlg-foot">
          <Switch>
            <Match when={!view()}><button class="btn" disabled={busy()} onClick={() => run({ op: "status" })}>{tr("Retry")}</button></Match>
            <Match when={!view()?.binding && inactive()}><button class="btn" onClick={close}>{tr("Close")}</button></Match>
            <Match when={!view()?.account}><button class="btn primary" onClick={settings}>{tr("Open settings")}</button></Match>
            <Match when={moving() && !needsAttention() && !inactive()}>
              <button class="btn" disabled={busy()} onClick={() => setMove(undefined)}>{tr("Cancel")}</button>
              <button class="btn primary" disabled={busy()} onClick={() => {
                const snapshot = move()!;
                setMove(undefined);
                void run({ op: "move_topic", ...snapshot });
              }}><bdi>{moveLabel()}</bdi></button>
            </Match>
            <Match when={view()?.binding}>
              <Show when={confirming()} fallback={<>
                <button class="chat-disconnect" disabled={busy()} onClick={() => setConfirming(true)}>
                  <Icon name="link" size={16} />{tr("Disconnect…")}
                </button>
                <button class="btn primary" disabled={busy()} onClick={() => run({ op: "open", key: view()!.binding! })}>
                  {tr("Open in %1", tr(provider.settings.label))}<Icon name="external-link" size={15} />
                </button>
              </>}>
                <button class="btn" disabled={busy()} onClick={() => setConfirming(false)}>{tr("Cancel")}</button>
                <button class="btn danger" disabled={busy()} onClick={() => run({ op: "unlink", key: view()!.binding! })}>
                  {tr("Disconnect")}
                </button>
              </Show>
            </Match>
            <Match when={view()?.pending}>
              <button class="btn" disabled={busy()} onClick={() => run({ op: "cancel", ticket: view()!.pending! })}>{tr("Cancel")}</button>
              <button class="btn primary" disabled={busy() || !view()?.group} onClick={() => run({ op: "confirm", ticket: view()!.pending!, ...updateChoice() })}>{tr("Connect")}</button>
            </Match>
            <Match when={view()?.problem}><button class="btn" disabled={busy()} onClick={() => run({ op: "status" })}>{tr("Retry")}</button></Match>
            <Match when={view()?.account}>
              <button class="btn" disabled={busy() || inactive()} onClick={() => run({ op: "select", key: view()!.account! })}>
                {view()?.suggested ? tr("Choose another group…") : tr(provider.selectGroup)}
              </button>
              <Show when={privateChoice()}>
                <button class="btn primary" disabled={busy() || inactive()} onClick={() => run({ op: "private_topic", key: view()!.account!, ...updateChoice() })}>
                  {tr("Connect private topic")}
                </button>
              </Show>
              <Show when={!privateChoice() && view()?.suggested}>{forum =>
                <button class="btn primary" disabled={busy() || inactive()} onClick={() => run({ op: "export", key: forum().key, ...updateChoice() })}>
                  <bdi>{tr("Connect to “%1”", forum().title)}</bdi>
                </button>}
              </Show>
            </Match>
          </Switch>
        </div>
      </dialog>
    </Portal>;
  }}</Show>;
}
