//! Short-lived directory discovery. Only bounded filename/stamp batches enter
//! the disk queue; provider text and full binding JSON are never retained here.
//! An interrupted iterator is not serialized or treated as a complete catalog.
use super::*;
use std::collections::VecDeque;

const BATCH: usize = 256;
const WORKER_WINDOW: usize = BATCH * 4;
pub(super) const DISCOVERY_BUSY: &str = "Search discovery is already being continued";

// Only this bounded owner retains native directory iterators. A crash drops the
// census and a new owner starts incomplete; no serialized offset proves absence.
pub(super) struct Census {
    stamp: String,
    identity: String,
    changed: bool,
    #[cfg(target_os = "linux")]
    changes: changes::Changes,
    generation: String,
    streams: VecDeque<(&'static str, fs::ReadDir)>,
    pending: Option<(&'static str, PathBuf)>,
    _guard: storage::Guard,
}

pub(crate) struct DiscoveryBudget {
    pub entries: usize,
    pub path_bytes: usize,
    pub deadline: Instant,
}
impl DiscoveryBudget {
    pub fn interactive() -> Self {
        Self {
            entries: 65_536,
            path_bytes: 8 << 20,
            deadline: Instant::now() + Duration::from_millis(500),
        }
    }
}
#[derive(Default, Serialize)]
pub(crate) struct DiscoveryProgress {
    pub entries: usize,
    pub path_bytes: usize,
    pub staged: usize,
    pub complete: bool,
    pub changed: bool,
    /// The iterator reached the end of the same namespaces. A changing
    /// inventory can allow history work, but never proves absence.
    #[serde(skip)]
    pub(super) exhausted: bool,
}

impl Store {
    pub(super) fn catalog_status(&self) -> Result<Value> {
        let exists: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_totals')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Ok(json!({"discovery":"pending","queued_paths":0,"pending_paths":0}));
        }
        let (paths, pending): (u64, u64) = self
            .index
            .connection()
            .query_row(
                "SELECT paths,pending FROM catalog_totals WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let complete: bool = self
            .index
            .connection()
            .query_row(
                "SELECT COALESCE((SELECT value='1' FROM meta WHERE key='catalog_complete'),0)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let fresh = if complete {
            let saved: String = self
                .index
                .connection()
                .query_row(
                    "SELECT value FROM meta WHERE key='catalog_stamp'",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            saved
                == directory_stamp(&roots(
                    self.directory.parent().ok_or("Invalid index directory")?,
                ))?
        } else {
            false
        };
        let current: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='catalog_source_fallback')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let (fallback, unknown, invalid) = if current {
            let fallback: u64 = self
                .index
                .connection()
                .query_row("SELECT fallback FROM catalog_totals WHERE id=1", [], |r| {
                    r.get(0)
                })
                .map_err(|e| e.to_string())?;
            let unknown: bool = self
                .index
                .connection()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM catalog_queue WHERE identity IS NULL LIMIT 1)",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            let invalid: bool = self
                .index
                .connection()
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM catalog_queue WHERE skipped=1 LIMIT 1)",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            (fallback, unknown, invalid)
        } else {
            (paths, paths > 0, false)
        };
        let replay_pending: bool = self.index.connection()
            .query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key IN ('capacity_replay','tail_repair_v1','text_replay_v1')
                AND value<>'done')", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let decoder_pending: bool = self
            .index
            .connection()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM catalog_queue WHERE reader_version<? LIMIT 1)",
                [metadata_cache::VERSION],
                |r| r.get(0),
            )
            .unwrap_or(true);
        let unsupported_native = super::discovery::unsupported_native(
            self.directory.parent().ok_or("Invalid index directory")?,
        );
        let overflow: bool = self
            .index
            .connection()
            .query_row(
                "SELECT COALESCE((SELECT value='1' FROM meta WHERE key='invalidation_overflow'),0)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(
            json!({"replay_pending":replay_pending,"invalidation_overflow":overflow,"discovery":if fresh{"complete"}else if complete{"stale"}else{"incomplete"},"queued_paths":paths,"pending_paths":pending,
            "fallback_sources":fallback,"unknown_metadata":unknown,"decoder_pending":decoder_pending,"invalid_metadata":invalid,"unsupported_native":unsupported_native}),
        )
    }

    fn catalog_schema(&self) -> Result<()> {
        // Schema/migrations are one atomic disk commit. A sequence of implicit
        // DDL commits can spend the whole discovery deadline on Windows before
        // visiting even the first directory entry.
        let tx = self
            .index
            .connection()
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        self.index.connection().execute_batch("CREATE TABLE IF NOT EXISTS catalog_queue(
            id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL,stamp TEXT NOT NULL,seen TEXT NOT NULL,
            done INTEGER NOT NULL CHECK(done IN(0,1)),identity TEXT);
            CREATE INDEX IF NOT EXISTS catalog_pending ON catalog_queue(done,id);
            CREATE INDEX IF NOT EXISTS catalog_seen ON catalog_queue(seen,id);
            CREATE TABLE IF NOT EXISTS catalog_totals(id INTEGER PRIMARY KEY CHECK(id=1),paths INTEGER NOT NULL,pending INTEGER NOT NULL);
            INSERT OR IGNORE INTO catalog_totals(id,paths,pending) VALUES(1,0,0);
            CREATE TRIGGER IF NOT EXISTS catalog_insert AFTER INSERT ON catalog_queue BEGIN
                UPDATE catalog_totals SET paths=paths+1,pending=pending+1-NEW.done WHERE id=1; END;
            CREATE TRIGGER IF NOT EXISTS catalog_update AFTER UPDATE OF done ON catalog_queue BEGIN
                UPDATE catalog_totals SET pending=pending+OLD.done-NEW.done WHERE id=1; END;
            CREATE TRIGGER IF NOT EXISTS catalog_delete AFTER DELETE ON catalog_queue BEGIN
                UPDATE catalog_totals SET paths=paths-1,pending=pending-1+OLD.done WHERE id=1; END;")
            .map_err(|e|e.to_string())?;
        let columns: Vec<String> = self
            .index
            .connection()
            .prepare("PRAGMA table_info(catalog_queue)")
            .map_err(|e| e.to_string())?
            .query_map([], |r| r.get(1))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        for (name, definition) in [
            ("source", "TEXT"),
            ("fallback", "INTEGER NOT NULL DEFAULT 1"),
            ("updated", "REAL NOT NULL DEFAULT 0"),
            ("skipped", "INTEGER NOT NULL DEFAULT 0"),
            ("reader_version", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !columns.iter().any(|column| column == name) {
                self.index
                    .connection()
                    .execute(
                        &format!("ALTER TABLE catalog_queue ADD COLUMN {name} {definition}"),
                        [],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        let counter: bool = self
            .index
            .connection()
            .prepare("PRAGMA table_info(catalog_totals)")
            .map_err(|e| e.to_string())?
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?
            .iter()
            .any(|column| column == "fallback");
        if !counter {
            tx.execute_batch(
                "ALTER TABLE catalog_totals ADD COLUMN fallback INTEGER NOT NULL DEFAULT 0;
                UPDATE catalog_totals SET fallback=paths WHERE id=1",
            )
            .map_err(|e| e.to_string())?;
        }
        // Only unknown headers and references with fallback disabled need
        // these probes. Keep existing full indexes on upgraded databases so
        // opening a large cache never requires a rebuild.
        self.index.connection().execute_batch("CREATE INDEX IF NOT EXISTS catalog_known ON catalog_queue(identity,id) WHERE identity IS NULL;
            CREATE INDEX IF NOT EXISTS catalog_source ON catalog_queue(source,id);
            CREATE INDEX IF NOT EXISTS catalog_source_fallback ON catalog_queue(source,fallback,id) WHERE fallback=0;
            CREATE INDEX IF NOT EXISTS catalog_skipped ON catalog_queue(skipped,id) WHERE skipped=1;
            CREATE TRIGGER IF NOT EXISTS fallback_insert AFTER INSERT ON catalog_queue BEGIN
                UPDATE catalog_totals SET fallback=fallback+NEW.fallback WHERE id=1; END;
            CREATE TRIGGER IF NOT EXISTS fallback_update AFTER UPDATE OF fallback ON catalog_queue BEGIN
                UPDATE catalog_totals SET fallback=fallback+NEW.fallback-OLD.fallback WHERE id=1; END;
            CREATE TRIGGER IF NOT EXISTS fallback_delete AFTER DELETE ON catalog_queue BEGIN
                UPDATE catalog_totals SET fallback=fallback-OLD.fallback WHERE id=1; END;").map_err(|e|e.to_string())?;
        metadata_cache::schema(self.index.connection())?;
        self.index
            .connection()
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS catalog_decoder ON catalog_queue(reader_version,id)",
            )
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// Explicit search discovery counts setup against the caller's deadline.
    pub fn discover(
        &self,
        state: &Path,
        budget: &DiscoveryBudget,
        cancel: &AtomicBool,
    ) -> Result<DiscoveryProgress> {
        self.discover_bounded(
            state,
            budget.entries,
            budget.path_bytes,
            Some(budget.deadline),
            cancel,
        )
    }

    pub(super) fn discover_for_worker(
        &self,
        state: &Path,
        cancel: &AtomicBool,
    ) -> Result<DiscoveryProgress> {
        self.discover_bounded(state, WORKER_WINDOW, 1 << 20, None, cancel)
    }

    fn discover_bounded(
        &self,
        state: &Path,
        entries: usize,
        path_bytes: usize,
        deadline: Option<Instant>,
        cancel: &AtomicBool,
    ) -> Result<DiscoveryProgress> {
        if entries > 65_536
            || path_bytes > 8 << 20
            || deadline.is_some_and(|end| end > Instant::now() + Duration::from_secs(2))
        {
            return Err("Invalid catalog discovery budget".into());
        }
        if crate::platform::canonical(state).map_err(|e| e.to_string())?
            != crate::platform::canonical(self.directory.parent().ok_or("Invalid index directory")?)
                .map_err(|e| e.to_string())?
        {
            return Err("Catalog discovery configuration changed".into());
        }
        let mut progress = DiscoveryProgress::default();
        if cancel.load(Ordering::Relaxed)
            || deadline.is_some_and(|end| Instant::now() >= end)
            || entries == 0
        {
            return Ok(progress);
        }
        self.catalog_schema()?;
        // Setup is already committed if this pass expires here. The next pass
        // reuses it instead of repeating the initial schema/migration writes.
        if cancel.load(Ordering::Relaxed) || deadline.is_some_and(|end| Instant::now() >= end) {
            return Ok(progress);
        }
        let roots = roots(state);
        let before = directory_stamp(&roots)?;
        let identity = directory_identity(&roots)?;
        let saved: Option<String> = self
            .index
            .connection()
            .query_row(
                "SELECT value FROM meta WHERE key='catalog_stamp'
                 AND EXISTS(SELECT 1 FROM meta WHERE key='catalog_complete' AND value='1')",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if saved.as_deref() == Some(before.as_str()) {
            progress.complete = true;
            progress.exhausted = true;
            return Ok(progress);
        }
        self.index.catalog_ready(false).map_err(|e| e.to_string())?;
        self.index
            .connection()
            .execute(
                "INSERT OR REPLACE INTO meta VALUES('catalog_complete','0')",
                [],
            )
            .map_err(|e| e.to_string())?;
        let mut owned = self.census.borrow_mut();
        if owned
            .as_ref()
            .is_none_or(|census| census.identity != identity)
        {
            *owned = None;
            #[cfg(target_os = "linux")]
            let changes = changes::Changes::new().map_err(|e| e.to_string())?;
            let mut streams = VecDeque::new();
            for (kind, path) in &roots {
                match fs::read_dir(path) {
                    Ok(stream) => {
                        // Arm all roots before reading the first entry. Failure
                        // leaves the catalog incomplete and safe from pruning.
                        #[cfg(target_os = "linux")]
                        changes.watch(path).map_err(|e| e.to_string())?;
                        streams.push_back((*kind, stream));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(_) => return Err("Search catalog directory is unreadable".into()),
                }
            }
            use fs2::FileExt;
            let directory =
                super::super::repositories::directory::Directory::open(&self.directory)?;
            let file = directory.open_private_lock("discovery.lock")?;
            if let Err(error) = file.try_lock_exclusive() {
                return Err(if crate::platform::lock_contended(&error) {
                    DISCOVERY_BUSY.to_owned()
                } else {
                    error.to_string()
                });
            }
            // Only start a new Activity baseline if every existing path
            // still requires fresh search. Rediscovering unchanged archives
            // after a presence update does not ingest their late events.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            self.index
                .connection()
                .execute(
                    "INSERT OR REPLACE INTO meta
                     SELECT 'catalog_activity',? FROM catalog_totals WHERE id=1 AND paths=fallback",
                    [activity_stamp(state).unwrap_or_default()],
                )
                .map_err(|e| e.to_string())?;
            *owned = Some(Census {
                stamp: before.clone(),
                identity,
                changed: false,
                #[cfg(target_os = "linux")]
                changes,
                generation: uuid::Uuid::new_v4().to_string(),
                streams,
                pending: None,
                _guard: storage::Guard::held(file),
            });
        }
        let census = owned.as_mut().expect("census was initialized");
        census.changed |= census.stamp != before;
        let generation = census.generation.clone();
        let worker = deadline.is_none();
        let mut batch = Vec::with_capacity(if worker { WORKER_WINDOW } else { BATCH });
        let mut exhausted = true;
        // SQLite commits and Windows path checks can spend the entire slice.
        // A retained worker budgets enumeration after setup so its cursor advances.
        let scan_until = deadline.unwrap_or_else(|| Instant::now() + Duration::from_millis(25));
        loop {
            if cancel.load(Ordering::Relaxed)
                || Instant::now() >= scan_until
                || progress.entries >= entries
                || batch.len() >= WORKER_WINDOW
            {
                exhausted = false;
                break;
            }
            let (kind, path) = if let Some(pending) = census.pending.take() {
                pending
            } else {
                let Some((kind, stream)) = census.streams.front_mut() else {
                    break;
                };
                let Some(entry) = stream.next() else {
                    census.streams.pop_front();
                    continue;
                };
                progress.entries += 1;
                let entry = entry.map_err(|_| "Search catalog entry is unreadable")?;
                let path = entry.path();
                if !candidate(state, &path, kind) {
                    continue;
                }
                match entry.file_type() {
                    Ok(kind) if kind.is_file() => (),
                    Ok(_) => continue,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        census.changed = true;
                        continue;
                    }
                    Err(e) => return Err(e.to_string()),
                }
                (*kind, path)
            };
            let Some(path_text) = path.to_str() else {
                return Err("Search catalog path is not UTF-8".into());
            };
            if path_text.len() > 16 << 10 {
                return Err("Search catalog path exceeds its limit".into());
            }
            if progress.path_bytes + path_text.len() > path_bytes {
                census.pending = Some((kind, path));
                exhausted = false;
                break;
            }
            // A buffered directory entry or a deferred path can outlive
            // the name. Keep scanning, but never prune from this generation.
            let (identity, metadata) = match crate::platform::FileIdentity::at(&path) {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    census.changed = true;
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            if !metadata.is_file() {
                return Err("Search catalog entry changed kind".into());
            }
            let stamp = format!(
                "{}:{}:{}:{}:{}",
                identity.device,
                identity.inode,
                metadata.len(),
                identity.modified,
                identity.modified_nanos
            );
            progress.path_bytes += path_text.len();
            batch.push((path_text.to_owned(), kind, stamp));
            if !worker && batch.len() == BATCH {
                self.stage(&batch, &generation)?;
                progress.staged += batch.len();
                batch.clear();
            }
        }
        // Neighboring paths share index pages during staging and subsequent
        // header preparation. Sort only this bounded window, never a directory.
        // Commit every enumerated entry before yielding the retained iterator.
        if worker {
            batch.sort_by(|a, b| a.0.cmp(&b.0));
        }
        for chunk in batch.chunks(BATCH) {
            self.stage(chunk, &generation)?;
            progress.staged += chunk.len();
        }
        let after = directory_stamp(&roots)?;
        let same_namespace = directory_identity(&roots)? == census.identity;
        census.changed |= before != after;
        #[cfg(target_os = "linux")]
        {
            census.changed |= census.changes.changed();
        }
        progress.changed = census.changed || !same_namespace;
        progress.exhausted = exhausted && same_namespace;
        progress.complete = exhausted && !progress.changed;
        if progress.complete {
            let tx = self
                .index
                .connection()
                .unchecked_transaction()
                .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES('catalog_stamp',?)",
                [after],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES('catalog_complete','1')",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES('catalog_generation',?)",
                [generation],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        if exhausted || !same_namespace {
            *owned = None;
        }
        // Even complete discovery leaves coverage incomplete until the queued
        // sources and their public histories have actually been consumed.
        Ok(progress)
    }

    fn stage(&self, batch: &[(String, &str, String)], generation: &str) -> Result<()> {
        let tx = self
            .index
            .connection()
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        {
            // Listing a column in UPDATE runs its triggers and maintains its
            // indexes even if a CASE ultimately assigns the previous value.
            // Only touch the census marker for an unchanged file.
            let mut visit = tx
                .prepare_cached("UPDATE catalog_queue SET seen=? WHERE path=? AND stamp=?")
                .map_err(|e| e.to_string())?;
            let mut stage = tx
                .prepare_cached(
                    "INSERT INTO catalog_queue(path,kind,stamp,seen,done) VALUES(?,?,?,?,0)
                 ON CONFLICT(path) DO UPDATE SET done=0,identity=NULL,source=NULL,
                    fallback=1,skipped=0,reader_version=0,stamp=excluded.stamp,seen=excluded.seen",
                )
                .map_err(|e| e.to_string())?;
            for (path, kind, stamp) in batch {
                if visit
                    .execute(params![generation, path, stamp])
                    .map_err(|e| e.to_string())?
                    == 0
                {
                    stage
                        .execute(params![path, kind, stamp, generation])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
}

fn roots(state: &Path) -> [(&'static str, PathBuf); 6] {
    [
        ("binding", state.to_owned()),
        ("binding", state.join("bindings")),
        // The ID layout (zerus-ucck P3a).
        ("binding", state.join("sessions")),
        ("archive", state.join("archives")),
        ("native", state.join("dsh/bindings")),
        ("native", state.join("dsh/sessions")),
    ]
}
fn candidate(state: &Path, path: &Path, kind: &str) -> bool {
    if path.extension().is_none_or(|v| v != "json") {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else {
        return false;
    };
    if kind == "archive" {
        uuid::Uuid::parse_str(stem).is_ok()
    } else if path.parent().is_some_and(|parent| {
        parent == state.join("sessions") || parent == state.join("dsh/sessions")
    }) {
        super::super::session_id::canonical(stem)
    } else if kind == "native" {
        true // Legacy provider bindings may use their native identifier.
    } else {
        stem.len() == 64
            && stem
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }
}
pub(super) fn discovery_current(state: &Path, db: &Connection) -> bool {
    let saved: Option<String> = db
        .query_row(
            "SELECT value FROM meta WHERE key='catalog_stamp'",
            [],
            |r| r.get(0),
        )
        .ok();
    saved.is_some_and(|saved| directory_stamp(&roots(state)).is_ok_and(|current| current == saved))
}

fn directory_identity(roots: &[(&str, PathBuf)]) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(b"search-namespaces-v1");
    for (kind, path) in roots {
        hash.update(kind);
        hash.update(path.to_string_lossy().as_bytes());
        match crate::platform::FileIdentity::at(path) {
            Ok((id, meta)) if meta.is_dir() => hash.update(format!("{}:{}", id.device, id.inode)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => hash.update(b"absent"),
            _ => return Err("Search catalog namespace is unreadable or changed kind".into()),
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn directory_stamp(roots: &[(&str, PathBuf)]) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(b"search-census-v2");
    for (kind, path) in roots {
        hash.update(kind);
        hash.update(path.to_string_lossy().as_bytes());
        match crate::platform::FileIdentity::at(path) {
            Ok((id, meta)) if meta.is_dir() => {
                hash.update(format!(
                    "{}:{}:{}:{}",
                    id.device, id.inode, id.modified, id.modified_nanos
                ));
                // Strengthen the cached stamp between walks. A live walk
                // also observes renames that preserve all these fields.
                #[cfg(target_os = "linux")]
                {
                    use std::os::unix::fs::MetadataExt;
                    hash.update(meta.len().to_le_bytes());
                    hash.update(meta.ctime().to_le_bytes());
                    hash.update(meta.ctime_nsec().to_le_bytes());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => hash.update(b"absent"),
            _ => return Err("Search catalog root is unreadable or changed kind".into()),
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

// A late Activity commit can extend an archived conversation without
// changing any binding or directory. Keep it separate from discovery.
// Never open a second file descriptor on a live SQLite database.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn activity_stamp(state: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let mut stamp = String::new();
    for file in ["events.sqlite3", "events.sqlite3-wal"] {
        match fs::symlink_metadata(state.join(file)) {
            Ok(m) if m.is_file() => stamp.push_str(&format!(
                "{},{},{},{},{},{},{};",
                m.dev(),
                m.ino(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec()
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => stamp.push('-'),
            _ => return None,
        }
    }
    Some(stamp)
}

// Only an otherwise complete page may omit the bounded fresh search.
// Older catalogs and failed observations must keep that fallback.
pub(super) fn activity_unchanged(state: &Path, db: &Connection) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let Some(stamp) = activity_stamp(state) else {
            return false;
        };
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='catalog_activity' AND value=?)",
            [stamp],
            |r| r.get(0),
        )
        .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (state, db);
        true
    }
}

#[cfg(target_os = "linux")]
mod changes;
mod queue;
#[cfg(test)]
mod tests;
