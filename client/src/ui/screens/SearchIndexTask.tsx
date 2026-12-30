import { Show } from "solid-js";
import { historyCounts, retryIndex, resumeIndex, working, type IndexJob } from "../../store/searchIndex";
import { tr } from "../../i18n";

function size(value: number) {
  if (value >= 2 ** 30) return (value / 2 ** 30).toFixed(1) + " GiB";
  if (value >= 2 ** 20) return Math.ceil(value / 2 ** 20) + " MiB";
  return Math.ceil(value / 1024) + " KiB";
}

function duration(seconds: number) {
  return seconds < 60 ? tr("%1 s", seconds) : tr("%1 min", Math.ceil(seconds / 60));
}

export function phase(job: IndexJob) {
  if (!job.online) return tr("Offline");
  if (job.failed) return tr("Status unavailable");
  if (job.loading || !job.status) return tr("Checking…");
  const { progress: p, catalog: c, coverage } = job.status;
  switch (p.state) {
    case "cold": return tr("Not started");
    case "starting": return tr("Starting…");
    case "paused": return tr("Paused");
    case "complete": return coverage.evicted ? tr("At capacity")
      : coverage.unavailable_sources || c.unsupported_native ? tr("Partial results") : tr("Up to date");
    case "unavailable": return tr("Index unavailable");
  }
  if (c.fts_migration_pending || c.decoder_pending) return tr("Updating index format");
  if (c.replay_pending) return tr("Rechecking activity");
  if (c.discovery !== "complete") return tr("Finding histories");
  return tr("Indexing history");
}

export function progressLabel(job: IndexJob) {
  const c = job.status?.catalog;
  if (working(job) && c && c.discovery === "complete" && c.queued_paths && c.pending_paths) {
    return tr("%1 of %2 files", c.queued_paths - c.pending_paths, c.queued_paths);
  }
  return phase(job);
}

function failure(job: IndexJob) {
  switch (job.failure) {
    case "owner": return tr("Check the index folder owner and permissions. On Windows, check folder ownership in Settings → Background service → Windows integration.");
    case "creation": return tr("Windows could not create private search files for this account.");
    case "permissions": return tr("Check access permissions on the search index files.");
    case "unsupported": return tr("Update hgs on this computer to check indexing.");
    case "timeout": return tr("This computer did not answer in time.");
    default: return tr("Could not check the search index. Check the connection and try again.");
  }
}

export function SearchIndexTask(props: { job: IndexJob }) {
  const j = () => props.job;
  const running = () => working(j());
  return <section class="search-index-task">
    <div class="row"><strong class="ell">{tr("Search index")} / {j().machine}</strong>
      <span class="grow"/><span>{phase(j())}</span></div>
    <Show when={j().online} fallback={<span>{tr("Reconnect to search this computer.")}</span>}>
      <Show when={!j().failed} fallback={
        <div class="row"><span class="grow">{failure(j())}</span>
          <button class="btn small" onClick={() => retryIndex(j().computer)}>{tr("Retry")}</button></div>
      }>
        <Show when={j().status}>{(s) => <>
          <Show when={running() || s().progress.state === "paused"}>
            <Show when={s().catalog.pending_paths > 0}>
              <Show when={s().catalog.discovery === "complete"}>
                <progress aria-label={tr("Files checked")} max={s().catalog.queued_paths}
                  value={s().catalog.queued_paths - s().catalog.pending_paths} />
              </Show>
              <div class="row"><span>{tr("%1 files left", s().catalog.pending_paths)}</span>
                <span class="grow"/><Show when={s().progress.remaining_bytes}>{(bytes) => <span>{tr("%1 of history left to read", size(bytes()))}</span>}</Show>
              </div>
            </Show>
            <div class="row"><span>{tr("Elapsed %1", duration(s().progress.elapsed_seconds ?? 0))}</span>
              <span class="grow"/><Show when={running()}><span>{j().estimate ? tr("About %1 left", duration(j().estimate!)) : tr("Estimating…")}</span></Show></div>
            <span>{tr("Search reads new and changed histories in passes of up to %1.", duration(s().progress.pass_seconds))}</span>
          </Show>
          <Show when={historyCounts(s().coverage).partial}>{n =>
            <span>{tr("Partially indexed histories — %1", n())}</span>}</Show>
          <Show when={historyCounts(s().coverage).missing}>{n =>
            <span>{tr("Missing history files — %1", n())}</span>}</Show>
          <Show when={historyCounts(s().coverage).other}>{n =>
            <span>{tr("Histories with incomplete coverage — %1", n())}</span>}</Show>
          <Show when={s().catalog.unsupported_native}><span>{tr("Some providers have no searchable history.")}</span></Show>
          <Show when={s().coverage.evicted}>
            <span>{tr("Index size limit reached. Older results may be missing.")}</span>
          </Show>
          <details>
            <summary>{tr("Index details")}</summary>
            <Show when={historyCounts(s().coverage).partial}>
              <span>{tr("Search skipped oversized or invalid records. Other messages are searchable.")}</span>
            </Show>
            <Show when={historyCounts(s().coverage).missing}>
              <span>{tr("Original files were missing at the saved locations. Recorded activity may still appear.")}</span>
            </Show>
            <span>{tr("%1 messages indexed", s().coverage.messages.toLocaleString())}</span>
            <Show when={s().coverage.file_cap_bytes > 0}>
              <span class="muted">{tr("Index storage %1 of %2", size(s().coverage.used_bytes), size(s().coverage.file_cap_bytes))}</span>
            </Show>
          </details>
          <Show when={["paused", "unavailable", "cold"].includes(s().progress.state)}>
            <div class="row"><span class="grow">{tr("The next search also resumes indexing.")}</span>
              <button class="btn small" disabled={j().loading} onClick={() => resumeIndex(j().computer)}>{tr("Continue indexing")}</button></div>
          </Show>
        </>}</Show>
      </Show>
    </Show>
  </section>;
}
