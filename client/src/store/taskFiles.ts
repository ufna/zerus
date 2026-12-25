import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";
import { readTaskAttachment } from "../bridge";
import type { Fetched, TaskFileSource } from "../types";

type Read = (project: string, task: string, source: TaskFileSource) => Promise<Fetched>;
type TaskFiles = ReturnType<typeof createTaskFiles>;
type Preview = { start: () => Promise<Fetched>; viewers: Set<(copy: Fetched) => void> };
const identity = (project: string, task: string, { entry, file, meta }: TaskFileSource) =>
  JSON.stringify([project, task, entry, file, meta.name, meta.mime, meta.reference, meta.size, meta.sha256]);

/**
 * Task files read on their own. A page names each file by its metadata; a
 * card reads it when it is opened, and an image card reads it for its
 * preview. Previews take turns, one read at a time, and a card that is no
 * longer shown when its turn comes reads nothing. Two cards of one file share
 * one read.
 */
export function createTaskFiles(read: Read = readTaskAttachment) {
  const reading = new Map<string, Promise<Fetched>>();
  const previews = new Map<string, Preview>();
  let running = false;
  const file = (project: string, task: string, source: TaskFileSource) => {
    const key = identity(project, task, source);
    let pending = reading.get(key);
    if (!pending) {
      pending = read(project, task, source).finally(() => reading.delete(key));
      reading.set(key, pending);
    }
    return pending;
  };
  // Keep only mounted viewers in the queue, even during a slow native read.
  // A read already admitted retains its slot until it physically settles.
  function pump() {
    const next = previews.entries().next().value;
    if (!next) { running = false; return; }
    const [key, preview] = next;
    void preview.start().then(copy => {
      for (const publish of preview.viewers) publish(copy);
    }, () => {
      // An unavailable preview leaves the normal Open action and its errors.
    }).finally(() => {
      if (previews.get(key) === preview) previews.delete(key);
      pump();
    });
  }
  return {
    read: file,
    preview(project: string, task: string, source: TaskFileSource, publish: (copy: Fetched) => void) {
      const key = identity(project, task, source);
      const preview: Preview = previews.get(key) ?? { start: () => file(project, task, source), viewers: new Set() };
      previews.set(key, preview);
      preview.viewers.add(publish);
      if (!running) { running = true; queueMicrotask(pump); }
      return () => {
        preview.viewers.delete(publish);
        if (!preview.viewers.size && previews.get(key) === preview) previews.delete(key);
      };
    },
  };
}
export const taskFiles = createTaskFiles();

/** What a file card uses: the reads, the system opener and the notices. */
export interface TaskFileCardPort {
  files: TaskFiles;
  previews: Accessor<boolean>;
  open(path: string): Promise<string | null>;
  notify(tone: "info" | "error", text: string): void;
}

/**
 * The reads of one file card, owned by the component that shows it. A copy
 * already in the cache shows at once, an image is read for its preview and
 * any other file when it is opened. A read that finishes after the card was
 * removed changes nothing: a preview is not applied, and an open neither keeps
 * the copy nor opens the file.
 */
export function taskFileCard(file: Fetched, project: string, task: string, port: TaskFileCardPort): {
  copy: Accessor<Fetched | undefined>; reading: Accessor<boolean>; open(): Promise<void>;
} {
  const source = file.source;
  const [opened, setOpened] = createSignal<Fetched | undefined>(file.path ? file : undefined);
  const [preview, setPreview] = createSignal<Fetched>();
  const copy = createMemo(() => opened() ?? preview());
  const [reading, setReading] = createSignal(false);
  let shown = true;
  onCleanup(() => { shown = false; });
  if (source && file.mime.startsWith("image/")) createEffect(() => {
    if (opened() || !port.previews()) return;
    const release = port.files.preview(project, task, source, setPreview);
    onCleanup(() => { release(); setPreview(undefined); });
  });
  const open = async () => {
    if (reading()) return;
    try {
      let read = copy();
      if (!read) {
        if (!source) return;
        setReading(true);
        read = await port.files.read(project, task, source);
        if (!shown) return;
      }
      // An explicit open keeps the copy independently of preview visibility.
      setOpened(read);
      const notice = await port.open(read.path); if (notice) port.notify("info", notice);
    } catch (error) { port.notify("error", String(error)); }
    finally { setReading(false); }
  };
  return { copy, reading, open };
}
