import { For, Match, Show, Switch, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { copyVerbatim } from "../../../bridge";
import {
  KitPackageError, MAX_KIT_BYTES, canExportKit, exportKitFile, needsSignedCatalog, readExtensionKit, type ExtensionKit,
} from "../../../extensions/extensionKits";
import {
  currentReferencesAvailable, exportProfileFile, profileLibraries, removeProfile, reviewProfile, saveProfile, type ProfileReview,
} from "../../../extensions/profileManager";
import {
  MAX_PACKAGE_PROFILE_BYTES, MAX_PROFILE_NAME_LENGTH, MAX_PROFILES, captureProfile, parseProfile, validProfileName,
  type ExtensionProfile,
} from "../../../extensions/profiles";
import { tr } from "../../../i18n";
import { catalogPackageTitle } from "../../../extensions/extensionCatalog";
import { packages } from "../../../extensions/packages";
import { comparePackage, packageReference, type ProfilePackage } from "../../../extensions/profilePackages";
import { ProfilePackageAction } from "./ExtensionPackages";
import { mismatchLabel } from "./PackageCompatibility";
import { ProfilePackages } from "./ProfilePackages";
import { Icon } from "../../lib/icons";
import { TextArea, TextInput } from "../../lib/TextField";
import "../../styles/extension-profiles.css";

// DOM limits count UTF-16 units. Allow a full name of surrogate pairs and
// one extra unit so excess input stays invalid instead of being silently saved.
const nameLimit = 2 * MAX_PROFILE_NAME_LENGTH + 1;
const fits = (value: string) => value.length <= MAX_KIT_BYTES && new TextEncoder().encode(value).length <= MAX_KIT_BYTES;
const invalid = () => tr("Check the profile format. Limits are 8 KiB for settings, 16 KiB with requirements and 1 MiB for a kit.");
const unavailable = () => tr("Could not read the saved profiles on this device.");

type Step = "list" | "import" | { remove: ExtensionProfile } | { export: ExtensionKit["profile"] }
  | { review: ProfileReview; imported: boolean; kit?: ExtensionKit };

export function ExtensionProfiles(props: { close(): void; initial?: ExtensionKit | "import" }) {
  const libraries = createMemo(profileLibraries);
  const saved = () => libraries()?.entries;
  const [selected, setSelected] = createSignal<ProfilePackage[]>([]);
  const available = createMemo(() => packages.snapshot()?.packages.filter(item => item.enabled) ?? []);
  const selectionChanged = () => !currentReferencesAvailable(selected());
  const [step, setStep] = createSignal<Step>(props.initial === "import" ? "import" : "list");
  const [name, setName] = createSignal("");
  const [importName, setImportName] = createSignal("");
  const [json, setJson] = createSignal("");
  const [fileName, setFileName] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [status, setStatus] = createSignal("");
  const locked = () => busy() || !saved() || (!!libraries()?.damaged && !saved()?.length);
  const review = () => {
    const s = step();
    return typeof s === "object" && "review" in s && s;
  };
  const removing = () => {
    const s = step();
    return typeof s === "object" && "remove" in s && s.remove;
  };
  const exporting = () => {
    const s = step();
    return typeof s === "object" && "export" in s && s.export;
  };
  const stale = createMemo(() => {
    const r = review();
    if (r && r.review.stale()) return true;
    const profile = r && !r.imported ? r.review.profile : removing() || exporting();
    if (!profile) return false;
    const current = saved()?.find(p => p.schema === profile.schema && p.name === profile.name);
    return !current || JSON.stringify(current) !== JSON.stringify(profile);
  });
  function title() {
    if (step() === "list") return tr("Extension profiles");
    if (step() === "import") return tr("Import profile or kit");
    if (exporting()) return tr("Export extension kit");
    if (removing()) return tr("Remove profile");
    const r = review();
    return r && r.kit ? tr("Review extension kit") : tr("Review profile");
  }
  const alert = () => !saved() || libraries()?.damaged ? unavailable() :
    stale() && !busy() ? tr("Settings changed. Review the profile again.") : error();
  let dialog!: HTMLDialogElement, heading!: HTMLHeadingElement, file!: HTMLInputElement;
  let origin: HTMLElement | undefined, alive = true;
  onMount(() => {
    if (document.activeElement instanceof HTMLElement) origin = document.activeElement;
    dialog.showModal();
    heading.focus();
    if (props.initial === "import") show("import");
    else if (props.initial) inspect(props.initial.profile, true, props.initial);
  });
  onCleanup(() => {
    alive = false;
    dialog.close();
    if (origin?.isConnected) origin.focus();
  });

  function clear() { setError(""); setStatus(""); }
  function show(next: Step) {
    clear();
    setStep(next);
    if (next === "import" && !fileName()) dialog.querySelector("textarea")?.focus();
    else heading.focus();
  }
  function back() {
    if (busy()) return;
    if (step() === "list" || (step() === "import" && props.initial === "import")) return props.close();
    const r = review();
    if (r && r.kit && r.kit === props.initial) return props.close();
    if (r && r.imported) return show("import");
    setFileName("");
    setJson("");
    show("list");
  }
  function nameError(value: string) {
    const list = saved();
    if (!list) return "";
    if (list.length >= MAX_PROFILES) return tr("You can save up to 12 profiles on this device.");
    if (!value) return "";
    if (!validProfileName(value)) return tr("Use a valid profile name of up to 64 characters.");
    return list.some(p => p.name === value.trim()) ? tr("A profile with this name already exists.") : "";
  }
  const canSave = (value: string) => !locked() && !libraries()?.damaged && !!value.trim() && !nameError(value)
    && (step() !== "list" || !selectionChanged());

  async function run(action: () => Promise<void>, failure = tr("Could not save this change.")) {
    if (!alive || locked()) return;
    clear();
    setBusy(true);
    try { await action(); }
    catch { if (alive) setError(failure); }
    finally { if (alive) setBusy(false); }
  }
  function write(action: () => Promise<boolean>, success: string) {
    if (stale()) return;
    void run(async () => {
      if (!await action()) {
        if (alive) setError(tr("Could not save this change."));
        return;
      }
      if (!alive) return;
      if (step() === "list") { setName(""); setSelected([]); }
      setFileName("");
      setJson("");
      show("list");
      setStatus(success);
    });
  }
  function save(imported?: ExtensionProfile) {
    const value = imported ? importName() : name();
    if (!canSave(value)) return;
    const profile = imported ? { ...imported, name: value.trim() } : captureProfile(value.trim(), selected());
    if (!profile) return setError(tr("Could not save this change."));
    write(() => saveProfile(profile, !imported), tr("Profile saved."));
  }
  function inspect(profile: ExtensionProfile, imported = false, kit?: ExtensionKit) {
    clear();
    const snapshot = reviewProfile(profile);
    if (!snapshot) return setError(unavailable());
    if (imported) setImportName(profile.name);
    show({ review: snapshot, imported, kit });
  }
  function reviewImport() {
    if (locked()) return;
    const input = json();
    const profile = parseProfile(input);
    if (profile) return inspect(profile, true);
    // Keep malformed standalone profiles on the ordinary validation path.
    // Only the strict kit reader can authorize a bundled file for review.
    if (input.length <= MAX_PACKAGE_PROFILE_BYTES) {
      try {
        const data = JSON.parse(input);
        if (!data || !Object.hasOwn(data, "kind")) return setError(invalid());
      } catch { return setError(invalid()); }
    }
    void run(async () => {
      try {
        const kit = await readExtensionKit(input);
        if (alive && input === json()) inspect(kit.profile, true, kit);
      } catch (error) {
        if (!alive) return;
        if (!(error instanceof KitPackageError)) {
          setError(tr("Invalid kit. Include one profile and all its package files in the listed order."));
          return;
        }
        setError(error.mismatch ? tr("Cannot import %1. %2", error.id, mismatchLabel(error.mismatch))
          : tr("Could not verify %1 against the profile. Check the version, permissions and fingerprint.", error.id));
      }
    });
  }
  function exportKit(profile: ExtensionKit["profile"]) {
    if (stale() || !canExportKit(profile)) return;
    void run(async () => {
      if (await exportKitFile(profile) && alive) {
        show("list");
        setStatus(tr("Kit exported."));
      }
    }, tr("Could not export the kit. Review the saved profile and installed packages again."));
  }
  function choose(picked?: File) {
    if (!picked) return;
    file.value = "";
    setFileName("");
    setJson("");
    void run(async () => {
      if (picked.size > MAX_KIT_BYTES) { setError(invalid()); return; }
      const text = new TextDecoder("utf-8", { fatal: true }).decode(await picked.arrayBuffer());
      if (!alive) return;
      setJson(text);
      setFileName(picked.name);
      heading.focus();
    }, invalid());
  }
  function copy(profile: ExtensionProfile) {
    void run(async () => {
      await copyVerbatim(JSON.stringify(profile, null, 2));
      if (alive) setStatus(tr("Copied"));
    }, tr("Could not copy the profile."));
  }

  return <dialog class="dlg extension-profiles" aria-labelledby="extension-profiles-title" ref={dialog}
    onCancel={event => { event.preventDefault(); back(); }}>
    <div class="dlg-head">
      <Icon name="layers" size={18} />
      <h2 id="extension-profiles-title" ref={heading} tabindex={-1}>{title()}</h2>
    </div>
    <Show when={alert()}>{message => <p role="alert" class="ep-alert">{message()}</p>}</Show>
    <Switch>
      <Match when={step() === "list"}>
        <div class="dlg-body">
          <p>{tr("Save built-in extensions, agent visibility, options and layout. Accounts, sessions and local packages stay unchanged.")}</p>
          <div class="ep-capture">
            <form class="ep-save" onSubmit={event => { event.preventDefault(); save(); }}>
              <TextInput class="field" placeholder={tr("Profile name")} aria-label={tr("Profile name")}
                autocomplete="off" maxlength={nameLimit} disabled={locked()} value={name()} onInput={e => { clear(); setName(e.currentTarget.value); }} />
              <button type="submit" class="btn primary" disabled={!canSave(name())}>
                <Icon name="plus" />{tr("Save current")}
              </button>
            </form>
            <Show when={nameError(name())}>{problem => <p class="ep-hint" role="status">{problem()}</p>}</Show>
            <Show when={selected().length || available().length || packages.supported()}>
              <details class="ep-include">
                <summary>{tr("Include package requirements")} <span class="chip tabular">{selected().length} / {available().length}</span></summary>
                <p>{available().length ? tr("Share the ID, version, permissions and fingerprint of each selected package. The package files stay on this device.")
                  : packages.snapshot() ? tr("Enable a local package first to include its requirements.") : tr("Package list unavailable")}</p>
                <For each={available()}>{item =>
                  <label>
                    <input type="checkbox" disabled={locked() || packages.saving() || selectionChanged()}
                      checked={selected().some(entry => entry.digest === item.digest && entry.id === item.manifest.id)}
                      onChange={event => {
                        clear();
                        setSelected(event.currentTarget.checked ? [...selected(), packageReference(item)] :
                          selected().filter(entry => entry.id !== item.manifest.id));
                      }} />
                    <bdi><Show when={catalogPackageTitle(item)} fallback={item.manifest.id}>{title => <>
                      {title()} <span class="mono">{item.manifest.id}</span>
                    </>}</Show></bdi>
                    <span class="chip">{item.manifest.version}</span>
                  </label>
                }</For>
              </details>
            </Show>
            <Show when={selectionChanged() && !packages.saving()}>
              <p role="alert">{tr("A selected package changed. Clear the selection and choose again.")}</p>
              <button class="btn small" disabled={locked()} onClick={() => setSelected([])}>{tr("Clear selection")}</button>
            </Show>
          </div>
          <Show when={saved()}>{profiles => <>
            <h3>{tr("Saved profiles")}<span class="chip tabular">{profiles().length} / {MAX_PROFILES}</span></h3>
            <Show when={profiles().length} fallback={<p class="ep-empty">{tr("No saved profiles yet.")}</p>}>
              <ul aria-label={tr("Saved profiles")} class="ep-saved">
                <For each={profiles()}>{profile =>
                  <li>
                    <span><bdi>{profile.name}</bdi>{" "}
                      <Show when={profile.schema === 2 && profile.packages.length}>{count =>
                        <span class="chip">{tr("Packages (%1)", count())}</span>
                      }</Show>
                    </span>
                    <div class="ep-actions" role="group" aria-label={profile.name}>
                      <button class="btn small" disabled={locked()} onClick={() => inspect(profile)}>{tr("Review…")}</button>
                      <Show when={profile.schema === 2 && profile} keyed>{p =>
                        <button class="btn small" disabled={locked()} onClick={() => show({ export: p })}>
                          <Icon name="box" size={14} />{tr("Export kit…")}
                        </button>
                      }</Show>
                      <button class="icon-btn" disabled={locked()} title={tr("Copy JSON")} aria-label={tr("Copy JSON")}
                        onClick={() => copy(profile)}><Icon name="copy" size={15} /></button>
                      <button class="icon-btn" disabled={locked()} title={tr("Export JSON…")} aria-label={tr("Export JSON…")}
                        onClick={() => void run(async () => { await exportProfileFile(profile); }, tr("Could not export the profile."))}>
                        <Icon name="download" size={15} />
                      </button>
                      <button class="icon-btn ep-remove" disabled={locked()} title={tr("Remove…")} aria-label={tr("Remove…")}
                        onClick={() => show({ remove: profile })}><Icon name="trash" size={15} /></button>
                    </div>
                  </li>
                }</For>
              </ul>
            </Show>
          </>}</Show>
        </div>
        <div class="dlg-foot">
          <button class="btn" disabled={locked()} onClick={() => show("import")}>{tr("Import JSON…")}</button>
          <span class="spacer" />
          <Show when={status()}>{message => <span class="ep-status" role="status"><Icon name="check" />{message()}</span>}</Show>
          <button class="btn" disabled={busy()} onClick={back}>{tr("Close")}</button>
        </div>
      </Match>
      <Match when={step() === "import"}>
        <div class="dlg-body">
          <div class="ep-pick">
            <Icon name="file-text" size={20} />
            <p><Show when={fileName()} fallback={tr("Paste JSON or choose a UTF-8 file. A kit includes the profile and package files in one document up to 1 MiB.")}>
              <bdi>{fileName()}</bdi>
            </Show></p>
            <button class="btn" disabled={locked()} onClick={() => file.click()}>{tr("Choose file…")}</button>
            <input ref={file} type="file" accept=".json,application/json" hidden disabled={locked()}
              onChange={event => choose(event.currentTarget.files?.[0])} />
          </div>
          <details class="ep-json" open={!fileName()}>
            <summary>{tr("Paste or edit JSON")}</summary>
            <TextArea class="field mono" aria-label={tr("Profile JSON")} spellcheck={false} disabled={locked()}
              value={json()} onInput={event => {
                clear();
                setFileName("");
                const field = event.currentTarget;
                if (!fits(field.value)) { field.value = ""; setError(invalid()); }
                setJson(field.value);
              }} />
          </details>
        </div>
        <div class="dlg-foot">
          <button class="btn" disabled={busy()} onClick={back}>{tr("Back")}</button>
          <span class="spacer" />
          <button class="btn primary" disabled={locked() || !json().trim()} onClick={reviewImport}>
            {busy() ? tr("Checking…") : tr("Review changes")}
          </button>
        </div>
      </Match>
      <Match when={review()} keyed>{r => <>
        <div class="dlg-body">
          <Show when={r.imported} fallback={<h3 class="ep-title"><bdi>{r.review.profile.name}</bdi></h3>}>
            <Show when={!r.kit}>
              <p>{tr("Save a copy on this device or apply the changes without saving.")}</p>
            </Show>
            <label class="ep-name">{tr("Profile name")}
              <TextInput class="field" disabled={locked()} autocomplete="off" maxlength={nameLimit} value={importName()}
                onInput={e => { clear(); setImportName(e.currentTarget.value); }} />
            </label>
            <Show when={nameError(importName())}>{problem => <p class="ep-hint" role="status">{problem()}</p>}</Show>
          </Show>
          <Show when={r.review.changes.length} fallback={<p class="ep-empty">{tr("This profile matches your current settings.")}</p>}>
            <details class="ep-changes" open>
              <summary><Icon name="chevron-right" />{tr("Settings changes (%1)", r.review.changes.length)}</summary>
              <dl class="ep-diff">
                <For each={r.review.changes}>{item =>
                  <div>
                    <dt>{item.label}</dt>
                    <dd>
                      <span><span class="sr-only">{tr("Current")} </span>{item.before}</span>
                      <Icon name="arrow-right" />
                      <strong><span class="sr-only">{tr("Profile")} </span>{item.after}</strong>
                    </dd>
                  </div>
                }</For>
              </dl>
            </details>
          </Show>
          <Show when={r.review.profile.schema === 2 && r.review.profile.packages}>{requirements =>
            <ProfilePackages requirements={requirements()} mode={r.kit ? "kit" : undefined} bundled={r.kit?.items}
              action={reference => <ProfilePackageAction reference={reference} bundled={r.kit?.items.get(reference.id)} />} />
          }</Show>
        </div>
        <div class="dlg-foot">
          <button class="btn" disabled={busy()} onClick={back}>{tr("Back")}</button>
          <span class="spacer" />
          <Show when={r.imported}>
            <button class="btn" disabled={stale() || !canSave(importName())} onClick={() => save(r.review.profile)}>{tr("Save profile")}</button>
          </Show>
          <button class="btn primary" disabled={locked() || stale() || !r.review.changes.length}
            onClick={() => write(() => r.review.apply(), r.review.profile.schema === 2 ? tr("Settings applied.") : tr("Profile applied."))}>
            {r.review.profile.schema === 2 ? tr("Apply settings only") : tr("Apply")}
          </button>
        </div>
      </>}</Match>
      <Match when={exporting()} keyed>{profile => <>
        <div class="dlg-body">
          <h3><bdi>{profile.name}</bdi></h3>
          <ProfilePackages requirements={profile.packages} mode="export" />
          <Show when={!canExportKit(profile) && !packages.saving()}>
            <p class="ep-hint" role="status">{needsSignedCatalog(profile)
              ? tr("A kit cannot preserve publisher signatures. Export the profile and share the original signed catalog separately.")
              : profile.packages.some(pin => comparePackage(pin, packages.snapshot()).status === "incompatible")
                ? tr("Export this kit from a client that supports the required APIs.")
                : tr("Install the exact versions shown above to export this kit. Packages can stay disabled.")}</p>
          </Show>
        </div>
        <div class="dlg-foot">
          <button class="btn" disabled={busy()} onClick={back}>{tr("Back")}</button>
          <span class="spacer" />
          <button class="btn primary" disabled={locked() || stale() || !canExportKit(profile)}
            onClick={() => exportKit(profile)}><Icon name="download" size={15} />{tr("Save kit file…")}</button>
        </div>
      </>}</Match>
      <Match when={removing()} keyed>{profile => <>
        <div class="dlg-body">
          <p>{tr("Remove “%1” from saved profiles? Your current settings will stay the same.", profile.name)}</p>
        </div>
        <div class="dlg-foot">
          <button class="btn" disabled={busy()} onClick={back}>{tr("Cancel")}</button>
          <button class="btn danger" disabled={locked() || stale()} onClick={() =>
            write(() => removeProfile(profile), tr("Profile removed."))}>{tr("Remove")}</button>
        </div>
      </>}</Match>
    </Switch>
  </dialog>;
}
