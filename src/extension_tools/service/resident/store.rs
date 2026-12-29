//! Dedicated store: no desktop schema migration. Read at most four records.
//! Recheck the entire persisted image and the exact module inside the write
//! transaction after any external work. No database lock surrounds a guest.
use super::{verified, Entry, Pin, Result, CAPACITY};
use crate::sqlite_file;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) fn path(state: &Path) -> PathBuf {
    state.join("resident-services-v1")
}

pub(super) struct Store {
    db: Connection,
    root: PathBuf,
}

fn private(p: &Path, directory: bool) -> Result<()> {
    let m = p.symlink_metadata().map_err(|_| "store")?;
    // SAFETY: geteuid has no preconditions.
    if m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
        || if directory {
            !m.is_dir()
        } else {
            !m.is_file() || m.nlink() != 1
        }
    {
        return Err("store");
    }
    Ok(())
}

fn connect(root: &Path) -> Result<Store> {
    private(root, true)?;
    let path = root.join("services.sqlite3");
    let expected = sqlite_file::private(&path).map_err(|_| "store")?;
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "store")?;
    sqlite_file::bind_private(&db, &path, expected).map_err(|_| "store")?;
    db.busy_timeout(Duration::from_millis(80))
        .map_err(|_| "store")?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY;",
    )
    .map_err(|_| "store")?;
    Ok(Store {
        db,
        root: root.into(),
    })
}

fn journal(entry: &Entry, review: &super::Review) -> Result<Vec<u8>> {
    match &entry.launch {
        Some(launch) => serde_json::to_vec(&(review, launch)),
        // Bind the selected content and complete delivery without copying a
        // document into the service store. Older journal bytes stay identical.
        None if entry.snapshot().is_some() => serde_json::to_vec(&(
            review,
            (
                &entry.pair,
                entry.reply_launch().ok_or("store")?,
                entry.snapshot(),
            ),
        )),
        None if entry.pair.is_some() => serde_json::to_vec(&(review, &entry.pair)),
        None if entry.grants.reply => {
            serde_json::to_vec(&(review, entry.reply_launch().ok_or("store")?))
        }
        None => serde_json::to_vec(review),
    }
    .map_err(|_| "store")
}

fn encode(entry: &Entry) -> Result<Vec<u8>> {
    entry.validate()?;
    serde_json::to_vec(entry).map_err(|_| "store")
}

// At most one row per accepted journal token. Keep the original value
// private even after another request replaces the visible receipt. A stale
// body cannot consume a comparison twice or replace its authenticated code.
fn record_comparison(db: &Connection, old: &Entry, next: &Entry, token: uuid::Uuid) -> Result<()> {
    use super::compare::Disposition::*;
    let generation = old.pin.generation.to_string();
    let code = next.response.as_ref().ok_or("reply")?.code.get();
    let token = token.to_string();
    let status = |s: &Entry| s.last.as_ref().and_then(|r| r.comparison);
    let n = match (status(old), status(next)) {
        (Some(Waiting), Some(step @ (Held | Skipped))) => {
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS compared_replies(
                token TEXT PRIMARY KEY, generation TEXT NOT NULL, code INTEGER NOT NULL,
                disposition TEXT NOT NULL
            ) STRICT;",
            )
            .map_err(|_| "store")?;
            db.execute(
                "INSERT INTO compared_replies(token,generation,code,disposition) VALUES(?,?,?,?)",
                params![
                    token,
                    generation,
                    code,
                    if step == Held { "held" } else { "skipped" }
                ],
            )
        }
        (Some(Held), Some(step @ (Matched | Changed))) => db.execute(
            "UPDATE compared_replies SET disposition=?
                WHERE token=? AND generation=? AND code=? AND disposition='held'",
            params![
                if step == Matched {
                    "matched"
                } else {
                    "changed"
                },
                token,
                generation,
                code
            ],
        ),
        _ => return Err("reply"),
    }
    .map_err(|_| "store")?;
    if n != 1 {
        return Err("reply");
    }
    Ok(())
}

fn load(db: &Connection, s: &Entry) -> Result<Vec<u8>> {
    let (body, module): (Vec<u8>, Vec<u8>) = db
        .query_row(
            "SELECT body,module FROM services WHERE generation=? AND id=? AND retired=0
        AND length(body)<=32768 AND length(module)<=65536",
            params![s.pin.generation.to_string(), s.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "stale")?;
    if body != encode(s)? {
        return Err("stale");
    }
    verified(&module, &s.sha256)?;
    Ok(module)
}

impl Store {
    /// A fresh, already locked inode for each supervisor lifetime. Process
    /// death releases its lock without requiring any shutdown write. The
    /// file is a liveness hint only and never supplies send authority.
    pub fn publish(&self, epoch: &str) -> Result<File> {
        use std::io::Write;
        let mut staging = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| "store")?;
        staging.as_file().try_lock().map_err(|_| "busy")?;
        staging.write_all(epoch.as_bytes()).map_err(|_| "store")?;
        staging
            .persist(self.root.join("active"))
            .map_err(|_| "store")
    }

    pub fn active(&self) -> Option<String> {
        use std::io::Read;
        let path = self.root.join("active");
        private(&path, false).ok()?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let mut epoch = String::new();
        (&file).take(37).read_to_string(&mut epoch).ok()?;
        (super::uuid(&epoch)
            && matches!(
                file.try_lock_shared(),
                Err(std::fs::TryLockError::WouldBlock)
            ))
        .then_some(epoch)
    }

    pub fn running(&self, s: &Entry) -> bool {
        self.active().as_deref() == Some(s.epoch.as_str())
    }

    pub fn open(root: &Path) -> Result<Option<Self>> {
        if root
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        connect(root).map(Some)
    }

    pub fn install(root: &Path, entry: &Entry, module: &[u8]) -> Result<()> {
        let mut store = match Self::open(root)? {
            Some(db) => db,
            None => {
                // Only expose a complete, closed database. A crash or competing
                // first install cannot publish a partially initialized registry.
                let parent = root.parent().ok_or("store")?;
                let staging = tempfile::Builder::new()
                    .prefix(".resident-")
                    .permissions(std::fs::Permissions::from_mode(0o700))
                    .tempdir_in(parent)
                    .map_err(|_| "store")?;
                let stage = staging.path();
                sqlite_file::create(&stage.join("services.sqlite3")).map_err(|_| "store")?;
                let db = connect(stage)?;
                db.db.execute_batch("BEGIN IMMEDIATE;
                    CREATE TABLE services(
                        generation TEXT PRIMARY KEY,id TEXT NOT NULL,retired INTEGER NOT NULL DEFAULT 0,
                        body BLOB NOT NULL CHECK(length(body)<=32768),
                        module BLOB NOT NULL CHECK(length(module)<=65536)
                    ) STRICT;
                    CREATE UNIQUE INDEX current_id ON services(id) WHERE retired=0;
                    CREATE TABLE journal(
                        token TEXT PRIMARY KEY, generation TEXT NOT NULL, review BLOB NOT NULL CHECK(length(review)<=8192),
                        accepted INTEGER NOT NULL DEFAULT 0
                    ) STRICT;
                    COMMIT;").map_err(|_|"store")?;
                drop(db);
                File::open(stage)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| "store")?;
                sqlite_file::publish(stage, root).map_err(|_| "busy")?;
                let _ = staging.keep();
                connect(root)?
            }
        };
        File::open(root.parent().ok_or("store")?)
            .and_then(|f| f.sync_all())
            .map_err(|_| "store")?;
        let tx = store
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "busy")?;
        let (live, total): (usize, usize) = tx
            .query_row(
                "SELECT COALESCE(SUM(retired=0),0),COUNT(*) FROM services",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| "store")?;
        if live >= CAPACITY || total >= 64 {
            return Err("capacity");
        }
        verified(module, &entry.sha256)?;
        tx.execute(
            "INSERT INTO services(generation,id,body,module) VALUES(?,?,?,?)",
            params![
                entry.pin.generation.to_string(),
                entry.id,
                encode(entry)?,
                module
            ],
        )
        .map_err(|_| "installed")?;
        tx.commit().map_err(|_| "store")
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut query=self.db.prepare("SELECT generation,id,body,length(body) FROM services WHERE retired=0 ORDER BY id LIMIT 5")
            .map_err(|_|"store")?;
        let mut rows = query.query([]).map_err(|_| "store")?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next().map_err(|_| "store")? {
            if entries.len() >= CAPACITY || row.get::<_, usize>(3).map_err(|_| "store")? > 32768 {
                return Err("store");
            }
            let bytes = row
                .get_ref(2)
                .map_err(|_| "store")?
                .as_blob()
                .map_err(|_| "store")?;
            let entry: Entry = serde_json::from_slice(bytes).map_err(|_| "store")?;
            if row.get::<_, String>(0).map_err(|_| "store")? != entry.pin.generation.to_string()
                || row.get::<_, String>(1).map_err(|_| "store")? != entry.id
                || encode(&entry)? != bytes
            {
                return Err("store");
            }
            entries.push(entry);
        }
        Ok(entries)
    }

    pub fn get(&self, pin: &Pin) -> Result<Entry> {
        self.list()?
            .into_iter()
            .find(|e| e.pin == *pin)
            .ok_or("stale")
    }

    pub fn lease(
        &self,
        s: &Entry,
    ) -> Result<std::sync::Arc<zerus_client_core::run::custody::InheritedLock>> {
        let path = self.root.join(format!("{}.lock", s.pin.generation));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|_| "store")?;
        private(&path, false)?;
        zerus_client_core::run::custody::InheritedLock::try_lock(f).map_err(|_| "busy")
    }

    pub fn module(&self, s: &Entry) -> Result<Vec<u8>> {
        load(&self.db, s)
    }

    pub fn retire(&mut self, s: &Entry) -> Result<()> {
        if s.enabled || s.pending.is_some() {
            return Err("enabled");
        }
        let n = self
            .db
            .execute(
                "UPDATE services SET retired=1 WHERE generation=? AND retired=0 AND body=?",
                params![s.pin.generation.to_string(), encode(s)?],
            )
            .map_err(|_| "busy")?;
        if n != 1 {
            return Err("stale");
        }
        Ok(())
    }

    pub fn save(&mut self, old: &Entry, next: &mut Entry) -> Result<()> {
        self.save_checked(old, next, None)
    }

    pub fn save_reply(&mut self, old: &Entry, next: &mut Entry, token: uuid::Uuid) -> Result<()> {
        self.save_checked(old, next, Some(token))
    }

    fn save_checked(
        &mut self,
        old: &Entry,
        next: &mut Entry,
        reply: Option<uuid::Uuid>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "busy")?;
        if next.enabled {
            load(&tx, old)?;
        }
        if let Some(token) = reply {
            // Validate the same accepted bytes again inside the final transaction.
            Self::accepted(&tx, old, token)?;
            if next
                .last
                .as_ref()
                .is_some_and(|last| last.compare.is_some())
            {
                record_comparison(&tx, old, next, token)?;
            }
        }
        if !old.admitted && next.admitted {
            let review = next.review()?;
            let n = tx
                .execute(
                    "INSERT INTO journal(token,generation,review) SELECT ?,?,?
                WHERE (SELECT COUNT(*) FROM journal)<4096",
                    params![
                        review.token.to_string(),
                        old.pin.generation.to_string(),
                        journal(next, &review)?
                    ],
                )
                .map_err(|_| "store")?;
            if n != 1 {
                return Err("capacity");
            }
        }
        next.pin.revision = old.pin.revision.checked_add(1).ok_or("capacity")?;
        let n = tx
            .execute(
                "UPDATE services SET body=? WHERE generation=? AND retired=0 AND body=?",
                params![encode(next)?, old.pin.generation.to_string(), encode(old)?],
            )
            .map_err(|_| "busy")?;
        if n != 1 {
            return Err("stale");
        }
        tx.commit().map_err(|_| "store")
    }

    pub fn accept(&self, entry: &Entry) -> Result<()> {
        let review = entry.review()?;
        let n = self
            .db
            .execute(
                "UPDATE journal SET accepted=1 WHERE token=? AND generation=? AND review=?",
                params![
                    review.token.to_string(),
                    entry.pin.generation.to_string(),
                    journal(entry, &review)?
                ],
            )
            .map_err(|_| "store")?;
        if n != 1 {
            return Err("store");
        }
        Ok(())
    }

    pub fn journal_state(&self, entry: &Entry) -> Result<Option<bool>> {
        let review = entry.review()?;
        self.reservation(&entry.pin, &review, journal(entry, &review)?)
    }

    // The request UUID indexes a single admitted original. Its bytes, ordered
    // observation scope and installation generation all have to agree.
    pub fn accepted_message(&self, entry: &Entry, token: uuid::Uuid) -> Result<String> {
        Self::accepted(&self.db, entry, token)
    }

    fn matched(db: &Connection, entry: &Entry, token: uuid::Uuid) -> Result<String> {
        let response = entry.response.as_ref().ok_or("receipt")?;
        if response.token != token {
            return Err("receipt");
        }
        db.query_row(
            "SELECT 1 FROM compared_replies WHERE token=? AND generation=?
             AND code=? AND disposition='matched'",
            params![
                token.to_string(),
                entry.pin.generation.to_string(),
                response.code.get()
            ],
            |_| Ok(()),
        )
        .map_err(|_| "receipt")?;
        Self::accepted(db, entry, token).map_err(|_| "receipt")
    }

    pub fn matched_message(&self, entry: &Entry, token: uuid::Uuid) -> Result<String> {
        Self::matched(&self.db, entry, token)
    }

    fn check_match(db: &Connection, entry: &Entry, token: uuid::Uuid, prompt: &str) -> Result<()> {
        load(db, entry)?;
        if Self::matched(db, entry, token)? != prompt {
            return Err("receipt");
        }
        Ok(())
    }

    /// One SQLite snapshot after the terminal receipt read. Do not take a
    /// worker lease, reserve a delivery or block revocation for an observer.
    pub fn recheck_match(&self, entry: &Entry, token: uuid::Uuid, prompt: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction().map_err(|_| "busy")?;
        Self::check_match(&tx, entry, token, prompt)?;
        tx.commit().map_err(|_| "store")
    }

    /// Revoke can invalidate an unadmitted generation without taking its
    /// lease. Serialize the single no-replace link with that invalidation.
    /// Staging and both syncs happen outside the transaction.
    pub fn publish_copy(
        &self,
        entry: &Entry,
        token: uuid::Uuid,
        prompt: &str,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)
            .map_err(|_| "busy")?;
        Self::check_match(&tx, entry, token, prompt)?;
        publish()?;
        tx.commit().map_err(|_| "unknown")
    }

    fn accepted(db: &Connection, entry: &Entry, token: uuid::Uuid) -> Result<String> {
        let bytes: Vec<u8> = db
            .query_row(
                "SELECT review FROM journal WHERE token=? AND generation=? AND accepted=1
                 AND length(review)<=8192",
                params![token.to_string(), entry.pin.generation.to_string()],
                |r| r.get(0),
            )
            .map_err(|_| "reply")?;
        let (review, _): (super::Review, serde::de::IgnoredAny) =
            serde_json::from_slice(&bytes).map_err(|_| "reply")?;
        let offer = super::Offer {
            compare: match &entry.pending {
                Some(offer) => offer.compare,
                None => entry.last.as_ref().and_then(|last| last.compare),
            },
            recipient: entry.slot(),
            token,
            text: review.text,
            start: None,
            interrupt: None,
        };
        if !entry
            .reply_binding
            .as_ref()
            .is_some_and(|b| b.agrees(&offer.text))
            || journal(entry, &entry.review_for(&offer))? != bytes
        {
            return Err("reply");
        }
        Ok(offer.text)
    }

    pub fn reservation(
        &self,
        pin: &Pin,
        review: &super::Review,
        expected: Vec<u8>,
    ) -> Result<Option<bool>> {
        use rusqlite::OptionalExtension;
        self.db
            .query_row(
                "SELECT accepted FROM journal WHERE token=? AND generation=? AND review=? AND accepted IN (0,1)",
                params![
                    review.token.to_string(),
                    pin.generation.to_string(),
                    expected
                ],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "store")
    }
}
