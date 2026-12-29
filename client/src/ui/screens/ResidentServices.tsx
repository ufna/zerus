import { For, Show, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { copyText } from "../../bridge";
import { residentCanRequestCopy, residents, residentViewIsCurrent, type ResidentChange, type Resident } from "../../extensions/resident";
import { sessionResidents } from "../../extensions/residentWorkspace";
import { tr, uiLanguage } from "../../i18n";
import { selected } from "../../store/ui";
import { pageHidden } from "../../store/visibility";
import { Icon } from "../lib/icons";
import "../styles/resident-services.css";

function status(item: Resident, state = item.status) {
  if (residents.issue()) return tr("Status unknown");
  if (!item.enabled) return tr("Disabled");
  switch (state) {
    case "idle": return tr("Ready");
    case "busy": return tr("Session busy");
    case "waiting": return tr("Waiting for session");
    case "paused": return tr("Paused");
    case "offline": return tr("Session offline");
    case "fault": return tr("Service stopped");
  }
}

function issue() {
  switch (residents.issue()) {
    case "unavailable": return tr("Could not check local services. Refresh to see their current status.");
    case "stale": return tr("This service changed. Refresh before continuing.");
    case "busy": return tr("The service is busy. Refresh in a moment.");
    case "invalid": return tr("This action is unavailable. Refresh to review the service.");
    case "unknown": return tr("The result is unknown. Refresh and check the session before continuing.");
    case "copyUnknown": return tr("Zerus could not confirm the save. Check the folder and refresh before trying again.");
  }
}

function copyMessage(result: ReturnType<typeof residents.copyResult>) {
  switch (result) {
    case "saved": return tr("Copy saved.");
    case "exists": return tr("A file with this name already exists. Zerus left it unchanged. Choose another folder.");
    case "destination": return tr("Zerus could not save safely in this folder. Choose another folder.");
    case "receipt": return tr("The original sent text is unavailable. No copy was saved.");
  }
}

function receipt(item: Resident) {
  if (item.last?.interrupt) {
    switch (item.last.outcome) {
      case "accepted": return tr("Interrupt requested. Check the session to see whether the turn ended.");
      case "refused": return tr("Interrupt not sent.");
      case "unknown": return tr("Interrupt delivery is unknown. Zerus will not retry. Check the session.");
    }
  }
  if (item.follow && item.last?.start) return;
  if (item.last?.start) {
    switch (item.last.outcome) {
      case "accepted": return item.last.session ? tr("Codex session started.") : tr("Launch accepted. Check Sessions for the new Codex session.");
      case "refused": return tr("Session launch declined.");
      case "unknown": return tr("Zerus could not confirm the launch. Further actions are blocked. Check Sessions for the new Codex session.");
    }
  }
  const recipient = item.last?.recipient === "secondary" ? item.secondary! : item;
  switch (item.last?.outcome) {
    case "accepted":
      switch (item.last.comparison) {
        case "held": return item.status === "fault" ? tr("Zerus received the reply without sharing it with the extension.") : undefined;
        case "waiting": return item.status === "fault" ? tr("Last message accepted for delivery.")
          : tr("No reply yet. Code %1 requires a file comparison.", item.last.compare!);
        case "matched": return tr("The selected file matched the sent text. The extension received code %1.", item.replyCode!);
        case "changed": return tr("The selected file differed from the sent text. The extension received only that result.");
        case "skipped": return tr("The recipient returned code %1. No comparison was needed.", item.replyCode!);
      }
      if (item.replyCode !== undefined) return item.pending
        ? tr("The recipient returned code %1 for the previous message.", item.replyCode)
        : tr("The recipient returned code %1.", item.replyCode);
      if (item.reply && item.enabled && !item.pending && !residents.issue()
        && (recipient.status === "idle" || recipient.status === "busy"))
        return tr("Waiting for the recipient to reply.");
      return tr("Last message accepted for delivery.");
    case "refused": return tr("Last message declined.");
    case "unknown": return tr("Delivery unknown. Further sends are blocked. Check the session.");
  }
}

function SessionRows(props: { item: Resident; rows: Pick<Resident, "target" | "status">[]; recipients?: boolean }) {
  return <section class="resident-watch">
    <p class="resident-observation">
      <Icon name={props.recipients ? "send" : "eye"} size={15} />
      {props.recipients ? tr("Possible recipients") : tr("Status only")}
    </p>
    <dl><For each={props.rows}>{(row, index) =>
      <div>
        <dt>
          <Show when={props.recipients}><span class="resident-status">{index() ? tr("Second session") : tr("Primary session")} </span></Show>
          <bdi>{row.target.name}</bdi>
        </dt>
        <dd class="resident-status" classList={{ ready: !residents.issue() && props.item.enabled && row.status === "idle" }}>
          {status(props.item, row.status)}
        </dd>
      </div>
    }</For></dl>
  </section>;
}

function turnStart(marker: string) {
  // Date alone would round away differences between turns within a millisecond.
  const [seconds, fraction] = marker.split(".");
  const clock = new Intl.DateTimeFormat(uiLanguage(), { dateStyle: "medium", timeStyle: "long" });
  return clock.formatToParts(new Date(Number(seconds) * 1000))
    .map(part => part.type === "second" && fraction ? `${part.value}.${fraction}` : part.value).join("");
}

function WorktreeFields(props: { folder: string; branch: string; base?: string }) {
  return <>
    <div><dt>{props.base ? tr("New worktree") : tr("Worktree location")}</dt><dd><bdi dir="ltr">{props.folder}</bdi></dd></div>
    <div><dt>{tr("Branch")}</dt><dd><bdi dir="ltr">{props.branch}</bdi></dd></div>
    <Show when={props.base}>{base =>
      <div><dt>{tr("Base commit")}</dt><dd class="resident-commit"><bdi dir="ltr">{base()}</bdi></dd></div>
    }</Show>
  </>;
}

function SentText(props: { sha256: string; preview?: boolean }) {
  const [copied, setCopied] = createSignal<boolean>();
  const copy = async () => {
    try {
      await copyText(props.sha256);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return <details onToggle={() => setCopied(undefined)}>
    <summary>{tr("Sent text checksum")}
      <Show when={props.preview}> <bdi dir="ltr">SHA-256 {props.sha256.slice(0, 12)}…</bdi></Show>
    </summary>
    <code dir="ltr">{props.sha256}</code>
    <button type="button" class="btn small" onClick={copy} aria-live="polite">
      {copied() ? tr("Copied") : tr("Copy SHA-256")}
    </button>
    <Show when={copied() === false}><p role="alert">{tr("The clipboard is unavailable")}</p></Show>
  </details>;
}

function ServiceCard(props: { item: Resident; tab: boolean; visible: () => boolean }) {
  // Each card is keyed by its snapshot. Neither a late click nor a render
  // during native confirmation can substitute another target or proposal.
  const item = props.item;
  const view = props.tab ? item.tab : item.page;
  const start = item.pending?.start;
  const interrupt = item.pending?.interrupt;
  const recipient = item.pending?.recipient === "secondary" ? item.secondary! : item;
  const lastRecipient = item.last?.recipient === "secondary" ? item.secondary! : item;
  const active = item.follow?.state === "active" ? item.follow : undefined;
  const launch = active?.creation ?? item.last;
  const approval: ResidentChange = { op: interrupt ? "interrupt" : start ? "start" : "approve" };
  const historical = !residentViewIsCurrent(item);
  const comparison = item.last?.comparison;
  const [documentError, setDocumentError] = createSignal(false);
  let mounted = true;
  const can = (action: ResidentChange) => residents.can(item, view, action);
  const change = async (action: ResidentChange) => {
    setDocumentError(false);
    const result = await residents.change(item, view, action, () => mounted && !pageHidden() && props.visible());
    if (mounted && result === "document") setDocumentError(true);
  };
  const saveCopy = async (button: HTMLButtonElement) => {
    const focused = document.activeElement === button;
    await change({ op: "export" });
    if (focused && mounted && document.activeElement === document.body && !pageHidden() && props.visible())
      button.focus({ preventScroll: true });
  };
  onCleanup(() => { mounted = false; });
  return <article class="resident-card" aria-label={item.id}>
    <header>
      <div>
        <h3><bdi>{item.id}</bdi></h3>
        <Show when={!item.secondary}>
          <Show when={item.watch}><span class="resident-status">{tr("Primary session")} </span></Show>
          <bdi>{item.target.name}</bdi>
        </Show>
      </div>
      <Show when={!item.secondary}>
        <span class="resident-status" classList={{ ready: !residents.issue() && item.enabled && item.status === "idle" }}>{status(item)}</span>
      </Show>
    </header>
    <Show when={item.secondary}>{second => <SessionRows item={item} rows={[item, second()]} recipients />}</Show>
    <Show when={item.watch}>{rows => <SessionRows item={item} rows={rows()} />}</Show>
    <Show when={item.status === "paused" && !residents.issue()}>
      <p class="resident-warning">{tr("Local services need the Zerus background service on Linux. Check Settings > Background service, then refresh.")}</p>
    </Show>
    <Show when={item.enabled && active && !item.pending}>
      <p class="resident-observation"><Icon name="eye" size={15} />{active?.message && !active.creation
        ? tr("The extension can see session status and propose one message for your approval.")
        : tr("Read-only access to session status")}</p>
    </Show>
    <section class="resident-view" aria-label={tr("Service content")}>
      <Show when={historical}><small>{tr("Last saved view")}</small></Show>
      <h4><bdi>{view.title}</bdi></h4>
      <Show when={view.rows.length}><dl><For each={view.rows}>{row =>
        <div><dt><bdi>{row.label}</bdi></dt><dd><bdi>{row.value}</bdi></dd></div>
      }</For></dl></Show>
      <Show when={!historical && !item.pending && item.last?.outcome !== "unknown"
        && comparison !== "waiting" && comparison !== "held" && view.actions.length > 0}>
        <div class="resident-actions"><For each={view.actions}>{action => {
          const request = { op: "act", id: action.id } as const;
          return <button type="button" class="btn" disabled={!can(request)}
            onClick={() => change(request)}><bdi>{action.label}</bdi></button>;
        }}</For></div>
      </Show>
    </section>
    <Show when={receipt(item)}>{message =>
      <p role="status" classList={{ "resident-warning": item.last?.outcome === "unknown" || comparison === "changed" }}>
        <Show when={item.last?.recipient}>
          {tr("Last recipient")} <bdi>{lastRecipient.target.name}</bdi><br />
        </Show>
        {message()}
        <Show when={item.last?.session}>{session => <> <bdi>{session()}</bdi></>}</Show>
        <Show when={item.last?.interrupt}>{marker => <> {tr("Turn started")} <bdi>{turnStart(marker())}</bdi></>}</Show>
      </p>
    }</Show>
    <Show when={item.last?.snapshotSha256}>{sha =>
      <Show when={comparison === "held" && item.status !== "fault"} fallback={<SentText sha256={sha()} preview={!!comparison} />}>
        <aside class="resident-review">
          <h4 aria-live="polite">{tr("Reply received, comparison pending")}</h4>
          <dl><div><dt>{tr("Last recipient")}</dt><dd><bdi>{lastRecipient.target.name}</bdi></dd></div></dl>
          <p>{tr("The extension gets the reply only if the file you choose matches the sent text. The file stays private.")}</p>
          <SentText sha256={sha()} preview />
          <Show when={!historical}>
            <Show when={documentError()}>
              <p role="alert" class="resident-warning">{tr("The file changed or could not be read. Choose a file again.")}</p>
            </Show>
            <div class="resident-actions resident-file-actions">
              <button type="button" class="btn primary" disabled={!can({ op: "compare" })}
                onClick={() => change({ op: "compare" })}>{tr("Compare file…")}</button>
            </div>
          </Show>
        </aside>
      </Show>
    }</Show>
    <Show when={residentCanRequestCopy(item)}>
      <div class="resident-actions">
        <button type="button" class="btn" disabled={!can({ op: "export" })}
          onClick={event => saveCopy(event.currentTarget)}>{tr("Save matching copy…")}</button>
        <Show when={residents.copyResult(item)}>{result =>
          <p role={result() === "saved" ? "status" : "alert"}
            classList={{ "resident-warning": result() !== "saved" }}>{copyMessage(result())}</p>
        }</Show>
      </div>
    </Show>
    <Show when={launch?.worktree}>{tree => <>
      <dl class="resident-worktree"><WorktreeFields {...tree()} /></dl>
      <p>{!item.enabled && launch?.outcome === "accepted"
        ? tr("Revoking access did not remove the worktree or branch.")
        : launch?.outcome === "unknown"
        ? tr("The folder and branch may still exist. Revoking access will not remove them.")
        : tr("Revoking access keeps the worktree and branch.")}</p>
    </>}</Show>
    <Show when={item.follow?.state === "waiting"}>
      <p>{tr("Waiting for the new Codex session to start a conversation.")} <bdi>{item.last?.session}</bdi></p>
    </Show>
    <Show when={item.follow?.state === "ready" && item.follow.target}>{next =>
      <aside class="resident-review">
        <h4>{tr("Switch status updates to the new session")}</h4>
        <dl>
          <div><dt>{tr("Source session")}</dt><dd><bdi>{item.target.name}</bdi></dd></div>
          <div><dt>{tr("New session")}</dt><dd><bdi>{next().name}</bdi></dd></div>
        </dl>
        <p>{item.follow?.message
          ? tr("The extension will see only the new session’s status. It can propose one message to that session. Sending requires your separate approval. It cannot start more sessions.")
          : tr("Only the new session’s status will be shared. The extension cannot send messages, control sessions or start more sessions.")}</p>
        <p class="resident-warning">{tr("Neither session will be stopped. This change cannot be undone.")}</p>
        <Show when={!historical && item.status !== "waiting"}>
          <div class="resident-actions">
            <button type="button" class="btn primary" disabled={!can({ op: "follow" })}
              onClick={() => change({ op: "follow" })}>{tr("Review and switch…")}</button>
          </div>
        </Show>
      </aside>
    }</Show>
    <Show when={item.pending}>{pending =>
      <aside class="resident-review">
        <Show when={interrupt}>{marker => <>
          <h4>{item.admitted ? tr("Awaiting receipt") : tr("Interrupt this turn?")}</h4>
          <dl>
            <div><dt>{tr("Session")}</dt><dd><bdi>{item.target.name}</bdi></dd></div>
            <div><dt>{tr("Turn started")}</dt><dd><bdi>{turnStart(marker())}</bdi></dd></div>
            <div><dt>{tr("Reason from the extension")}</dt><dd><bdi>{pending().text}</bdi></dd></div>
          </dl>
          <p>{tr("This reason will not be sent to Codex.")}</p>
          <Show when={!item.admitted}>
            <p class="resident-warning">{tr("Zerus will ask Codex to interrupt only this turn. The session stays open. Background work may continue.")}</p>
          </Show>
        </>}</Show>
        <Show when={!start && !interrupt}>
          <h4>{item.admitted ? tr("Awaiting receipt") : tr("Proposed message")}</h4>
          <Show when={active}>
            <dl><div><dt>{tr("New session")}</dt><dd><bdi>{item.target.name}</bdi></dd></div></dl>
          </Show>
          <Show when={item.watch || item.reply}>
            <dl><div><dt>{tr("Recipient")}</dt><dd><bdi>{recipient.target.name}</bdi></dd></div></dl>
          </Show>
          <bdi>{pending().text}</bdi>
          <Show when={pending().compare}>{code =>
            <p>{tr("Reply code %1 requires a matching file before the extension can receive it.", code())}</p>
          }</Show>
          <Show when={!pending().compare && item.reply && (!item.snapshot || item.admitted)}>
            <p>{tr("The recipient can return one numeric code to this extension. No conversation text is shared.")}</p>
          </Show>
          <Show when={active && !item.admitted}>
            <p>{tr("After you send or reject this message, the extension can only read session status.")}</p>
          </Show>
        </Show>
        <Show when={start}>{details => <>
          <h4>{item.admitted ? tr("Checking launch status…") : details().worktree
            ? tr("Start Codex in a new worktree") : tr("Start a new Codex session")}</h4>
          <p>{tr("Codex will start an empty local session with default settings. The purpose below will not be sent.")}</p>
          <dl>
            <div><dt>{tr("Purpose from the extension")}</dt><dd><bdi>{pending().text}</bdi></dd></div>
            <div><dt>{tr("Source session")}</dt><dd><bdi>{item.target.name}</bdi></dd></div>
            <div><dt>{tr("Account")}</dt><dd><bdi>{details().account}</bdi></dd></div>
            <div><dt>{details().worktree ? tr("Source folder") : tr("Working folder")}</dt><dd><bdi dir="ltr">{details().folder}</bdi></dd></div>
            <Show when={details().worktree}>{tree => <WorktreeFields {...tree()} />}</Show>
            <div><dt>{tr("Session tag")}</dt><dd><bdi>{details().tag}</bdi></dd></div>
          </dl>
          <Show when={details().worktree} fallback={
            <p class="resident-warning">{tr("Both sessions can change the same files. This does not grant the extension access to the new session.")}</p>
          }>
            <p>{tr("Only committed files will be checked out. Uncommitted changes stay in the source folder.")} {tr("Starting the session does not grant the extension access to it.")}</p>
            <p class="resident-warning">
              {tr("Git may run checkout hooks and filters configured for this repository.")}{" "}
              {tr("If the session fails to start, the folder and branch may remain. Revoking access will not remove them.")}
            </p>
          </Show>
        </>}</Show>
        <Show when={!historical && !item.admitted && item.last?.outcome !== "unknown"}>
          <Show when={!interrupt && (!start || item.status !== "idle")}>
            <p>{start ? tr("A new session can start when the current session is ready.")
              : item.watch?.some(row => row.status === "offline") ? tr("Sending is unavailable while an observed session is offline.")
              : item.secondary && (item.status !== "idle" || item.secondary.status !== "idle")
              ? tr("Sending is available when both sessions are ready.")
              : item.status === "idle" && pending().compare
              ? tr("Choose a UTF-8 text file up to 1,024 bytes. The text may stay in session history. The extension cannot read the file.")
              : item.status === "idle" && item.snapshot
              ? tr("You can include text from one UTF-8 file up to 1,024 bytes. The text may stay in session history. The extension gets only a numeric reply.")
              : item.status === "idle" ? tr("Confirm the message and recipient in Zerus before sending.")
              : tr("Sending is available when the session is ready.")}</p>
          </Show>
          <Show when={documentError()}>
            <p role="alert" class="resident-warning">{tr("The file changed or could not be used. Choose a nonempty UTF-8 text file up to 1,024 bytes.")}</p>
          </Show>
          <div class="resident-actions" classList={{ "resident-file-actions": item.snapshot }}>
            <Show when={!pending().compare}>
              <button type="button" class="btn primary" disabled={!can(approval)}
                onClick={() => change(approval)}>{interrupt ? tr("Review and interrupt…")
                  : start ? tr("Review and start…") : tr("Review and send…")}</button>
            </Show>
            <Show when={item.snapshot}>
              <button type="button" class="btn" classList={{ primary: !!pending().compare }} disabled={!can({ op: "snapshot" })}
                onClick={() => change({ op: "snapshot" })}>{tr("Send with text file…")}</button>
            </Show>
            <button type="button" class="btn" disabled={!can({ op: "reject" })}
              onClick={() => change({ op: "reject" })}>{tr("Reject")}</button>
          </div>
        </Show>
      </aside>
    }</Show>
    <Show when={!props.tab}>
      <footer>
        <details><summary>{tr("Service identity")}</summary><code>SHA-256 {item.sha256}</code></details>
        <Show when={item.enabled}>
          <button type="button" class="btn ghost" disabled={!can({ op: "revoke" })}
            onClick={() => change({ op: "revoke" })}>{tr("Revoke access…")}</button>
        </Show>
      </footer>
    </Show>
  </article>;
}

function Services(props: { tab: boolean }) {
  const list = createMemo(() => props.tab ? sessionResidents(selected()) : residents.entries());
  createEffect(on(() => !pageHidden() && residents.available(), active => {
    if (active) void residents.refresh();
  }));
  createEffect(() => {
    if (pageHidden() || !residents.available() || residents.issue() || !list().some(item => item.enabled)) return;
    const timer = setInterval(() => void residents.refresh(), 3000);
    onCleanup(() => clearInterval(timer));
  });
  return <section class="resident-services">
    <div class="resident-body">
      <header>
        <h2>{tr("Local services")}</h2>
        <button type="button" class="btn" disabled={residents.saving() || residents.reading()} onClick={() => void residents.refresh()}>
          <Icon name="refresh-cw" size={14} />{tr("Refresh")}
        </button>
      </header>
      <Show when={issue()}>{message => <p role="alert" class="resident-warning">{message()}</p>}</Show>
      <Show when={!list().length && !residents.issue()}>
        <p>{residents.reading() ? tr("Loading…") : props.tab ? tr("No services for this session.")
          : tr("No services installed on this computer. Refresh after installing one.")}</p>
      </Show>
      <For each={list()}>{item =>
        <ServiceCard item={item} tab={props.tab} visible={() => list().includes(item)} />
      }</For>
    </div>
  </section>;
}

export const ResidentScreen = () => <Services tab={false} />;
export const ResidentTab = () => <Services tab={true} />;
