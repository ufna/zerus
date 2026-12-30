//! Bounded public-history ingestion and freshly verified display-only queries.
//! A search requests a finite private catch-up helper; exact source versions,
//! persistent cursors and incomplete coverage survive independently of the UI.
use super::*;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zerus_content_search::{
    consumer::{Allowance, Delivery},
    Index, Message, Target, DEFAULT_FILE_BYTES,
};
#[cfg(test)]
use zerus_content_search::{consumer::{part_window, PART_BYTES}, Role, DOCUMENT_BYTES};
mod activity;
mod catalog;
mod discovery;
mod metadata;
mod metadata_cache;
mod worker;
mod query;
mod wire;
pub(crate) use catalog::{DiscoveryBudget, DiscoveryProgress};
pub(super) use discovery::{legacy_sources, target_sources};
pub(super) use metadata_cache::stamp as scan_stamp;
pub(super) use query::read as indexed;
pub(super) use worker::request as request_worker;
pub(super) use worker::run as run_worker;
pub(super) use worker::wait_small;

const ABI: &str = "content-search-index-v1";
const INPUT_BYTES: usize = 64 << 10;
const RECORD_BYTES: usize = 1 << 20;
const READ_BYTES: usize = 2 << 20;

// Keep the original small-disk budget. Allow one additional GiB per
// 16 GiB free, with room for SQLite's rollback journal. A later drop in
// free space must never strand an existing database above its page limit.
fn storage_budget(free: u64, current: u64) -> u64 {
    let tiers = (free / (16 << 30)).min(3);
    (DEFAULT_FILE_BYTES * (1 + tiers))
        .max(current)
        .min(zerus_content_search::MAX_FILE_BYTES)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub(super) name: String,
    pub(super) run_id: String,
    pub(super) conversation_id: String,
    #[serde(default)]
    pub(super) archive_id: String,
}
impl Identity {
    fn target(&self) -> Target {
        Target {
            name: self.name.clone(),
            run_id: self.run_id.clone(),
            conversation_id: self.conversation_id.clone(),
            archive_id: self.archive_id.clone(),
            agent: "unknown".into(),
            cwd: String::new(),
            archived_at: 0.0,
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    abi: String,
    targets: Vec<Identity>,
}

#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub files: usize,
    pub directory_entries: usize,
    pub records: usize,
    pub bytes: usize,
    pub deadline: Instant,
}
impl Budget {
    pub fn interactive() -> Self {
        Self {
            files: 32,
            directory_entries: 2000,
            records: 128,
            bytes: 4 << 20,
            deadline: Instant::now() + Duration::from_millis(250),
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Next,
    Stop,
}
#[derive(Default, Serialize)]
pub(crate) struct Progress {
    files: usize,
    directory_entries: usize,
    locator_probes: usize,
    records: usize,
    bytes: usize,
    metadata_io: usize,
    targets: usize,
    stopped: bool,
    errors: Vec<String>,
}
impl Progress {
    fn can_read(&self, budget: &Budget, cancel: &AtomicBool) -> bool {
        !cancel.load(Ordering::Relaxed)
            && Instant::now() < budget.deadline
            && self.records < budget.records
            && self.bytes < budget.bytes
    }
    fn available(&self, budget: &Budget, cancel: &AtomicBool) -> bool {
        self.can_read(budget, cancel) && self.files < budget.files
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Cursor {
    stamp: Option<Stamp>,
    wire: Option<wire::Locator>,
    offset: u64,
    seq: i64,
    skipping: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    projection: Option<search::media::Projection>,
    incomplete: bool,
    chunk_version: u8,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    path: PathBuf,
    device: u64,
    inode: u64,
    head_bytes: usize,
    head: String,
    tail: String,
    len: u64,
    modified: i64,
    nanos: i64,
}

pub(crate) struct Store {
    directory: PathBuf,
    index: Index,
    wire_roots: std::collections::BTreeMap<PathBuf, std::sync::Arc<wire::Snapshot>>,
    /// An owned source-step transaction is open (see `begin_step`).
    step: bool,
    /// Advisory position in catalog_source, never a proof of ingestion.
    source_hint: String,
    census: std::cell::RefCell<Option<catalog::Census>>,
}
impl Store {
    pub fn open(directory: &Path) -> Result<Self> {
        private_dir(directory)?;
        if !crate::platform::verify_private(directory, crate::platform::Private::Directory)
            .map_err(|e| e.to_string())?
        {
            return Err("Search index directory must be private and owned by this user".into());
        }
        // SQLite NOFOLLOW rejects symlinks in every path component, including
        // macOS's ordinary /var -> /private/var parent. Resolve the verified
        // directory only; keep refusing a symlink at the database itself.
        let canonical = crate::platform::canonical(directory).map_err(|e| e.to_string())?;
        // The canonical folder is the one used from here: check it as well, so
        // an ancestor changed after the first check never selects another one.
        if !crate::platform::verify_private(&canonical, crate::platform::Private::Directory)
            .map_err(|e| e.to_string())?
        {
            return Err("Search index directory must be private and owned by this user".into());
        }
        let path = canonical.join("index.sqlite3");
        // A copied/restored database or auxiliary file must not become a new
        // public copy of message text, even if its parent is currently private.
        for name in [
            "index.sqlite3",
            "index.sqlite3-journal",
            "index.sqlite3-wal",
            "index.sqlite3-shm",
        ] {
            match crate::platform::verify_private(
                &directory.join(name),
                crate::platform::Private::File,
            ) {
                Ok(true) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => {
                    return Err(
                        "Search index files must be private single-link regular files".into(),
                    )
                }
            }
        }
        // Never close a raw descriptor of the live index on Unix: it would drop
        // the SQLite locks of every connection this process has open on it
        // (zerus-iiee). Create it owner-only if missing, check it by path, and
        // bind the connection to the checked file.
        #[cfg(unix)]
        let identity = {
            crate::sqlite_file::create(&path).map_err(|e| e.to_string())?;
            crate::sqlite_file::private(&path)
                .map_err(|_| "Search index file is not private".to_string())?
        };
        #[cfg(not(unix))]
        {
            let file = crate::platform::no_follow(crate::platform::private_open(
                fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true),
            ))
            .open(&path)
            .map_err(|e| e.to_string())?;
            if !crate::platform::verify_private_file(&file).map_err(|e| e.to_string())? {
                return Err("Search index file is not private".into());
            }
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let db = Connection::open_with_flags(&path, flags).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        crate::sqlite_file::bind_private(&db, &path, identity).map_err(|e| e.to_string())?;
        let current = path.metadata().map_err(|e| e.to_string())?.len();
        let cap = storage_budget(fs2::available_space(&canonical).unwrap_or(0), current);
        let index = Index::new(db, cap).map_err(|e| e.to_string())?;
        let parent = crate::platform::canonical(directory.parent().ok_or("Invalid index path")?)
            .map_err(|e| e.to_string())?;
        let legacy = format!("{:x}", Sha256::digest(parent.to_string_lossy().as_bytes()));
        // Readers predating FTS would otherwise silently miss migrated rows.
        // Fence them with the existing directory binding before moving any.
        let configuration = format!("fts5:{legacy}");
        let saved = zerus_content_search::metadata(index.connection(), "configuration", || {
            Ok(configuration.clone())
        }).map_err(|e| e.to_string())?;
        if saved == legacy {
            let tx = index.connection().unchecked_transaction().map_err(|e| e.to_string())?;
            if tx.execute("UPDATE meta SET value=? WHERE key='configuration' AND value=?",
                (&configuration, &legacy)).map_err(|e| e.to_string())? == 1 {
                // A compact index can recover histories displaced at the old
                // limit. Re-arm exactly once, with the same source checks.
                tx.execute("UPDATE meta SET value='' WHERE key='capacity_replay'
                    AND EXISTS(SELECT 1 FROM totals WHERE id=1 AND evicted=1)", [])
                    .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        } else if saved != configuration {
            return Err(
                "Search index belongs to another state directory; dispose and rebuild it".into(),
            );
        }
        index.connection().execute_batch("CREATE TABLE IF NOT EXISTS input_cursors(source TEXT PRIMARY KEY,cursor TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS activity_heads(source TEXT PRIMARY KEY,seq INTEGER NOT NULL,scope TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS purge_queue(source TEXT PRIMARY KEY)").map_err(|e|e.to_string())?;
        zerus_content_search::metadata(index.connection(), "capacity_replay", || {
            index.connection().query_row(
                "SELECT CASE WHEN evicted=1 THEN '' ELSE 'done' END FROM totals WHERE id=1",
                [], |r| r.get(0),
            )
        }).map_err(|e| e.to_string())?;
        let db = index.connection();
        // Existing databases may have stopped mid-record. Mark a bounded
        // repair once. Only an old eviction warrants replaying whole inputs.
        zerus_content_search::metadata(db, "tail_repair_v1", || {
            db.query_row("SELECT CASE WHEN EXISTS(SELECT 1 FROM input_cursors)
                THEN '' ELSE 'done' END", [], |r| r.get(0))
        }).map_err(|e| e.to_string())?;
        zerus_content_search::metadata(db, "text_replay_v1", || {
            db.query_row("SELECT CASE WHEN EXISTS(SELECT 1 FROM input_cursors)
                THEN '' ELSE 'done' END", [], |r| r.get(0))
        }).map_err(|e| e.to_string())?;
        // Keep status reads independent of catalog size. Older readers still
        // get the original aggregate unavailable_sources count.
        db.execute_batch("CREATE TABLE IF NOT EXISTS search_issues(
                source TEXT PRIMARY KEY, reason TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS search_issue_totals(reason TEXT PRIMARY KEY, total INTEGER NOT NULL);
            CREATE TRIGGER IF NOT EXISTS search_issue_add AFTER INSERT ON search_issues BEGIN
                INSERT INTO search_issue_totals VALUES(NEW.reason,1)
                ON CONFLICT(reason) DO UPDATE SET total=total+1; END;
            CREATE TRIGGER IF NOT EXISTS search_issue_remove AFTER DELETE ON search_issues BEGIN
                UPDATE search_issue_totals SET total=total-1 WHERE reason=OLD.reason; END;
            CREATE TRIGGER IF NOT EXISTS search_issue_clear AFTER UPDATE OF active,unavailable ON sources
                WHEN OLD.unavailable=1 AND (NEW.active=0 OR NEW.unavailable=0) BEGIN
                DELETE FROM search_issues WHERE source=OLD.id; END;")
            .map_err(|e| e.to_string())?;
        if cap >= 2 * DEFAULT_FILE_BYTES && zerus_content_search::metadata(db, "growth_v1", || {
            Ok("pending".to_owned())
        }).map_err(|e| e.to_string())? == "pending" {
            let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
            if tx.execute("UPDATE meta SET value='done' WHERE key='growth_v1' AND value='pending'", [])
                .map_err(|e| e.to_string())? == 1
            {
                tx.execute("UPDATE meta SET value='' WHERE key='capacity_replay' AND value='done'
                    AND EXISTS(SELECT 1 FROM totals WHERE id=1 AND evicted=1)", [])
                    .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        index.finish_schema().map_err(|e| e.to_string())?;
        Ok(Self {
            directory: directory.to_owned(),
            index,
            wire_roots: Default::default(),
            step: false,
            source_hint: String::new(),
            census: Default::default(),
        })
    }

    fn verify_step_state(&self, state: &Path) -> Result<()> {
        if crate::platform::canonical(state).map_err(|e| e.to_string())?
            != crate::platform::canonical(self.directory.parent().ok_or("Invalid index path")?)
                .map_err(|e| e.to_string())?
        {
            return Err("Search-index step configuration changed".into());
        }
        Ok(())
    }

    /// Pure bounded-work entry point for a later G1 owner. No work is scheduled
    /// after return; cancelled jobs leave their committed input cursors intact.
    pub fn step(
        &mut self,
        state: &Path,
        targets: &[Identity],
        budget: &Budget,
        cancel: &AtomicBool,
    ) -> Result<Progress> {
        if targets.len() > 16
            || budget.files > 256
            || budget.directory_entries > 2000
            || budget.records > 512
            || budget.bytes > 8 << 20
            || budget.deadline > Instant::now() + Duration::from_secs(2)
        {
            return Err("Invalid search-index step budget".into());
        }
        self.verify_step_state(state)?;
        self.wire_roots.clear();
        let mut progress = Progress::default();
        if !progress.available(budget, cancel) {
            progress.stopped = true;
            return Ok(progress);
        }
        self.cleanup()?;
        let mut reader = metadata::Reader::cached(state);
        self.sweep(state, budget, &mut progress, cancel, &mut reader)?;
        for identity in targets {
            let target = identity.target();
            let key = target.key().map_err(|e| e.to_string())?;
            if !progress.available(budget, cancel) {
                progress.stopped = true;
                break;
            }
            let owned = self.begin_step()?;
            let flow =
                self.step_identity(state, identity, &key, budget, cancel, &mut reader, &mut progress);
            let ended = self.end_step(owned);
            let flow = flow?;
            ended?;
            if flow == Flow::Stop {
                break;
            }
        }
        progress.stopped |= !progress.available(budget, cancel);
        Ok(progress)
    }

    /// One identity's source step; `Stop` ends this bounded call.
    #[allow(clippy::too_many_arguments)]
    fn step_identity(
        &mut self,
        state: &Path,
        identity: &Identity,
        key: &str,
        budget: &Budget,
        cancel: &AtomicBool,
        reader: &mut metadata::Reader,
        progress: &mut Progress,
    ) -> Result<Flow> {
        let key = key.to_owned();
        let record = match binding(state, identity, progress, budget, reader, 0) {
            Ok(metadata::Record::Ready(record)) => record,
            Ok(metadata::Record::Deferred | metadata::Record::OverBudget) => {
                progress.stopped = true;
                return Ok(Flow::Stop);
            }
            Err(_) => {
                self.retire(&key)?;
                progress
                    .errors
                    .push("Source missing, replaced or unreadable; index entry retired".into());
                return Ok(Flow::Next);
            }
        };
        let target = record_target(&record);
        if let Err(error) = self.index.register(&target) {
            progress.errors.push(error.to_string());
            return Ok(Flow::Next);
        }
        let encoded: Option<String> = self
            .index
            .connection()
            .query_row(
                "SELECT cursor FROM input_cursors WHERE source=?",
                [&key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut cursor: Cursor = match encoded {
            Some(encoded) => serde_json::from_str(&encoded)
                .map_err(|_| "Invalid source cursor; dispose and rebuild the search index")?,
            None => Cursor::default(),
        };
        // Old capped writers advanced past oversized public messages. Rewind
        // only after transcript identity verification (or when none was saved).
        if cursor.chunk_version == 0 && !cursor.incomplete {
            cursor.chunk_version = 1;
        }
        let before = cursor.clone();
        let mut unavailable = false;
        let mut missing = false;
        let result = self.transcript(&record, &key, &mut cursor, budget, progress, cancel);
        let complete = match result {
            Ok(complete) => complete,
            Err(error) => {
                cursor = before;
                missing = matches!(error.as_str(), "Transcript file missing" | "Exact Kimi wire history unavailable");
                unavailable = true;
                progress.errors.push(error.chars().take(160).collect());
                false
            }
        };
        let active: bool = self
            .index
            .connection()
            .query_row("SELECT active FROM sources WHERE id=?", [&key], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        if !active {
            progress.targets += 1;
            return Ok(Flow::Next);
        }
        if cursor.chunk_version == 0 && cursor.stamp.is_none() {
            cursor.seq = 0;
            cursor.incomplete = false;
            cursor.chunk_version = 1;
        }
        // A missing or unsupported provider never hides its recorded journal.
        let journal_complete =
            match self.journal(&record, &key, &mut cursor, budget, progress, cancel) {
                Ok(complete) => complete,
                Err(error) if cancel.load(Ordering::Relaxed) || Instant::now() >= budget.deadline
                    || matches!(error, activity_pages::ReadError::Paused | activity_pages::ReadError::Revoked) => {
                    // A contended or expired page stays queued at its input position.
                    progress.stopped = true;
                    false
                }
                Err(_) => {
                    progress.errors.push("Activity page unavailable; cursor retained".into());
                    unavailable = true;
                    false
                }
            };
        let mut snapshots_complete = true;
        for (field, kind, role, time) in [
            ("prompt", "UserPromptSubmit", "user", "turn_started"),
            ("last_message", "AgentMessage", "assistant", "last_event_at"),
        ] {
            if !progress.can_read(budget, cancel) {
                snapshots_complete = false;
                break;
            }
            let text = if field == "prompt" {
                journal::user_prompt(&record).as_str().unwrap_or("")
            } else {
                journal::last_message(&record)
            };
            if !text.is_empty() {
                let event =
                    json!({"type":kind,"source":"snapshot","at":record[time],"detail":text});
                match self.put(&key, event, role, budget, progress, cancel) {
                    Ok(Flow::Next) => (),
                    Ok(Flow::Stop) => snapshots_complete = false,
                    Err(_) => {
                        unavailable = true;
                        snapshots_complete = false;
                    }
                }
            }
        }
        // Never record a cursor past rows that SQLite rolled back.
        self.step_open()?;
        self.index
            .connection()
            .execute(
                "INSERT INTO input_cursors VALUES(?,?) ON CONFLICT(source)
                 DO UPDATE SET cursor=excluded.cursor WHERE input_cursors.cursor<>excluded.cursor",
                params![
                    key,
                    serde_json::to_string(&cursor).map_err(|e| e.to_string())?
                ],
            )
            .map_err(|e| e.to_string())?;
        let partial = complete && journal_complete && cursor.incomplete;
        self.index.source_progress(
            &key,
            complete && journal_complete && snapshots_complete && !cursor.incomplete,
            // A skipped record limits coverage, but its unread suffix still
            // belongs in the worker queue until the transcript reaches EOF.
            unavailable || partial,
        ).map_err(|e| e.to_string())?;
        if unavailable || partial {
            let reason = if missing { "missing" } else if unavailable { "unreadable" } else { "partial" };
            let db = self.index.connection();
            db.execute("DELETE FROM search_issues WHERE source=? AND reason<>?", (&key, reason))
                .map_err(|e| e.to_string())?;
            db.execute("INSERT OR IGNORE INTO search_issues VALUES(?,?)", (&key, reason))
                .map_err(|e| e.to_string())?;
        }
        progress.targets += 1;
        Ok(Flow::Next)
    }

    /// A source step commits once: its index rows, input cursor, progress and
    /// queue completion become durable together. Each journaled commit flushes
    /// the disk several times, and a small session used to take about fourteen,
    /// more than a slow Windows disk fits into an interactive budget. A step
    /// begun inside an open one joins it. IMMEDIATE takes the write lock first,
    /// so a concurrent writer waits for the busy timeout instead of deadlocking.
    fn begin_step(&mut self) -> Result<bool> {
        if self.step {
            self.step_open()?;
            return Ok(false);
        }
        self.index
            .connection()
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| e.to_string())?;
        self.step = true;
        Ok(true)
    }

    /// SQLite can cancel a whole transaction after SQLITE_FULL, IOERR or NOMEM;
    /// later statements would then commit one by one. A step must not record
    /// its cursor or completion after that: the next step redoes it instead.
    fn step_open(&self) -> Result<()> {
        if self.step && self.index.connection().is_autocommit() {
            return Err("Search-index step was rolled back; a later step retries it".into());
        }
        Ok(())
    }

    /// Commit the step even when it returned an error, as the former
    /// per-statement commits kept everything written before the error. A
    /// failed commit rolls the whole step back.
    fn end_step(&mut self, owned: bool) -> Result<()> {
        if !owned {
            return Ok(());
        }
        let cancelled = self.step_open();
        self.step = false;
        cancelled?;
        let connection = self.index.connection();
        if let Err(error) = connection.execute_batch("COMMIT") {
            let _ = connection.execute_batch("ROLLBACK");
            return Err(error.to_string());
        }
        Ok(())
    }

    fn put(
        &mut self,
        key: &str,
        event: Value,
        role: &str,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> Result<Flow> {
        let Some(message) = activity_pages::message(key, event, role) else {
            progress.records += 1;
            return Ok(Flow::Next);
        };
        self.deliver(key, message, budget, progress, cancel)
    }

    fn deliver(
        &mut self,
        key: &str,
        message: Message,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> Result<Flow> {
        // A provider or journal read may have recovered from a failed insert.
        // Never start a later delivery in autocommit after SQLite cancelled
        // the transaction that owned this source and its cursor.
        self.step_open()?;
        let mut allowance = Allowance::new(
            budget.records.saturating_sub(progress.records),
            budget.deadline,
            cancel,
        );
        let delivery = self.index.consume(key, message, &mut allowance);
        progress.records += allowance.used();
        match delivery {
            Ok(Delivery::Complete) => Ok(Flow::Next),
            Ok(Delivery::Paused) => Ok(Flow::Stop),
            Err(error) => {
                // A failed part keeps its source/input cursor. Eviction is
                // separately bounded and invalidates affected part receipts.
                if matches!(error.downcast_ref::<rusqlite::Error>(),Some(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DiskFull)
                {
                    let _ = self.index.evict();
                }
                Err(error.to_string())
            }
        }
    }

    fn transcript(
        &mut self,
        record: &Value,
        key: &str,
        cursor: &mut Cursor,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        if !progress.available(budget, cancel) {
            return Ok(false);
        }
        if record["backend"] == "dsh" {
            return Err(
                "Native history needs legacy search until its indexed adapter is available".into(),
            );
        }
        let path = if record["agent"] == "kimi" {
            let Some((path, locator)) = self.locate_wire(record, budget, progress, cancel)? else {
                return Ok(false);
            };
            cursor.wire = Some(locator);
            path
        } else {
            PathBuf::from(string(record, "transcript"))
        };
        if !path.is_absolute()
            || (record["agent"] != "kimi"
                && !path.file_name().is_some_and(|name| {
                    name.to_string_lossy()
                        .contains(string(record, "conversation_id"))
                }))
        {
            return Err("Exact conversation transcript unavailable".into());
        }
        progress.files += 1;
        let mut file = crate::platform::no_follow(fs::OpenOptions::new().read(true))
            .open(&path)
            .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound {
                "Transcript file missing"
            } else { "Transcript unavailable" })?;
        let (identity, metadata) =
            crate::platform::FileIdentity::with_metadata(&file).map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Transcript is not a regular file".into());
        }
        let head_bytes = cursor
            .stamp
            .as_ref()
            .map(|s| s.head_bytes)
            .unwrap_or(metadata.len().min(256) as usize);
        let head = sample(&mut file, 0, head_bytes, progress, budget)?;
        let tail = sample(
            &mut file,
            cursor.offset.saturating_sub(256),
            cursor.offset.min(256) as usize,
            progress,
            budget,
        )?;
        if cursor.stamp.as_ref().is_some_and(|s| {
            s.path != path
                || s.device != identity.device
                || s.inode != identity.inode
                || cursor.offset > metadata.len()
                || s.head != head
                || s.tail != tail
                || (s.len == metadata.len()
                    && (s.modified != identity.modified || s.nanos != identity.modified_nanos))
        }) {
            self.retire(key)?;
            return Err(
                "Transcript changed identity; index source retired, use legacy search".into(),
            );
        }
        if cursor.chunk_version == 0 {
            // The old cursor's file/head/tail were checked above before any
            // rewind. Replaced input never acquires a fresh identity here.
            cursor.offset = 0;
            cursor.seq = 0;
            cursor.skipping = false;
            cursor.projection = None;
            cursor.incomplete = false;
            cursor.chunk_version = 1;
        }
        file.seek(SeekFrom::Start(cursor.offset))
            .map_err(|e| e.to_string())?;
        // Reserve the final fingerprint read before committing an input cursor.
        // The last block of a projected row also needs the retained spans
        // reread from this same verified file. Reserve that bounded I/O now.
        let continuing = cursor.projection.is_some();
        let limit = if continuing { READ_BYTES / 2 } else { READ_BYTES };
        let count = limit.min(budget.bytes.saturating_sub(progress.bytes + 256));
        if count == 0 {
            return Ok(false);
        }
        // Most slices reach their record limit well before 2 MiB. Read ahead
        // one small buffer, charging even prefetched bytes to the I/O budget.
        // Only a consumed line advances the durable cursor.
        let initial = progress.bytes;
        // Do not chase live appends while decoding earlier rows.
        let count = (count as u64).min(metadata.len().saturating_sub(cursor.offset));
        let mut input = BufReader::with_capacity(32 << 10, (&mut file).take(count));
        let mut line = Vec::new();
        while !cancel.load(Ordering::Relaxed)
            && Instant::now() < budget.deadline
            && progress.records < budget.records
        {
            line.clear();
            let read = input.read_until(b'\n', &mut line);
            progress.bytes = initial + (count - input.get_ref().limit()) as usize;
            if read.map_err(|e| e.to_string())? == 0
                || cancel.load(Ordering::Relaxed)
                || Instant::now() >= budget.deadline
            {
                break;
            }
            let last = line.ends_with(b"\n");
            if cursor.skipping {
                if last || line.len() == limit {
                    cursor.skipping = !last;
                    cursor.offset += line.len() as u64;
                }
                if !last { break; }
                continue;
            }
            let raw_len = line.len() as u64;
            if !last || continuing {
                // A short unterminated tail may be a live append. Never
                // decode it, and never persist raw private JSON as a cursor.
                if !last && line.len() != limit { break; }
                let mut projection = cursor.projection.clone().unwrap_or_default();
                let consumed = projection.push(cursor.offset, &line, last);
                let Some((consumed, size)) = consumed.zip(projection.size()) else {
                    cursor.incomplete = true;
                    cursor.projection = None;
                    cursor.skipping = !last;
                    cursor.offset += raw_len;
                    break;
                };
                if !last {
                    cursor.projection = Some(projection);
                    cursor.offset += consumed as u64;
                    break;
                }
                if size + 256 > budget.bytes.saturating_sub(progress.bytes) { break; }
                // A seek invalidates buffered input. Finish this slice after
                // the row, even if the decoder decides it is not public.
                let source = input.get_mut().get_mut();
                line.clear();
                let mut prev = 0;
                for span in projection.spans() {
                    if span.start < prev || span.end > cursor.offset + raw_len {
                        return Err("Invalid projected history range".into());
                    }
                    // Preserve a boundary so removing an image cannot join
                    // two words or turn a field into a provider control tag.
                    if !line.is_empty() && prev < span.start { line.push(b' '); }
                    let from = line.len();
                    line.resize(from + (span.end - span.start) as usize, 0);
                    source.seek(SeekFrom::Start(span.start))
                        .and_then(|_| source.read_exact(&mut line[from..]))
                        .map_err(|e| e.to_string())?;
                    progress.bytes += line.len() - from;
                    prev = span.end;
                }
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                progress.records += 1;
                cursor.offset += raw_len;
                cursor.projection = None;
                if continuing { break; }
                continue;
            }
            match search::transcript_row(string(record, "agent"), &line) {
                Ok(None) => progress.records += 1,
                Ok(Some(value)) => {
                    if !search::transcript_owner_matches(record, &value) {
                        self.retire(key)?;
                        return Err("Transcript conversation changed; source retired".into());
                    }
                    if let Some((event, role)) =
                        search::provider_event(string(record, "agent"), &value)
                    {
                        if self.put(key, event, role, budget, progress, cancel)? == Flow::Stop {
                            break;
                        }
                    } else {
                        progress.records += 1;
                    }
                }
                Err(_) => {
                    cursor.incomplete = true;
                    progress.records += 1;
                }
            }
            cursor.offset += raw_len;
            cursor.projection = None;
            if continuing { break; }
        }
        let tail = sample(
            &mut file,
            cursor.offset.saturating_sub(256),
            cursor.offset.min(256) as usize,
            progress,
            budget,
        )?;
        cursor.stamp = Some(Stamp {
            path,
            device: identity.device,
            inode: identity.inode,
            head_bytes,
            head,
            tail,
            len: metadata.len(),
            modified: identity.modified,
            nanos: identity.modified_nanos,
        });
        Ok(cursor.offset == metadata.len() && cursor.projection.is_none())
    }

    pub fn status(&self) -> Result<Value> {
        let mut coverage = serde_json::to_value(self.index.status().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let db = self.index.connection();
        for (reason, field) in [("partial", "partial_sources"), ("missing", "missing_sources")] {
            let count: u64 = db.query_row("SELECT total FROM search_issue_totals WHERE reason=?",
                [reason], |row| row.get(0)).optional().map_err(|e| e.to_string())?.unwrap_or(0);
            coverage[field] = json!(count);
        }
        let mut catalog = self.catalog_status()?;
        catalog["fts_migration_pending"] = json!(self.index.migration_pending().map_err(|e| e.to_string())?);
        if catalog["unsupported_native"] == true {
            coverage["state"] = json!("partial");
        }
        Ok(
            json!({"abi":ABI,"coverage":coverage,"disposable":true,"worker":"background_on_demand","catalog":catalog}),
        )
    }

    fn retire(&self, key: &str) -> Result<()> {
        self.index.retire(key).map_err(|e| e.to_string())?;
        self.mark_retired_references(key)?;
        self.index.connection()
            .execute("DELETE FROM activity_heads WHERE source=?", [key])
            .map_err(|e| e.to_string())?;
        self.index
            .connection()
            .execute("DELETE FROM input_cursors WHERE source=?", [key])
            .map_err(|e| e.to_string())?;
        self.index
            .connection()
            .execute("INSERT OR IGNORE INTO purge_queue VALUES(?)", [key])
            .map_err(|e| e.to_string())?;
        self.cleanup()
    }

    fn cleanup(&self) -> Result<()> {
        let key: Option<String> = self
            .index
            .connection()
            .query_row(
                "SELECT source FROM purge_queue ORDER BY source LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(key) = key {
            // A missing source has no payload; otherwise the index enforces a
            // <=32-document secure purge. Keep the queue until its last row.
            let active: Option<bool> = self
                .index
                .connection()
                .query_row("SELECT active FROM sources WHERE id=?", [&key], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(|e| e.to_string())?;
            if active == Some(false) {
                self.index.purge(&key).map_err(|e| e.to_string())?;
            }
            let remains: bool = self
                .index
                .connection()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE source=? LIMIT 1)",
                    [&key],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let parts: bool = self
                .index
                .connection()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='message_parts')",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            let remains = remains
                || (parts
                    && self
                        .index
                        .connection()
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM message_parts WHERE source=?1 LIMIT 1) OR EXISTS(SELECT 1 FROM message_groups WHERE source=?1 LIMIT 1)",
                            [&key],
                            |row| row.get::<_, bool>(0),
                        )
                        .map_err(|e| e.to_string())?);
            if !remains {
                self.index
                    .connection()
                    .execute("DELETE FROM purge_queue WHERE source=?", [&key])
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn sweep(
        &self,
        state: &Path,
        budget: &Budget,
        progress: &mut Progress,
        cancel: &AtomicBool,
        reader: &mut metadata::Reader,
    ) -> Result<()> {
        let last: String = self
            .index
            .connection()
            .query_row(
                "SELECT COALESCE((SELECT value FROM meta WHERE key='source_sweep'),'')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let entries: Vec<(String, String)> = self
            .index
            .connection()
            .prepare("SELECT id,target FROM sources WHERE active=1 AND id>? ORDER BY id LIMIT 4")
            .map_err(|e| e.to_string())?
            .query_map([&last], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        let mut next = if entries.is_empty() {
            String::new()
        } else {
            last
        };
        for (key, target) in entries {
            if !progress.available(budget, cancel) {
                break;
            }
            let target: Target = serde_json::from_str(&target)
                .map_err(|_| "Invalid indexed target; dispose and rebuild the index")?;
            let identity = Identity {
                name: target.name,
                run_id: target.run_id,
                conversation_id: target.conversation_id,
                archive_id: target.archive_id,
            };
            match binding(state, &identity, progress, budget, reader, 0) {
                Ok(metadata::Record::Ready(_)) => (),
                // Keep this source active and revisit it on a later sweep;
                // an expensive record must not fence every following source.
                Ok(metadata::Record::Deferred | metadata::Record::OverBudget) => (),
                Err(_) => self.retire(&key)?,
            }
            next = key;
        }
        self.index
            .connection()
            .execute(
                "INSERT INTO meta VALUES('source_sweep',?) ON CONFLICT(key)
                 DO UPDATE SET value=excluded.value WHERE meta.value<>excluded.value",
                [next],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(super) fn record_target(record: &Value) -> Target {
    Target {
        name: string(record, "name").into(),
        run_id: string(record, "run_id").into(),
        conversation_id: string(record, "conversation_id").into(),
        archive_id: string(record, "archive_id").into(),
        agent: string(record, "agent").into(),
        cwd: string(record, "cwd").into(),
        archived_at: record["archived_at"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .unwrap_or(0.0),
    }
}
/// The record of an ID-layout session (zerus-ucck P3a) whose label has no
/// first holder: the file in `sessions/` with this identity's label and run.
/// The scan reads at most 2,000 files.
#[cfg(all(test, unix))]
pub(super) fn id_layout_path(state: &Path, identity: &Identity, label: &Path) -> Option<PathBuf> {
    let mut progress = Progress::default();
    let mut reader = metadata::Reader::cached(state);
    match locate_id(
        state,
        identity,
        label,
        &mut progress,
        &Budget::interactive(),
        &mut reader,
        0,
    ) {
        Located::Found(path) => Some(path),
        Located::Current(record) if storage::in_id_layout(&record) => Some(
            state
                .join("sessions")
                .join(format!("{}.json", string(&record, "session_id"))),
        ),
        _ => None,
    }
}
enum Located {
    Found(PathBuf),
    Current(Value),
    Missing,
    Deferred,
    OverBudget,
}
fn locate_id(
    state: &Path,
    identity: &Identity,
    label: &Path,
    progress: &mut Progress,
    budget: &Budget,
    reader: &mut metadata::Reader,
    reserve: usize,
) -> Located {
    if progress.files >= budget.files
        || progress.bytes >= budget.bytes
        || Instant::now() >= budget.deadline
    {
        return Located::Deferred;
    }
    if let Some(path) = reader.id_path(state, identity) {
        return Located::Found(path);
    }
    let sessions = state.join("sessions");
    let indexed = super::labels::listed_in(state, &identity.name);
    if let Some(ids) = indexed {
        let mut unknown = false;
        for id in ids {
            if progress.directory_entries >= budget.directory_entries
                || Instant::now() >= budget.deadline
            {
                return Located::Deferred;
            }
            progress.directory_entries += 1;
            let path = sessions.join(format!("{id}.json"));
            match reader.read(&path, progress, budget, reserve) {
                Ok(metadata::Record::Ready(record))
                    if storage::is_id_layout_record(&record, &id)
                        && record["name"] == identity.name
                        && record["run_id"] == identity.run_id
                        && record["conversation_id"] == identity.conversation_id =>
                {
                    return Located::Current(record)
                }
                Ok(metadata::Record::Ready(_)) => (),
                _ => unknown = true,
            }
            if progress.files >= budget.files {
                return Located::Deferred;
            }
        }
        return if unknown {
            Located::Deferred
        } else {
            Located::Missing
        };
    }
    // Prefer an exact legacy binding before a bounded namespace fallback.
    if label.exists() {
        match reader.read(label, progress, budget, reserve) {
            Ok(metadata::Record::Ready(record))
                if record["name"] == identity.name
                    && record["run_id"] == identity.run_id
                    && record["conversation_id"] == identity.conversation_id
                    && !storage::in_id_layout(&record) =>
            {
                return Located::Current(record)
            }
            Ok(metadata::Record::Deferred) => return Located::Deferred,
            Ok(metadata::Record::OverBudget) => return Located::OverBudget,
            _ => (),
        }
    }
    let entries = match fs::read_dir(&sessions) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Located::Missing,
        Err(_) => return Located::Deferred,
    };
    let mut unknown = false;
    for entry in entries {
        if progress.directory_entries >= budget.directory_entries
            || progress.files >= budget.files
            || Instant::now() >= budget.deadline
        {
            return Located::Deferred;
        }
        progress.directory_entries += 1;
        let Ok(entry) = entry else {
            unknown = true;
            continue;
        };
        let path = entry.path();
        let Some(id) = path
            .file_stem()
            .and_then(|v| v.to_str())
            .filter(|id| session_id::canonical(id))
        else {
            continue;
        };
        if path.extension().is_none_or(|v| v != "json") {
            continue;
        }
        match reader.read(&path, progress, budget, reserve) {
            Ok(metadata::Record::Ready(record))
                if storage::is_id_layout_record(&record, id)
                    && record["name"] == identity.name
                    && record["run_id"] == identity.run_id
                    && record["conversation_id"] == identity.conversation_id =>
            {
                return Located::Current(record)
            }
            Ok(metadata::Record::Ready(_)) => (),
            _ => unknown = true,
        }
    }
    if unknown {
        Located::Deferred
    } else {
        Located::Missing
    }
}

fn binding(
    state: &Path,
    identity: &Identity,
    progress: &mut Progress,
    budget: &Budget,
    reader: &mut metadata::Reader,
    reserve: usize,
) -> Result<metadata::Record> {
    let path = if identity.archive_id.is_empty() {
        let basename = format!("{:x}.json", Sha256::digest(identity.name.as_bytes()));
        let label = if state.join("name_routes").join(&basename).exists() {
            state.join("bindings").join(basename)
        } else {
            state.join(basename)
        };
        // A session in the ID layout (zerus-ucck P3a): found by its run, also
        // when the label's own path holds its first holder.
        match locate_id(state, identity, &label, progress, budget, reader, reserve) {
            Located::Found(path) => path,
            Located::Current(record) => return validate_binding(identity, record),
            Located::OverBudget => return Ok(metadata::Record::OverBudget),
            Located::Missing => label,
            Located::Deferred => return Ok(metadata::Record::Deferred),
        }
    } else {
        uuid::Uuid::parse_str(&identity.archive_id).map_err(|_| "Invalid archive identity")?;
        state
            .join("archives")
            .join(format!("{}.json", identity.archive_id))
    };
    let record = match reader.read(&path, progress, budget, reserve)? {
        metadata::Record::Ready(record) => record,
        other => return Ok(other),
    };
    validate_binding(identity, record)
}

fn validate_binding(identity: &Identity, mut record: Value) -> Result<metadata::Record> {
    if !identity.archive_id.is_empty() {
        rename::normalize_archive(&mut record)?;
    }
    if record["version"] != 1
        || record["rename_shadow"] == true
        || record["name"] != identity.name
        || record["run_id"] != identity.run_id
        || record["conversation_id"] != identity.conversation_id
        || string(&record, "archive_id") != identity.archive_id
    {
        return Err("Binding identity changed".into());
    }
    Ok(metadata::Record::Ready(record))
}

fn sample(
    file: &mut fs::File,
    start: u64,
    len: usize,
    progress: &mut Progress,
    budget: &Budget,
) -> Result<String> {
    if len > budget.bytes.saturating_sub(progress.bytes) {
        return Err("Search-index byte budget reached".into());
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    progress.bytes += len;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn dispatch(args: &[String]) -> Option<Result<i32>> {
    let mode = match args {
        [mode]
            if [
                "--index-status",
                "--index-resume",
                "--index-step",
                "--index-discover",
                "--index-catchup",
            ]
            .contains(&mode.as_str()) =>
        {
            mode
        }
        _ => return None,
    };
    Some((|| {
        let directory = root().join("content-search-v1");
        if mode == "--index-status" && !directory.exists() {
            println!(
                "{}",
                json!({"abi":ABI,"coverage":{"state":"cold","file_bytes":0},"progress":{"state":"cold"},"worker":"background_on_demand","disposable":true})
            );
            return Ok(0);
        }
        let mut store = Store::open(&directory)?;
        if mode == "--index-discover" || mode == "--index-catchup" {
            lower_own_priority();
            let progress: DiscoveryProgress = store.discover(
                &root(),
                &DiscoveryBudget::interactive(),
                &AtomicBool::new(false),
            )?;
            let ingestion = if mode == "--index-catchup" {
                if store.index.migrate_page().map_err(|e| e.to_string())? {
                    Some(Default::default())
                } else {
                    Some(store.consume(&root(), &Budget::interactive(), &AtomicBool::new(false))?)
                }
            } else {
                None
            };
            println!(
                "{}",
                json!({"abi":ABI,"discovery":progress,"catchup":ingestion,"status":store.status()?})
            );
            return Ok(0);
        }
        if mode == "--index-step" {
            let mut bytes = Vec::new();
            std::io::stdin()
                .take((INPUT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > INPUT_BYTES {
                return Err("Search-index request exceeds its input budget".into());
            }
            let request: Request =
                serde_json::from_slice(crate::state::without_bom(&bytes)).map_err(|_| "Invalid search-index request")?;
            if request.abi != ABI {
                return Err("Unsupported search-index ABI".into());
            }
            // Only this short CLI process is reprioritized. An eventual G1
            // owner sets priority on its owned worker, not the service actor.
            lower_own_priority();
            let progress = store.step(
                &root(),
                &request.targets,
                &Budget::interactive(),
                &AtomicBool::new(false),
            )?;
            println!(
                "{}",
                json!({"abi":ABI,"progress":progress,"status":store.status()?})
            );
        } else {
            let requested = mode == "--index-resume" && request_worker(&root());
            let mut status = store.status()?;
            status["progress"] = worker::status(&root(), &store, &status, requested)?;
            println!("{status}");
        }
        Ok(0)
    })())
}

fn lower_own_priority() {
    #[cfg(unix)]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn indexed_search_opens_and_discovers_a_windows_fixture() {
        let temp = crate::platform::user_tempdir();
        let state = temp.path().join("state");
        fs::create_dir(&state).unwrap();
        fs::write(state.join(format!("{:064x}.json", 1)), "{}").unwrap();
        let store = Store::open(&state.join("content-search-v1")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut progress = DiscoveryProgress::default();
        for _ in 0..128 {
            let budget = DiscoveryBudget::interactive();
            progress = store
                .discover(&state, &budget, &AtomicBool::new(false))
                .unwrap();
            assert!(Instant::now() < deadline, "fixture discovery timed out");
            assert!(progress.entries <= budget.entries);
            if progress.complete {
                break;
            }
        }
        assert!(progress.complete);
        assert_eq!(progress.staged, 1);
        assert_eq!(store.status().unwrap()["catalog"]["queued_paths"], 1);
    }
}

#[cfg(all(test, unix))]
mod lock_regressions {
    use super::*;
    use crate::sqlite_file::foreign_lock_refused;

    /// zerus-iiee: opening the search index again keeps the SQLite locks of a
    /// connection already open, also after a restart.
    #[test]
    fn opening_the_index_again_keeps_a_live_connection_s_locks() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("state").join("content-search-v1");
        let path = directory.join("index.sqlite3");
        // The second round is a restart: every earlier connection is gone.
        for round in 0..2 {
            let live = Store::open(&directory).unwrap();
            // A new reader must neither compete for nor release the writer's lock.
            live.index.connection().execute_batch("BEGIN IMMEDIATE").unwrap();
            assert!(foreign_lock_refused(&path), "round {round}: the writer holds its lock");
            drop(Store::open(&directory).unwrap());
            assert!(foreign_lock_refused(&path), "round {round}: another open kept the lock");
            live.index.connection().execute_batch("COMMIT").unwrap();
            drop(live);
            assert!(!foreign_lock_refused(&path), "round {round}: the lock went with its connection");
        }
    }
}
