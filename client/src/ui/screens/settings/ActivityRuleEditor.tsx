import { batch, createMemo, createSignal, For, Index, Show } from "solid-js";
import { activityKinds, validActivityRules, type ActivityRules } from "../../../extensions/activityRules";
import type { PackageManifest } from "../../../extensions/packages";
import { tr } from "../../../i18n";
import { TextInput } from "../../lib/TextField";
import { Icon } from "../../lib/icons";
import "../../styles/activity-rule-editor.css";

type Props = { manifest: PackageManifest; apply(text: string): void; cancel(): void };

// The dialog supplies only a native-reviewed manifest. This is a draft,
// never a parser for raw imports or a path around native review.
export function ActivityRuleEditor(props: Props) {
  const contribution = props.manifest.contributes.find(c =>
    c.slot === "session.inspector/1" && c.query === "activity.groups/1");
  if (!contribution || !validActivityRules(contribution.rules)) return null;
  const [draft, setDraft] = createSignal<ActivityRules>(contribution.rules);
  const [index, select] = createSignal(0);
  const [removing, confirmRemove] = createSignal(false);
  const groups = () => draft().groups;
  const current = () => groups()[index()];
  const valid = createMemo(() => validActivityRules(draft()));
  function choose(i: number) {
    confirmRemove(false);
    select(i);
  }
  function change(groups: ActivityRules["groups"], next = index()) {
    batch(() => {
      setDraft({ ...draft(), groups });
      choose(next);
    });
  }
  function add() {
    if (groups().length >= 4) return;
    let n = groups().length + 1;
    while (groups().some(g => g.id === "group-" + n)) n++;
    change([...groups(), { id: "group-" + n, kinds: [] }], groups().length);
  }
  function remove() {
    if (!removing() || groups().length < 2) return;
    change(groups().filter((_, i) => i !== index()), Math.max(0, index() - 1));
  }
  function rename(id: string) {
    change(groups().map((g, i) => i === index() ? { ...g, id } : g));
  }
  function toggle(kind: string) {
    const add = !current().kinds.includes(kind);
    if (add && current().kinds.length >= 8) return;
    change(groups().map((g, i) => ({
      ...g, kinds: add && i === index() ? [...g.kinds, kind] : g.kinds.filter(k => k !== kind),
    })));
  }
  function apply() {
    if (!valid()) return;
    const contributes = props.manifest.contributes.map(c => c === contribution ? { ...c, rules: draft() } : c);
    props.apply(JSON.stringify({ ...props.manifest, contributes }, null, 2));
  }
  return <div class="rule-editor">
    <div class="rule-head">
      <bdi class="ell" title={props.manifest.id}>{props.manifest.id}</bdi>
      <div role="group" aria-label={tr("Display")}>
        <For each={["bars", "counts"] as const}>{mode =>
          <button type="button" class="btn small" aria-pressed={draft().display === mode}
            onClick={() => setDraft({ ...draft(), display: mode })}>{mode === "bars" ? tr("Bars") : tr("Counts")}</button>
        }</For>
      </div>
    </div>
    <div class="rule-choices" role="group" aria-label={tr("Activity groups")}>
      <Index each={groups()}>{(group, i) =>
        <button type="button" class="btn small" aria-pressed={index() === i} onClick={() => choose(i)}>
          <bdi class="ell">{group().id || tr("Group %1", i + 1)}</bdi>
          <span class="tabular">{group().kinds.length}</span>
        </button>
      }</Index>
      <button type="button" class="btn small" disabled={groups().length >= 4} onClick={add}>
        <Icon name="plus" size={13} />{tr("Add group")}
      </button>
    </div>
    <div class="rule-name">
      <label>{tr("Group ID")}
        <TextInput class="field mono" historyKey={index()} maxlength={40} spellcheck={false}
          aria-label={tr("Group ID")} value={current().id} onInput={e => rename(e.currentTarget.value)} />
      </label>
      <Show when={removing()} fallback={
        <button type="button" class="btn small" disabled={groups().length <= 1}
          onClick={() => confirmRemove(true)}>{tr("Remove group…")}</button>
      }>
        <span>{tr("Remove this group?")}</span>
        <button type="button" class="btn small" onClick={() => confirmRemove(false)}>{tr("Keep")}</button>
        <button type="button" class="btn small danger" onClick={remove}>{tr("Remove")}</button>
      </Show>
    </div>
    <p>{tr("Select up to eight event kinds. Selecting a kind from another group moves it here.")}</p>
    <div class="rule-kinds">
      <For each={activityKinds}>{kind => {
        const owner = () => groups().find(g => g.kinds.includes(kind));
        const active = () => current().kinds.includes(kind);
        return <button type="button" aria-pressed={active()} aria-label={kind}
          disabled={!active() && current().kinds.length >= 8} onClick={() => toggle(kind)}>
          <code>{kind}</code>
          <Show when={active()} fallback={<span class="ell" title={owner()?.id}>{owner()?.id}</span>}>
            <Icon name="check" size={14} />
          </Show>
        </button>;
      }}</For>
    </div>
    <Show when={!valid()}>
      <p class="notice danger" role="alert">{tr("Each group needs an event and a unique ID. Use lowercase letters, digits and internal hyphens. Start with a letter.")}</p>
    </Show>
    <div class="rule-foot">
      <button type="button" class="btn" onClick={props.cancel}>{tr("Cancel")}</button>
      <button type="button" class="btn primary" disabled={!valid()} onClick={apply}>{tr("Use JSON")}</button>
    </div>
  </div>;
}
