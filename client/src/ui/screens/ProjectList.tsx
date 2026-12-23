import { createEffect, createMemo, createSignal, on, Show, type Accessor } from "solid-js";
import { tr } from "../../i18n";
import type { Folder, Project } from "../../types";

export const folderMatches = (folder: Folder, term: string) =>
  [folder.name, folder.computer, folder.path].some(value => value.toLocaleLowerCase().includes(term));

const size = 200;

// Projects and Account priority browse the same ordered catalog. Only
// Projects owns reordering, folder selection and the "All swarm" option.
export function createProjectList(projects: Accessor<Project[]>, current: Accessor<string | undefined>,
  choose: (p: Project) => void, saved?: { query: string; page: number }) {
  const [query, setQuery] = createSignal(saved?.query ?? "");
  const filter = () => query().trim().toLocaleLowerCase();
  const listed = createMemo(() => {
    const term = filter();
    if (!term) return projects();
    return projects().filter(p => p.name.toLocaleLowerCase().includes(term) || p.id.toLocaleLowerCase().includes(term)
      || p.folders.some(folder => folderMatches(folder, term)));
  });
  const [page, setPage] = createSignal(saved?.page ?? 0);
  const position = createMemo(() => new Map(listed().map((p, index) => [p.id, index])));
  const lastPage = () => Math.max(0, Math.ceil(listed().length / size) - 1);
  const offset = () => Math.min(page(), lastPage()) * size;
  const pageIds = createMemo(() => listed().slice(offset(), offset() + size).map(p => p.id));
  const pageEnd = () => listed()[offset() + size]?.id;
  const tabStop = createMemo(() => pageIds().includes(current() ?? "")
    ? current() : listed().slice(offset(), offset() + size).find(p => p.accessible)?.id);
  const selectedPosition = createMemo(() => position().get(current() ?? "") ?? 0);
  createEffect(on(selectedPosition, index => setPage(Math.floor(index / size)), { defer: !!saved }));
  const resetPage = () => setPage(0);
  const search = (value: string) => { setQuery(value); resetPage(); };
  const turn = (by: -1 | 1) => {
    setPage(Math.min(lastPage(), Math.max(0, offset() / size + by)));
    const first = listed().slice(offset(), offset() + size).find(p => p.accessible);
    if (first) choose(first);
  };
  const onKey = (e: KeyboardEvent, open: (project?: Project) => void) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || !["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const id = (e.target as HTMLElement).dataset.id;
    const list = listed().filter(p => p.accessible);
    const i = list.findIndex(p => p.id === id);
    const next = e.key === "Home" ? 0 : e.key === "End" ? list.length - 1 : i + (e.key === "ArrowUp" ? -1 : 1);
    open(list[next]);
  };
  return { query, filter, search, resetPage, listed, position, pageIds, tabStop, pageEnd, offset, page: () => offset() / size, turn, onKey };
}

export function ProjectPager(props: { list: ReturnType<typeof createProjectList> }) {
  const list = props.list;
  return <Show when={list.offset() || list.pageEnd()}>
    <div class="row proj-pages">
      <button class="btn small" disabled={!list.offset()} onClick={() => list.turn(-1)}>{tr("Previous")}</button>
      <span class="grow muted tabular">{list.offset() + 1}–{list.offset() + list.pageIds().length} / {list.listed().length}</span>
      <button class="btn small" disabled={!list.pageEnd()} onClick={() => list.turn(1)}>{tr("Next")}</button>
    </div>
  </Show>;
}
