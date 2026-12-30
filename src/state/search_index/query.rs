//! Cursor pages contain freshly verified public history hits. Live/incomplete
//! histories retain the existing bounded scan, separately from the index cursor.
use super::*;
use regex::RegexBuilder;
use std::collections::{BTreeMap, BTreeSet};

mod context;

const QUERY_ABI: &str = "content-search-query-v1";
const CANDIDATE_BUDGET: usize = 512;
const INDEX_REPLY_BYTES: usize = 2 << 20;
const FALLBACK_REPLY_BYTES: usize = 5 << 20;

enum SourceProof {
    Current(Value),
    Extended(Value, BTreeSet<String>),
    OverBudget,
    Deferred,
    Unavailable,
}

pub(in crate::state) fn read(query: &str, limit: usize, cursor: Option<&str>, scope: &search::Scope, phase: Option<&str>) -> Result<Value> {
    if query.chars().count() < 2 || !(1..=100).contains(&limit) {
        return Err("Indexed search requires 2..256 characters and a limit of 1..100".into());
    }
    let prefix = scope.cursor_prefix()?;
    let cursor = cursor.map(|c| c.strip_prefix(&prefix).ok_or("Search scope changed")).transpose()?;
    let preview = phase == Some("--index-preview");
    if !preview {
        lower_own_priority();
    }
    if phase == Some("--index-supplement") {
        return bounded_fallback(query, limit, true, scope);
    }
    let state = root();
    let mut store = match Store::open(&state.join("content-search-v1")) {
        Ok(store) => store,
        Err(_) if cursor.is_none() => return fallback_only(query, limit, scope),
        Err(_) => return Err("Search index unavailable; start a new search".into()),
    };
    let cancel = AtomicBool::new(false);
    // Let the first paint use verified hits even while history is changing.
    // The desktop requests the same bounded fresh scan separately.
    let budget = Budget {
        files: 128,
        directory_entries: 2000,
        records: 512,
        bytes: 8 << 20,
        deadline: Instant::now() + Duration::from_millis(500),
    };
    let mut reply = match store.publish_scoped(&state, query, limit, cursor, &budget, &cancel, scope) {
        Ok(reply) => reply,
        Err(_) if cursor.is_none() => return fallback_only(query, limit, scope),
        Err(error) => return Err(error),
    };
    if let Some(next) = reply["next_cursor"].as_str() {
        reply["next_cursor"] = json!(format!("{prefix}{next}"));
    }
    // A dense global term may exhaust the candidate prefix before the
    // requested source or category. Keep its bounded fresh path available.
    if reply["index_coverage"]["state"] != "ready"
        || (cursor.is_none() && !prefix.is_empty() && !reply["next_cursor"].is_null())
        || scope.target.is_some()
    {
        if preview {
            reply["supplement"] = json!(true);
        } else {
            reply["fallback"] = bounded_fallback(query, limit, true, scope)?;
        }
        reply["truncated"] = json!(true);
    }
    Ok(reply)
}

fn bounded_fallback(query: &str, limit: usize, maps: bool, scope: &search::Scope) -> Result<Value> {
    let mut reply = search::legacy(query, limit, maps, scope)?;
    let Some(results) = reply["results"].as_array_mut() else {
        return Err("Invalid legacy search response".into());
    };
    let mut bytes = 2;
    let mut contexts = Vec::new();
    if scope.context {
        contexts.extend(results.iter_mut().map(|hit| hit.as_object_mut().and_then(|row| row.remove("context"))));
    }
    let keep = results
        .iter()
        .take_while(|hit| {
            let size = serde_json::to_vec(hit).map_or(FALLBACK_REPLY_BYTES + 1, |v| v.len() + 1);
            if bytes + size > FALLBACK_REPLY_BYTES { return false; }
            bytes += size;
            true
        })
        .count();
    for (hit, context) in results.iter_mut().take(keep).zip(contexts) {
        if let Some(context) = context {
            hit["context"] = context;
            search::context::fit(hit, &mut bytes, FALLBACK_REPLY_BYTES);
        }
    }
    if keep < results.len() {
        results.truncate(keep);
        reply["truncated"] = json!(true);
    }
    Ok(reply)
}
fn fallback_only(query: &str, limit: usize, scope: &search::Scope) -> Result<Value> {
    Ok(
        json!({"abi":QUERY_ABI,"query":query,"results":[],"next_cursor":null,
        "index_coverage":{"state":"unavailable"},"truncated":true,"unavailable_sessions":0,
        "fallback":bounded_fallback(query,limit,false,scope)?}),
    )
}

impl Store {
    /// Bounded query/proof entry point for a future owned worker. It enumerates
    /// no catalog, starts no task, and retains only this page's verified targets.
    #[cfg(test)]
    pub fn publish(&mut self, state: &Path, query: &str, limit: usize, cursor: Option<&str>,
        budget: &Budget, cancel: &AtomicBool) -> Result<Value> {
        self.publish_scoped(state, query, limit, cursor, budget, cancel, &search::Scope::default())
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_scoped(
        &mut self,
        state: &Path,
        query: &str,
        limit: usize,
        cursor: Option<&str>,
        budget: &Budget,
        cancel: &AtomicBool,
        scope: &search::Scope,
    ) -> Result<Value> {
        if !(1..=100).contains(&limit)
            || budget.files > 128
            || budget.directory_entries > 2000
            || budget.bytes > 8 << 20
            || budget.deadline > Instant::now() + Duration::from_secs(2)
        {
            return Err("Invalid indexed publication budget".into());
        }
        if crate::platform::canonical(state).map_err(|e| e.to_string())?
            != crate::platform::canonical(self.directory.parent().ok_or("Invalid index path")?)
                .map_err(|e| e.to_string())?
        {
            return Err("Search-index query configuration changed".into());
        }
        self.wire_roots.clear();
        let pattern = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
            .map_err(|e| e.to_string())?;
        let mut next = Some(match cursor {
            Some(cursor) => cursor.to_owned(),
            None => self
                .index
                .start_cursor(query, limit)
                .map_err(|e| e.to_string())?,
        });
        let upper = if scope.context {
            self.index.connection().query_row("SELECT COALESCE(MAX(id),0) FROM messages", [], |r| r.get(0)).unwrap_or(0)
        } else { 0 };
        let mut sources = Vec::new();
        let mut results = Vec::new();
        let mut activity = Vec::new();
        let mut scan = *budget;
        let mut scopes = search::ArchiveScopes::new();
        let mut progress = Progress::default();
        let mut reader = metadata::Reader::foreground(state);
        let mut verified = BTreeMap::<String, Option<Value>>::new();
        let mut extensions = BTreeMap::new();
        let mut candidates = 0;
        let mut bytes = 2;
        let mut rejected = 0;
        while results.len() < limit
            && candidates <= CANDIDATE_BUDGET - zerus_content_search::CANDIDATES
            && next.is_some()
            && progress.available(&scan, cancel)
        {
            let budget = &scan;
            let before = next.clone();
            let page = self
                .index
                .query_part(query, limit, 1, next.as_deref())
                .map_err(|e| e.to_string())?;
            candidates += page.candidates;
            next = page.next_cursor;
            let Some(hit) = page.hits.into_iter().next() else {
                continue;
            };
            if !scope.includes(&hit) { continue; }
            // Unsupported adapters retain native/legacy reads. They cannot
            // acquire a retirement tombstone merely for lacking a fingerprint.
            if !["codex", "claude", "kimi"].contains(&hit.target.agent.as_str()) {
                continue;
            }
            let key = hit.target.key().map_err(|e| e.to_string())?;
            if !verified.contains_key(&key) {
                if budget.bytes.saturating_sub(progress.bytes) < 512
                    || budget.files.saturating_sub(progress.files) < 2
                {
                    next = before;
                    break;
                }
                let identity = Identity {
                    name: hit.target.name.clone(),
                    run_id: hit.target.run_id.clone(),
                    conversation_id: hit.target.conversation_id.clone(),
                    archive_id: hit.target.archive_id.clone(),
                };
                let proof = binding(state, &identity, &mut progress, budget, &mut reader, 512)
                    .and_then(|record| match record {
                        metadata::Record::Ready(record) => {
                            self.verify_source(record, &key, &mut progress, budget, cancel)
                        }
                        metadata::Record::Deferred => Ok(SourceProof::Deferred),
                        metadata::Record::OverBudget if !activity.is_empty() => Ok(SourceProof::Deferred),
                        metadata::Record::OverBudget => Ok(SourceProof::Unavailable),
                    });
                let target = match proof {
                    Ok(SourceProof::Current(target)) => Some(target),
                    Ok(SourceProof::Extended(target, replaced)) => {
                        self.query_update(|| self.revisit(&key))?;
                        extensions.insert(key.clone(), replaced);
                        Some(target)
                    }
                    Ok(SourceProof::OverBudget) if !verified.is_empty() => {
                        // This source may fit at the start of the next page.
                        next = before;
                        break;
                    }
                    Ok(SourceProof::Deferred) => {
                        next = before;
                        break;
                    }
                    Ok(SourceProof::Unavailable | SourceProof::OverBudget) => {
                        // A failed proof always excludes this source. A busy
                        // writer can defer its maintenance until a later pass.
                        self.query_update(|| self.revisit(&key))?;
                        rejected += 1;
                        None
                    }
                    Err(_) if cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline => {
                        next = before;
                        break;
                    }
                    Err(_) => {
                        self.query_update(|| self.retire(&key))?;
                        rejected += 1;
                        None
                    }
                };
                verified.insert(key.clone(), target);
            }
            let Some(Some(record)) = verified.get(&key) else {
                continue;
            };
            // The fresh channel owns changing snapshots and any provider ID
            // reused by the suffix. Journal rows still need their own proof.
            if extensions.get(&key).is_some_and(|ids| {
                hit.message.source == "snapshot" || ids.contains(&hit.message.id)
            }) {
                continue;
            }
            let proof = activity::Candidate::new(results.len(), key.clone(), &before, &hit);
            let Some(mut hit) = search::indexed_hit(pattern.clone(), hit, record) else {
                continue;
            };
            scopes.enrich(&mut hit);
            let size = serde_json::to_vec(&hit).map_err(|e| e.to_string())?.len() + 1;
            if bytes + size > INDEX_REPLY_BYTES {
                next = before;
                break;
            }
            bytes += size;
            if let Some(proof) = proof {
                if activity.is_empty() {
                    // Reserve the first proof before admitting any more bindings.
                    // Its raw payload can be much larger than the search excerpt.
                    scan.files = scan.files.saturating_sub(1);
                    scan.bytes = scan.bytes.saturating_sub(RECORD_BYTES);
                    let left = scan.deadline.saturating_duration_since(Instant::now());
                    scan.deadline -= (left / 5).min(Duration::from_millis(50));
                }
                activity.push(proof);
            }
            sources.push(key);
            results.push(hit);
        }
        let proof = match self.prove_activity(&activity, &verified, budget, &mut progress, cancel,
            scope.context.then_some(&mut results[..])) {
            Ok(proof) => proof,
            Err(error) if matches!(error, activity_pages::ReadError::Paused | activity_pages::ReadError::Revoked)
                || cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline => {
                activity::Proof {
                    paused: activity.first().map(|row| row.slot),
                    ..Default::default()
                }
            }
            Err(_) => activity::Proof::default(),
        };
        progress.stopped |= proof.paused.is_some();
        if !proof.replay.is_empty() {
            // Old completed archives keep their original binding stamps.
            // Reopen only the affected queue rows, in one bounded update.
            let db = self.index.connection();
            let catalog: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_source')",
                [], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if catalog {
                self.query_update(|| {
                    db.execute(
                        "UPDATE catalog_queue SET done=0,fallback=1 WHERE id IN
                        (SELECT id FROM catalog_queue INDEXED BY catalog_source
                         WHERE source IN (SELECT value FROM json_each(?1)) LIMIT 100)",
                        [json!(proof.replay).to_string()],
                    ).map_err(|e| e.to_string())?;
                    Ok(())
                })?;
            }
        }
        if scope.context {
            let mut reads = search::context::Reads {
                bytes: budget.bytes.saturating_sub(progress.bytes),
                records: budget.records.saturating_sub(progress.records),
                deadline: budget.deadline,
            };
            let db = self.index.connection();
            if let Ok(tx) = db.unchecked_transaction() {
                for (key, hit) in sources.iter().zip(&mut results) {
                    if !reads.available() || cancel.load(Ordering::Relaxed) { break; }
                    if let Ok(window) = context::transcript(&tx, key, extensions.get(key), hit, &mut reads, upper) {
                        window.attach(hit);
                    }
                }
            }
            for hit in &mut results {
                search::context::fit(hit, &mut bytes, INDEX_REPLY_BYTES);
            }
            progress.bytes = budget.bytes - reads.bytes;
            progress.records = budget.records - reads.records;
        }
        let mut gaps = std::collections::BTreeSet::new();
        for candidate in activity.into_iter().rev() {
            if proof.paused.is_some_and(|slot| candidate.slot >= slot) {
                results.truncate(candidate.slot);
                next = candidate.before;
            } else if !proof.accepted.contains(&candidate.slot) {
                results.remove(candidate.slot);
                gaps.insert(candidate.key);
            }
        }
        if !gaps.is_empty() {
            rejected += gaps.len();
            progress.errors.push("Activity rows could not be verified in the retained journal".into());
        }
        let status = self.status()?;
        let ready = status["coverage"]["state"] == "ready"
            && !scopes.incomplete
            && status["catalog"]["discovery"] == "complete"
            && status["catalog"]["fallback_sources"] == 0
            && status["catalog"]["unsupported_native"] == false
            && status["catalog"]["invalidation_overflow"] == false
            && extensions.is_empty()
            && rejected == 0
            && catalog::activity_unchanged(state, self.index.connection());
        let mut coverage = status["coverage"].clone();
        if !ready && coverage["state"] == "ready" {
            coverage["state"] = json!("indexing");
        }
        Ok(
            json!({"abi":QUERY_ABI,"query":query,"results":results,"next_cursor":next,
            "index_coverage":coverage,"catalog":status["catalog"],"truncated":next.is_some()||!ready,
            "unavailable_sessions":rejected,"candidates":candidates,"proof":progress,"fallback":null}),
        )
    }

    // A worker holding BEGIN IMMEDIATE still permits reads. Never spend the
    // page's proof budget waiting to become a second writer, or discard hits
    // from other verified sources because this hint could not be persisted.
    // Only query-side maintenance can yield. A later query must prove every
    // hit again, including when a retirement transaction was rolled back.
    fn query_update(&self, update: impl FnOnce() -> Result<()>) -> Result<()> {
        let db = self.index.connection();
        if !db.is_autocommit() {
            return update();
        }
        let timeout: u64 = db.query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        db.busy_timeout(Duration::ZERO).map_err(|e| e.to_string())?;
        let started = rusqlite::Transaction::new_unchecked(
            db, rusqlite::TransactionBehavior::Immediate,
        );
        db.busy_timeout(Duration::from_millis(timeout)).map_err(|e| e.to_string())?;
        let busy = |error: &rusqlite::Error| matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        );
        let transaction = match started {
            Ok(transaction) => transaction,
            Err(error) if busy(&error) => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
        update()?;
        match transaction.commit() {
            Ok(()) => Ok(()),
            Err(error) if busy(&error) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn revisit(&self, key: &str) -> Result<()> {
        self.index
            .source_progress(key, false, false)
            .map_err(|e| e.to_string())?;
        let catalog: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_source')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if catalog {
            self.index
                .connection()
                .execute(
                    "UPDATE catalog_queue SET done=0,fallback=1 WHERE id IN
                (SELECT id FROM catalog_queue WHERE source=? ORDER BY id LIMIT 16)",
                    [key],
                )
                .map_err(|e| e.to_string())?;
            // One bounded hint. The worker reopens the queued path with all
            // normal ownership checks before it can consume this source.
            self.index.connection().execute(
                "INSERT OR IGNORE INTO meta(key,value)
                SELECT 'query_revisit',CAST(id AS TEXT) FROM catalog_queue
                WHERE source=? ORDER BY id LIMIT 1", [key],
            ).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn verify_source(
        &mut self,
        record: Value,
        key: &str,
        progress: &mut Progress,
        budget: &Budget,
        cancel: &AtomicBool,
    ) -> Result<SourceProof> {
        let encoded: String = match self.index.connection().query_row(
            "SELECT cursor FROM input_cursors WHERE source=? AND length(cursor)<=16384",
            [key],
            |r| r.get(0),
        ) {
            Ok(encoded) => encoded,
            Err(error) if matches!(error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            ) => return Ok(SourceProof::Deferred),
            Err(_) => return Err("Source cursor unavailable".into()),
        };
        let cursor: Cursor = serde_json::from_str(&encoded).map_err(|_| "Invalid source cursor")?;
        let stamp = match cursor.stamp.as_ref() {
            Some(stamp) => stamp,
            None if record["agent"] == "kimi" => return Ok(SourceProof::Unavailable),
            None => return Err("Source fingerprint unavailable".into()),
        };
        if record["agent"] == "kimi" {
            if !self
                .verify_wire(&record, &cursor, budget, progress, cancel)
                .unwrap_or(false)
            {
                return Ok(SourceProof::Unavailable);
            }
        } else if stamp.path != Path::new(string(&record, "transcript")) {
            return Err("Source path changed".into());
        }
        progress.files += 1;
        let mut file = crate::platform::no_follow(fs::OpenOptions::new().read(true))
            .open(&stamp.path)
            .map_err(|_| "Source unavailable")?;
        let (identity, metadata) =
            crate::platform::FileIdentity::with_metadata(&file).map_err(|e| e.to_string())?;
        if !metadata.is_file()
            || metadata.len() < stamp.len
            || identity.device != stamp.device
            || identity.inode != stamp.inode
            || (metadata.len() == stamp.len
                && (identity.modified != stamp.modified || identity.modified_nanos != stamp.nanos))
        {
            return Err("Source fingerprint changed".into());
        }
        let head = sample(&mut file, 0, stamp.head_bytes, progress, budget)?;
        let tail = sample(
            &mut file,
            cursor.offset.saturating_sub(256),
            cursor.offset.min(256) as usize,
            progress,
            budget,
        )?;
        if stamp.head != head || stamp.tail != tail {
            return Err("Source text changed".into());
        }
        if metadata.len() > stamp.len {
            // Growth must never make a failed Kimi locator check, changed
            // binding or replaced file eligible for publication.
            if !string(&record, "archive_id").is_empty()
                || cursor.skipping
                || cursor.projection.is_some()
                || cursor.offset > stamp.len
                || cursor.chunk_version == 0
            {
                return Ok(SourceProof::Unavailable);
            }
            return verify_extension(
                record, file, identity, cursor.offset..metadata.len(), progress, budget, cancel,
            );
        }
        Ok(SourceProof::Current(record))
    }
}

// A worker may have consumed only part of an earlier append. Start at its
// verified line boundary, never the older file length: a replacement or a
// new ownership marker may be in the intervening rows. Check the entire
// unread suffix once per source per page without advancing the input cursor.
fn verify_extension(
    record: Value,
    mut file: fs::File,
    identity: crate::platform::FileIdentity,
    growth: std::ops::Range<u64>,
    progress: &mut Progress,
    budget: &Budget,
    cancel: &AtomicBool,
) -> Result<SourceProof> {
    // At most one worker read and three ingestion slices. Leave room in
    // a fresh 512-record page for journal proofs and other sources.
    const MAX_ROWS: usize = 384;
    let size = growth.end - growth.start;
    if size > READ_BYTES as u64 {
        return Ok(SourceProof::Unavailable);
    }
    if size as usize > budget.bytes.saturating_sub(progress.bytes) {
        return Ok(SourceProof::OverBudget);
    }
    let mut bytes = vec![0; size as usize];
    progress.bytes += bytes.len();
    if file
        .seek(SeekFrom::Start(growth.start))
        .and_then(|_| file.read_exact(&mut bytes))
        .is_err()
    {
        return Ok(SourceProof::Unavailable);
    }
    if !crate::platform::FileIdentity::with_metadata(&file)
        .is_ok_and(|(current, metadata)| current == identity && metadata.len() == growth.end)
    {
        return Ok(SourceProof::Unavailable);
    }
    let mut replaced = BTreeSet::new();
    for (n, line) in bytes.split_inclusive(|c| *c == b'\n').enumerate() {
        if n == MAX_ROWS {
            return Ok(SourceProof::Unavailable);
        }
        if progress.records >= budget.records {
            return Ok(SourceProof::OverBudget);
        }
        if cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline {
            return Ok(SourceProof::Deferred);
        }
        progress.records += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let value = match search::transcript_row(string(&record, "agent"), line) {
            Ok(Some(value)) => value,
            Ok(None) => continue,
            // An uncommitted final line cannot replace a published row.
            Err(_) if !line.ends_with(b"\n") => break,
            Err(_) => return Ok(SourceProof::Unavailable),
        };
        if !search::transcript_owner_matches(&record, &value) {
            return Ok(SourceProof::Unavailable);
        }
        if let Some((event, _)) = search::provider_event(string(&record, "agent"), &value) {
            let id = string(&event, "message_id");
            if !id.is_empty() {
                replaced.insert(id.to_owned());
            }
        }
    }
    Ok(SourceProof::Extended(record, replaced))
}

#[cfg(test)]
mod tests;
