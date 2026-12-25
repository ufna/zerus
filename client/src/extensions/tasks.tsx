import { For } from "solid-js";
import { tr } from "../i18n";
import { SHORT_REFERENCE } from "../store/taskLinks";
import { Icon } from "../ui/lib/icons";
import { extensionEnabled, type ExtensionFor } from "./registry";

const links = "activity.task-links" satisfies ExtensionFor<"activity.tasks">;
const images = "tasks.image-previews" satisfies ExtensionFor<"tasks.attachment">;

/** Activity supplies only matched assignments and the first line of an eligible
 * message. The host checks the project and owns reference resolution. */
export const activityTaskLinks = {
  enabled: () => extensionEnabled(links),
  dispatchedTask(firstLine: string) {
    const ref = /^\[Zerus task ([^\r\n\]]+)\]$/.exec(firstLine)?.[1];
    return ref && SHORT_REFERENCE.test(ref) ? ref : undefined;
  },
  strip(props: { links: readonly { id: string; title: string; open(): void }[] }) {
    return <nav class="act-tasks" aria-label={tr("Tasks in progress")}>
      <Icon name="list-todo" size={14} /><span>{tr("In progress")}</span>
      <For each={props.links}>{link =>
        <button type="button" class="tchip accent" title={link.title} onClick={link.open}>
          <span class="mono">{link.id}</span><span class="ell">{link.title}</span><Icon name="arrow-up-right" size={12} />
        </button>}
      </For>
    </nav>;
  },
  message(props: { reference: string; open(): void }) {
    return <button type="button" class="tchip accent" title={props.reference} onClick={props.open}>
      <Icon name="list-todo" size={12} />{props.reference.split("/").pop()}
    </button>;
  },
} as const;

/** The attachment card keeps its Open action and supplies a granted URL only
 * for a thumbnail accepted by the native cache. */
export const taskImagePreviews = {
  enabled: () => extensionEnabled(images),
  thumbnail: (props: { src: string }) => <img class="tasks-file-preview" src={props.src} alt="" />,
} as const;
