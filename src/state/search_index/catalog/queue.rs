//! Bounded keyset consumption of staged source paths. Queue rows never carry
//! full bindings; authoritative metadata is read again for every source step.
use super::*;

type QueueRow = (i64, PathBuf, String);
const SOURCE_WINDOW: &str =
    "SELECT source,id,path,kind,done FROM catalog_queue INDEXED BY catalog_source
     WHERE source>? ORDER BY source,id LIMIT ?";

#[derive(Default, Serialize)]
pub(crate) struct CatchupProgress {
    pub visited_paths: usize,
    pub pruned_paths: usize,
    pub ingestion: Progress,
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Headers,
    Interactive,
    Worker,
}

impl Pass {
    fn limit(self) -> usize {
        match self {
            Self::Interactive => 16,
            Self::Worker | Self::Headers => 32,
        }
    }
}

impl Store {
    pub(in crate::state::search_index) fn mark_retired_references(&self, key: &str) -> Result<()> {
        let current: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_source_fallback')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !current {
            return Ok(());
        }
        self.index
            .connection()
            .execute(
                "UPDATE catalog_queue SET fallback=1 WHERE id IN
            (SELECT id FROM catalog_queue WHERE source=? AND fallback=0 ORDER BY id LIMIT 16)",
                [key],
            )
            .map_err(|e| e.to_string())?;
        let overflow: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM catalog_queue WHERE source=? AND fallback=0 LIMIT 1)",
                [key],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if overflow {
            self.index
                .connection()
                .execute(
                    "INSERT OR REPLACE INTO meta VALUES('invalidation_overflow','1')",
                    [],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The old 64 MiB cache could lose messages while retaining the input
    /// offsets and even marking an archive done. Rewind those receipts once,
    /// not on every future eviction. The existing incomplete-v1 reader checks
    /// the saved file identity and samples *before* it resets an offset.
    fn capacity_replay_page(&self) -> rusqlite::Result<bool> {
        let db = self.index.connection();
        let tx = db.unchecked_transaction()?;
        let replay: String = tx.query_row(
            "SELECT value FROM meta WHERE key='capacity_replay'", [], |r| r.get(0),
        )?;
        let marker = if replay != "done" { "capacity_replay" } else {
            // Recover skipped image rows before resuming any old tail repair.
            let media: String = tx.query_row("SELECT value FROM meta WHERE key='text_replay_v1'",
                [], |r| r.get(0))?;
            if media != "done" { "text_replay_v1" } else { "tail_repair_v1" }
        };
        let after: String = tx.query_row("SELECT value FROM meta WHERE key=?", [marker], |r| r.get(0))?;
        if after == "done" { return Ok(false); }
        let keys = tx.prepare(
            "SELECT source FROM input_cursors WHERE source>? ORDER BY source LIMIT 32",
        )?.query_map([&after], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if marker == "capacity_replay" && after.is_empty() {
            // New evictions after this transaction must remain visible.
            tx.execute("UPDATE totals SET evicted=0,catalog_ready=0 WHERE id=1", [])?;
            tx.execute("UPDATE meta SET value='done' WHERE key IN ('tail_repair_v1','text_replay_v1')", [])?;
        }
        for key in &keys {
            if marker == "text_replay_v1" {
                // Only revisit affected sources. Keep the saved stamp until
                // the worker has checked identity, head and tail before rewind.
                let affected: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM input_cursors c JOIN sources s ON s.id=c.source
                    WHERE c.source=? AND s.active=1 AND (s.unavailable=1 OR json_extract(cursor,'$.incomplete')=1))",
                    [key], |r| r.get(0))?;
                if !affected { continue; }
                tx.execute("UPDATE input_cursors SET cursor=json_set(cursor,'$.chunk_version',0)
                    WHERE source=? AND json_extract(cursor,'$.incomplete')=1", [key])?;
            } else if marker == "tail_repair_v1" {
                // Resume at the original verified boundary, including the
                // skip flag. Never reactivate a retired or missing source.
                let affected: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM input_cursors c JOIN sources s ON s.id=c.source
                     WHERE c.source=? AND s.active=1 AND s.unavailable=1
                     AND json_extract(cursor,'$.incomplete')=1
                     AND json_extract(cursor,'$.offset') < json_extract(cursor,'$.stamp.len'))",
                    [key], |r| r.get(0),
                )?;
                if !affected {
                    continue;
                }
            } else {
                tx.execute("UPDATE input_cursors SET cursor=json_set(cursor,
                    '$.chunk_version',0,'$.incomplete',json('true'),'$.seq',0) WHERE source=?", [key])?;
                tx.execute("DELETE FROM activity_heads WHERE source=?", [key])?;
            }
            tx.execute("UPDATE sources SET complete=0,unavailable=0 WHERE id=? AND active=1", [key])?;
            tx.execute("UPDATE catalog_queue SET done=0,fallback=1 WHERE id IN
                (SELECT id FROM catalog_queue INDEXED BY catalog_source WHERE source=? ORDER BY id LIMIT 16)", [key])?;
        }
        let next = if keys.len() == 32 { &keys[31] } else { "done" };
        tx.execute("UPDATE meta SET value=? WHERE key=?", [next, marker])?;
        tx.commit()?;
        Ok(next != "done")
    }

    pub fn consume(
        &mut self,
        state: &Path,
        budget: &Budget,
        cancel: &AtomicBool,
    ) -> Result<CatchupProgress> {
        self.consume_mode(state, budget, cancel, Pass::Interactive)
    }

    pub(in crate::state::search_index) fn consume_worker_page(
        &mut self,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<CatchupProgress> {
        // A short history normally opens a queued binding, revalidates it
        // and opens the transcript. Amortize journal pages over more visits
        // without extending the admission window or the per-source limits.
        let budget = Budget {
            files: Pass::Worker.limit() * 3,
            ..Budget::interactive()
        };
        self.consume_mode(state, &budget, cancel, Pass::Worker)
    }

    pub(in crate::state::search_index) fn prepare_metadata(
        &mut self,
        state: &Path,
        budget: &Budget,
        cancel: &AtomicBool,
    ) -> Result<CatchupProgress> {
        self.consume_mode(state, budget, cancel, Pass::Headers)
    }

    fn consume_mode(
        &mut self,
        state: &Path,
        budget: &Budget,
        cancel: &AtomicBool,
        pass: Pass,
    ) -> Result<CatchupProgress> {
        if budget.files > 256
            || budget.directory_entries > 2000
            || budget.records > 512
            || budget.bytes > 8 << 20
            || budget.deadline > Instant::now() + Duration::from_secs(2)
        {
            return Err("Invalid queue catch-up budget".into());
        }
        let mut progress = CatchupProgress::default();
        if !progress.ingestion.available(budget, cancel) {
            progress.ingestion.stopped = true;
            return Ok(progress);
        }
        self.verify_step_state(state)?;
        self.catalog_schema()?;
        if self.capacity_replay_page().map_err(|e| e.to_string())? {
            progress.ingestion.stopped = true;
            return Ok(progress);
        }
        // Revisit older decoder refusals and seed the compact cache in bounded
        // batches. A failed parse in this decoder version remains unavailable.
        self.index.connection().execute("UPDATE catalog_queue SET done=0,skipped=0,identity=NULL WHERE id IN(SELECT id FROM (SELECT id,done,skipped,identity FROM catalog_queue WHERE reader_version<? ORDER BY reader_version,id LIMIT 32) WHERE done<>0 OR skipped<>0 OR identity IS NOT NULL)", [metadata_cache::VERSION]).map_err(|e| e.to_string())?;
        progress.pruned_paths = self.prune_catalog(budget, cancel)?;
        self.cleanup()?;
        // A queue page owns a single write transaction. Keep the metadata
        // reader's separate connection setup outside the writer lock.
        let mut reader = metadata::Reader::cached(state);
        let owned = self.begin_step()?;
        let result = self.consume_page(state, budget, cancel, pass, &mut reader, &mut progress);
        if owned && result.is_err() {
            // A statement error may leave a partially written page, or SQLite
            // may already have rolled back the entire transaction.
            self.step = false;
            let db = self.index.connection();
            if !db.is_autocommit() {
                db.execute_batch("ROLLBACK").map_err(|e| e.to_string())?;
            }
        } else {
            self.end_step(owned)?;
        }
        result?;
        Ok(progress)
    }

    fn consume_page(
        &mut self,
        state: &Path,
        budget: &Budget,
        cancel: &AtomicBool,
        pass: Pass,
        reader: &mut metadata::Reader,
        progress: &mut CatchupProgress,
    ) -> Result<()> {
        let started = Instant::now();
        let metadata_only = pass == Pass::Headers;
        if !metadata_only {
            self.sweep(state, budget, &mut progress.ingestion, cancel, reader)?;
        }
        let last:i64=self.index.connection().query_row("SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key='queue_cursor'),0)",[],|r|r.get(0)).map_err(|e|e.to_string())?;
        let mut rows = self.queue_page(if metadata_only { 0 } else { last }, pass)?;
        if rows.is_empty() && last > 0 {
            rows = self.queue_page(0, pass)?;
        }
        let mut revisit = if metadata_only {
            None
        } else {
            self.prioritize_revisit(&mut rows, pass)?
        };
        let regular = if pass == Pass::Worker && revisit.is_none() {
            self.group_worker_rows(&mut rows).map_err(|e| e.to_string())?
        } else {
            None
        };
        for (id, path, kind) in rows {
            // Group short visits but let a long history release the writer
            // before starting another. The first source retains its normal
            // budget even if the sweep took most of the admission interval.
            let full = !metadata_only
                && progress.visited_paths > 0
                && (started.elapsed() >= Duration::from_millis(25)
                    || progress.ingestion.bytes >= 512 << 10);
            if full || !progress.ingestion.available(budget, cancel) {
                progress.ingestion.stopped = true;
                break;
            }
            self.step_open()?;
            self.consume_row(
                state,
                (id, path, kind, metadata_only),
                budget,
                cancel,
                progress,
                reader,
            )?;
            if let Some(hint) = revisit.take() {
                let db = self.index.connection();
                if hint == id {
                    // This row jumped the queue. Restore the regular position.
                    // Zero reserves the next turn for it across worker restarts.
                    self.queue_cursor(last)?;
                    db.execute(
                        "UPDATE meta SET value='0' WHERE key='query_revisit' AND value=?",
                        [id.to_string()],
                    )
                    .map_err(|e| e.to_string())?;
                    revisit = Some(0);
                } else {
                    db.execute(
                        "DELETE FROM meta WHERE key='query_revisit' AND value=?",
                        [hint.to_string()],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }
        self.step_open()?;
        // Only the regular head advanced in queue order. Never jump past a
        // pending row because a nearby source was processed opportunistically.
        if let Some(id) = regular.filter(|_| progress.visited_paths > 0) {
            self.queue_cursor(id)?;
        }
        let catalog = self.catalog_status()?;
        let coverage = self.index.status().map_err(|e| e.to_string())?;
        let ready = catalog["discovery"] == "complete"
            && catalog["pending_paths"] == 0
            && catalog["fallback_sources"] == 0
            && catalog["invalidation_overflow"] == false
            && catalog["unknown_metadata"] == false
            && catalog["invalid_metadata"] == false
            && coverage.pending_sources == 0
            && coverage.unavailable_sources == 0
            && !coverage.evicted;
        self.index.catalog_ready(ready).map_err(|e| e.to_string())
    }

    fn consume_row(
        &mut self,
        state: &Path,
        (id, path, kind, metadata_only): (i64, PathBuf, String, bool),
        budget: &Budget,
        cancel: &AtomicBool,
        progress: &mut CatchupProgress,
        reader: &mut metadata::Reader,
    ) -> Result<()> {
        let record = queued_record(state, &path, &kind, &mut progress.ingestion, budget, reader);
        if metadata_only && matches!(&record, Ok(metadata::Record::OverBudget)) {
            // This version records an attempt, not coverage. An oversized header
            // stays pending/unknown and the rotating ingestion queue retries it;
            // it must not pin all later preparation at the same directory prefix.
            self.index
                .connection()
                .execute(
                    "UPDATE catalog_queue SET reader_version=? WHERE id=?",
                    params![metadata_cache::VERSION, id],
                )
                .map_err(|e| e.to_string())?;
        }
        let mut record = match record {
            Ok(metadata::Record::Ready(record)) => record,
            Ok(metadata::Record::Deferred | metadata::Record::OverBudget) => {
                reader.cache_into(self.index.connection(), &path)?;
                progress.ingestion.stopped = true;
                // Leave it pending, but let later bounded slices reach
                // other paths even when this record needs a larger slice.
                self.queue_cursor(id)?;
                progress.visited_paths += 1;
                return Ok(());
            }
            Err(_) => {
                // An invalid/missing staged file is not a verified source.
                // Keep a visible unavailable marker, not a fake empty match.
                self.skip_queued(id, false)?;
                self.queue_cursor(id)?;
                progress.visited_paths += 1;
                return Ok(());
            }
        };
        reader.cache_into(self.index.connection(), &path)?;
        if kind == "archive" {
            rename::normalize_archive(&mut record)?;
        }
        if record["rename_shadow"] == true {
            self.skip_queued(id, true)?;
            self.queue_cursor(id)?;
            progress.visited_paths += 1;
            return Ok(());
        }
        let native = kind == "native" || record["backend"] == "dsh";
        if native {
            record["agent"] = json!("dsh");
        }
        let target = record_target(&record);
        let source = match target.key() {
            Ok(key) => key,
            Err(_) => {
                self.skip_queued(id, false)?;
                self.queue_cursor(id)?;
                progress.visited_paths += 1;
                return Ok(());
            }
        };
        let identity = Identity {
            name: target.name.clone(),
            run_id: target.run_id.clone(),
            conversation_id: target.conversation_id.clone(),
            archive_id: target.archive_id.clone(),
        };
        let updated = record["updated"]
            .as_f64()
            .or_else(|| record["created"].as_f64())
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        self.index
            .connection()
            .execute(
                "UPDATE catalog_queue SET identity=?1,source=?2,updated=?3,skipped=0,reader_version=?4
                 WHERE id=?5 AND (identity IS NOT ?1 OR source IS NOT ?2 OR updated IS NOT ?3
                    OR skipped<>0 OR reader_version<>?4)",
                params![
                    serde_json::to_string(&identity).map_err(|e| e.to_string())?,
                    source,
                    updated,
                    metadata_cache::VERSION,
                    id
                ],
            )
            .map_err(|e| e.to_string())?;
        if metadata_only && !native {
            progress.visited_paths += 1;
            return Ok(()); // History remains pending; fresh fallback can use its header.
        }
        if native {
            // The native engine remains authoritative; the existing bounded
            // query stays its fallback until an indexed adapter is admitted.
            if self.index.register(&target).is_ok() {
                let _ = self.index.source_progress(&source, false, true);
            }
        } else {
            let remaining = Budget {
                files: (budget.files - progress.ingestion.files).min(32),
                directory_entries: budget.directory_entries.saturating_sub(
                    progress
                        .ingestion
                        .directory_entries
                        .max(progress.ingestion.locator_probes),
                ),
                records: budget.records - progress.ingestion.records,
                bytes: budget.bytes - progress.ingestion.bytes,
                deadline: budget.deadline,
            };
            // The page already swept and cleaned up once. Revalidate this
            // source in the same transaction without another four-file sweep.
            self.verify_step_state(state)?;
            self.wire_roots.clear();
            let mut read = Progress::default();
            if read.available(&remaining, cancel) {
                let flow = self.step_identity(
                    state, &identity, &source, &remaining, cancel, reader, &mut read,
                )?;
                read.stopped |= flow == Flow::Stop;
            }
            read.stopped |= !read.available(&remaining, cancel);
            progress.ingestion.files += read.files;
            progress.ingestion.directory_entries += read.directory_entries;
            progress.ingestion.locator_probes += read.locator_probes;
            progress.ingestion.records += read.records;
            progress.ingestion.bytes += read.bytes;
            progress.ingestion.metadata_io += read.metadata_io;
            progress.ingestion.targets += read.targets;
            progress.ingestion.stopped |= read.stopped;
            progress.ingestion.errors.extend(read.errors);
            progress.ingestion.errors.truncate(16);
        }
        // Never mark the row done for index rows that SQLite rolled back.
        self.step_open()?;
        let complete: Option<(bool, bool, bool)> = self
            .index
            .connection()
            .query_row(
                "SELECT active,complete,unavailable FROM sources WHERE id=?",
                [&source],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        // Known unavailable histories are served by fallback. Unconsumed
        // healthy cursors remain in the round-robin pending queue.
        let done = complete
            .is_some_and(|(active, complete, unavailable)| !active || complete || unavailable);
        let fallback = kind != "archive"
            || !complete
                .is_some_and(|(active, complete, unavailable)| active && complete && !unavailable);
        // Assigning fallback even to its current value rewrites the legacy
        // source and recency indexes. Live rows usually only change done.
        let db = self.index.connection();
        let changed = db
            .execute(
                "UPDATE catalog_queue SET done=?1 WHERE id=?3 AND fallback=?2 AND done<>?1",
                params![done, fallback, id],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            db.execute(
                "UPDATE catalog_queue SET done=?1,fallback=?2 WHERE id=?3 AND fallback<>?2",
                params![done, fallback, id],
            )
            .map_err(|e| e.to_string())?;
        }
        self.queue_cursor(id)?;
        progress.visited_paths += 1;
        Ok(())
    }

    fn skip_queued(&self, id: i64, shadow: bool) -> Result<()> {
        self.index.connection().execute("UPDATE catalog_queue SET done=1,identity=?,source=NULL,skipped=?,fallback=?,reader_version=? WHERE id=?",params![if shadow{"null"}else{""},if shadow{2}else{1},!shadow,metadata_cache::VERSION,id]).map_err(|e|e.to_string())?;
        Ok(())
    }

    fn queue_cursor(&self, id: i64) -> Result<()> {
        self.index
            .connection()
            .execute(
                "INSERT INTO meta VALUES('queue_cursor',?) ON CONFLICT(key)
                 DO UPDATE SET value=excluded.value WHERE meta.value<>excluded.value",
                [id.to_string()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn prune_catalog(&self, budget: &Budget, cancel: &AtomicBool) -> Result<usize> {
        if self.catalog_status()?["discovery"] != "complete" {
            return Ok(0);
        }
        let generation: Option<String> = self
            .index
            .connection()
            .query_row(
                "SELECT value FROM meta WHERE key='catalog_generation'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(generation) = generation else {
            return Ok(0);
        };
        let mut old = Vec::new();
        for op in ["<", ">"] {
            let sql = format!(
                "SELECT id,source FROM catalog_queue WHERE seen{op}? ORDER BY seen,id LIMIT 16"
            );
            let batch = self
                .index
                .connection()
                .prepare(&sql)
                .map_err(|e| e.to_string())?
                .query_map([&generation], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?;
            old.extend(batch);
        }
        let mut pruned = 0;
        for (id, source) in old.into_iter().take(16) {
            if cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline {
                break;
            }
            if let Some(source) = source {
                self.retire(&source)?;
            }
            self.index
                .connection()
                .execute("DELETE FROM catalog_queue WHERE id=?", [id])
                .map_err(|e| e.to_string())?;
            pruned += 1;
        }
        Ok(pruned)
    }
    // The regular queue always gets its next visit. During a large initial
    // backlog the rest of the page can share B-tree leaves in the message,
    // source and input cursor indexes. The hint is local to this open store
    // and only affects locality. It never advances an input or marks work done.
    fn group_worker_rows(&mut self, rows: &mut Vec<QueueRow>) -> rusqlite::Result<Option<i64>> {
        let limit = Pass::Worker.limit();
        if rows.len() < limit {
            return Ok(None);
        }
        let db = self.index.connection();
        let dense: bool = db.query_row(
            "SELECT pending >= 512 AND pending * 4 >= paths FROM catalog_totals WHERE id=1",
            [],
            |r| r.get(0),
        )?;
        if !dense {
            return Ok(None);
        }
        // Limit before checking done. A sparse range must never turn this
        // into an unbounded walk in search of pending rows.
        let head = rows[0].0;
        let mut stmt = db.prepare(SOURCE_WINDOW)?;
        let mut found = stmt.query(params![self.source_hint, limit - 1])?;
        let mut neighbors = Vec::with_capacity(limit - 1);
        let mut next = String::new();
        while let Some(row) = found.next()? {
            next = row.get(0)?;
            let id: i64 = row.get(1)?;
            if id != head && !row.get::<_, bool>(4)? {
                neighbors.push((id, PathBuf::from(row.get::<_, String>(2)?), row.get(3)?));
            }
        }
        self.source_hint = next;
        if neighbors.len() < limit / 2 {
            return Ok(None);
        }
        rows.truncate(1);
        rows.extend(neighbors);
        Ok(Some(head))
    }

    // Promote at most one pending row without expanding the regular page.
    // The slot stores a local queue id, never a path or a search expression.
    fn prioritize_revisit(
        &self,
        rows: &mut Vec<QueueRow>,
        pass: Pass,
    ) -> Result<Option<i64>> {
        let db = self.index.connection();
        let hint: Option<i64> = db.query_row(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='query_revisit'", [],
            |r| r.get(0),
        ).optional().map_err(|e| e.to_string())?;
        if let Some(id) = hint.filter(|id| *id > 0) {
            let priority = db.query_row(
                "SELECT path,kind FROM catalog_queue WHERE id=? AND done=0", [id],
                |r| Ok((id, PathBuf::from(r.get::<_, String>(0)?), r.get(1)?)),
            ).optional().map_err(|e| e.to_string())?;
            if let Some(row) = priority {
                rows.retain(|other| other.0 != id);
                rows.truncate(pass.limit() - 1);
                rows.insert(0, row);
            }
        }
        Ok(hint)
    }

    fn queue_page(&self, after: i64, pass: Pass) -> Result<Vec<QueueRow>> {
        let metadata_only = pass == Pass::Headers;
        let sql = if metadata_only {
            "SELECT id,path,kind FROM catalog_queue WHERE reader_version<? AND id>=? ORDER BY reader_version,id LIMIT ?"
        } else {
            "SELECT id,path,kind FROM catalog_queue WHERE done=0 AND id>? ORDER BY id LIMIT ?"
        };
        let mut statement = self
            .index
            .connection()
            .prepare(sql)
            .map_err(|e| e.to_string())?;
        let map = |r: &rusqlite::Row<'_>| {
            Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?), r.get(2)?))
        };
        let rows = if metadata_only {
            statement.query_map(params![metadata_cache::VERSION, after, pass.limit()], map)
        } else {
            statement.query_map(params![after, pass.limit()], map)
        }
        .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

}

fn queued_record(
    state: &Path,
    path: &Path,
    kind: &str,
    progress: &mut Progress,
    budget: &Budget,
    reader: &mut metadata::Reader,
) -> Result<metadata::Record> {
    let parents = match kind {
        "binding" => vec![state.to_owned(), state.join("bindings"), state.join("sessions")],
        "archive" => vec![state.join("archives")],
        "native" => vec![state.join("dsh/bindings"), state.join("dsh/sessions")],
        _ => return Err("Unknown queued source kind".into()),
    };
    if !parents.iter().any(|parent| path.parent() == Some(parent)) || !candidate(state, path, kind) {
        return Err("Queued source is outside this state configuration".into());
    }
    let record = match reader.read(path, progress, budget, 0)? {
        metadata::Record::Ready(record) => record,
        other => return Ok(other),
    };
    if !record.is_object() || (kind != "native" && record["backend"] != "dsh" && record["version"] != 1) {
        return Err("Queued source is not a binding".into());
    }
    if kind == "native" && record["backend"] != "dsh" {
        return Err("Native source identity changed".into());
    }
    Ok(metadata::Record::Ready(record))
}

#[cfg(test)]
mod tests;
