import { Show, createSignal, createUniqueId } from "solid-js";
import type { Translate } from "./ProviderView";
import { validDocument } from "./view";
import "./provider-document.css";

type Draft =
  | { kind: "reading" }
  | { kind: "failed"; message: string }
  | { kind: "ready"; file: File; size: number; value: string; preview: string };

const previewLength = 512;

export function ProviderDocument(props: {
  tr: Translate; recipient: string; label: string; input: string; maxBytes: number;
  current: () => boolean; submit: (value: string) => void;
}) {
  const { tr, current, maxBytes } = props;
  const [draft, setDraft] = createSignal<Draft>();
  const reviewed = () => {
    const item = draft();
    return item?.kind === "ready" ? item : undefined;
  };
  const error = () => {
    const item = draft();
    return item?.kind === "failed" ? item.message : undefined;
  };
  const heading = createUniqueId(), hint = createUniqueId(), problem = createUniqueId(), preview = createUniqueId();
  let picker!: HTMLInputElement, choose!: HTMLButtonElement, confirm!: HTMLButtonElement;
  const selected = (file: File, size: number) =>
    picker.files?.length === 1 && picker.files[0] === file && file.size === size;
  const changed = () => tr("The file changed or could not be read. Choose a file again.");
  function reset() {
    picker.value = "";
    setDraft(undefined);
  }
  async function review() {
    const file = picker.files?.[0];
    if (!current() || !file) return reset();
    const size = file.size;
    if (!Number.isInteger(size) || size < 1 || size > maxBytes || !selected(file, size)) {
      setDraft({ kind: "failed", message: tr("Choose a nonempty file within the byte limit.") });
      return;
    }
    // Each selection owns its read, even when the same file is chosen again.
    const pending = { kind: "reading" } as const;
    setDraft(pending);
    let bytes: ArrayBuffer | undefined;
    try { bytes = await file.arrayBuffer(); }
    catch { /* The file may have changed since it was selected. */ }
    if (draft() !== pending) return;
    if (!current()) return reset();
    if (!bytes || bytes.byteLength !== size || !selected(file, size)) {
      setDraft({ kind: "failed", message: changed() });
      return;
    }
    let value: string | undefined;
    try {
      // Preserve a leading BOM so validation can reject it. Never trim or
      // normalize line endings, and submit the same string shown for review.
      value = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
    } catch { /* Invalid UTF-8. Never include a path or native error in the view. */ }
    if (!validDocument(value, maxBytes)) {
      setDraft({ kind: "failed", message: tr("Use UTF-8 text without a byte order mark or hidden controls.") });
      return;
    }
    setDraft({ kind: "ready", file, size, value, preview: [...value].slice(0, previewLength).join("") });
  }
  return <form class="provider-document" aria-labelledby={heading} data-provider-dirty={draft() ? "" : undefined}
    onSubmit={event => {
      event.preventDefault();
      const item = reviewed();
      if (!current() || !item || (event.submitter && event.submitter !== confirm)) return;
      if (!selected(item.file, item.size)) {
        setDraft({ kind: "failed", message: changed() });
        return;
      }
      reset();
      props.submit(item.value);
    }}>
    <div id={heading}>
      <strong><bdi>{props.label}</bdi></strong>
      <bdi>{props.input}</bdi>
    </div>
    <div id={hint} class="provider-document-hint">
      <span role="status">{draft()?.kind === "reading" ? tr("Reading…") :
        tr("UTF-8 bytes") + " " + (reviewed()?.size ?? 0) + " / " + maxBytes}</span>
      <span>{tr("Only the text is sent, without the file name or path.")}</span>
    </div>
    <input type="file" hidden ref={picker} disabled={!current()} onChange={() => void review()} />
    <button type="button" class="btn" ref={choose} disabled={!current()}
      aria-describedby={[heading, hint, ...(error() ? [problem] : [])].join(" ")}
      onClick={() => {
        if (!current()) return;
        reset();
        // A pointer click may leave the button unfocused on WebKit. Keep
        // the offer stable while the system picker has no selection yet.
        choose.focus();
        picker.click();
      }}>{tr("Choose file…")}</button>
    <Show when={draft()}>
      <button type="button" class="btn" onClick={() => { reset(); choose.focus(); }}>{tr("Cancel")}</button>
    </Show>
    <Show when={error()}>{message => <small role="alert" id={problem}>{message()}</small>}</Show>
    <Show when={reviewed()} keyed>{item => <>
      <div class="provider-document-preview">
        <span id={preview}>{item.preview === item.value ? tr("Preview before sending") :
          tr("Preview of the first %1 characters", previewLength)}</span>
        <pre role="region" aria-labelledby={preview} tabIndex={0} dir="auto">{item.preview}</pre>
      </div>
      <button type="submit" class="btn primary" ref={confirm} disabled={!current()}
        aria-describedby={heading + " " + hint}>
        {tr("Send full text to %1", props.recipient)}
      </button>
    </>}</Show>
  </form>;
}
